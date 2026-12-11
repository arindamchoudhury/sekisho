//! A server-sent events parser, as the HTML standard's "interpreting an
//! event stream" describes it: enough for MCP's Streamable HTTP. Bytes go
//! in as they arrive; whole events come out.

/// One event. MCP sends each JSON-RPC message as an event's data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Event {
    /// `message` unless the stream named another type.
    pub event: Option<String>,
    /// The `data` lines, joined with `\n`.
    pub data: String,
    pub id: Option<String>,
}

/// Why a stream can't be read on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SseError {
    /// An event, or a line, larger than the limit.
    TooLarge,
}

/// The parser's state between chunks.
pub struct Parser {
    limit: usize,
    /// Bytes of the line not yet ended.
    line: Vec<u8>,
    /// A `\r` ended the last chunk: a `\n` starting the next is part of it.
    after_cr: bool,
    event: Option<String>,
    data: String,
    has_data: bool,
    id: Option<String>,
    /// The last `retry` value, in milliseconds.
    pub retry: Option<u64>,
}

impl Parser {
    /// A parser refusing events and lines over `limit` bytes.
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            line: Vec::new(),
            after_cr: false,
            event: None,
            data: String::new(),
            has_data: false,
            id: None,
            retry: None,
        }
    }

    /// Reads `chunk`; gives every event it completes.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<Event>, SseError> {
        let mut events = Vec::new();
        for &byte in chunk {
            if self.after_cr {
                self.after_cr = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\r' => {
                    self.after_cr = true;
                    self.end_line(&mut events)?;
                }
                b'\n' => self.end_line(&mut events)?,
                _ => {
                    if self.line.len() >= self.limit {
                        return Err(SseError::TooLarge);
                    }
                    self.line.push(byte);
                }
            }
        }
        Ok(events)
    }

    fn end_line(&mut self, events: &mut Vec<Event>) -> Result<(), SseError> {
        let line = std::mem::take(&mut self.line);
        let line = String::from_utf8_lossy(&line);
        if line.is_empty() {
            if self.has_data {
                events.push(Event {
                    event: self.event.take(),
                    data: std::mem::take(&mut self.data),
                    id: self.id.clone(),
                });
            }
            self.event = None;
            self.data.clear();
            self.has_data = false;
            return Ok(());
        }
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line.as_ref(), ""),
        };
        match field {
            "data" => {
                if self.data.len() + value.len() + 1 > self.limit {
                    return Err(SseError::TooLarge);
                }
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            "event" => self.event = Some(value.to_owned()),
            "id" if !value.contains('\0') => self.id = Some(value.to_owned()),
            "retry" => {
                if let Ok(ms) = value.parse::<u64>() {
                    self.retry = Some(ms);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(parser: &mut Parser, chunks: &[&str]) -> Vec<Event> {
        chunks
            .iter()
            .flat_map(|c| parser.feed(c.as_bytes()).unwrap())
            .collect()
    }

    #[test]
    fn events_are_whole_whatever_the_chunks() {
        let mut p = Parser::new(1 << 20);
        let events = all(
            &mut p,
            &[
                "data: {\"a\":",
                "1}\n",
                "\nid: 7\r",
                "\ndata: x\ndata:  y\r\n\r\n",
            ],
        );
        assert_eq!(
            events,
            vec![
                Event {
                    data: "{\"a\":1}".into(),
                    ..Event::default()
                },
                Event {
                    data: "x\n y".into(),
                    id: Some("7".into()),
                    ..Event::default()
                },
            ]
        );
    }

    #[test]
    fn comments_bare_ids_and_retry_make_no_event() {
        let mut p = Parser::new(1 << 20);
        let events = all(
            &mut p,
            &[": ping\n\nid: 1\nretry: 2500\n\nevent: x\ndata\n\n"],
        );
        assert_eq!(p.retry, Some(2500));
        assert_eq!(
            events,
            vec![Event {
                event: Some("x".into()),
                data: String::new(),
                id: Some("1".into()),
            }]
        );
    }

    #[test]
    fn a_line_or_an_event_over_the_limit_ends_the_stream() {
        let mut p = Parser::new(8);
        assert_eq!(p.feed(b"data: 123456789"), Err(SseError::TooLarge));
        let mut p = Parser::new(8);
        assert_eq!(p.feed(b"data: 1234\ndata: 5678\n"), Err(SseError::TooLarge));
    }
}
