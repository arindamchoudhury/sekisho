//! No URL-mode elicitation (D291).
//!
//! A server can ask a client to open a URL, a sign-in Sekisho never sees,
//! which D262 exists to prevent. Sekisho removes that capability from what a
//! client declares, and replaces any URL-mode request that still arrives.
//! Form questions pass unchanged.
//!
//! The capability is `elicitation: {form: {}, url: {}}`, in `initialize`'s
//! `params.capabilities` on 2025-11-25, and in every request's
//! `params._meta["io.modelcontextprotocol/clientCapabilities"]` on
//! 2026-07-28. A server asks in three ways: an `elicitation/create` request
//! with `mode: "url"` (a server-sent event on 2025-11-25), an error with code
//! -32042, and on 2026-07-28 an `input_required` result with such a request
//! among its `inputRequests`.

use std::collections::BTreeMap;

use serde_json::Value;
use serde_json::value::RawValue;

/// Where 2026-07-28 carries the client's capabilities in each request.
const CAPABILITIES_META: &str = "io.modelcontextprotocol/clientCapabilities";
/// A server's error asking for a URL elicitation.
const URL_ELICITATION_REQUIRED: i64 = -32042;
/// An event or body held for reading is never more than this. What is
/// bigger can't be read, and so isn't passed on: a request to open a URL
/// could hide behind padding (a control message is small).
pub const MOST_READ: usize = 4 << 20;

/// An object read one level deep, its members as sent. Unlike a `Value`, it
/// takes every key a client can send, also the ones `serde_json` keeps for
/// itself.
pub(crate) type Fields = BTreeMap<String, Box<RawValue>>;

/// The body with the `url` mode left out of the elicitation the client
/// declares, if it declares one. Every other byte of every other member stays
/// as sent. A capability that is empty because of this is removed, since an
/// empty one means form mode only. `None` when nothing changes.
pub fn without_url_mode(body: &[u8]) -> Option<Vec<u8>> {
    let mut message: Fields = serde_json::from_slice(body).ok()?;
    let method: Option<String> = message
        .get("method")
        .and_then(|m| serde_json::from_str(m.get()).ok());
    let mut params: Fields = serde_json::from_str(message.get("params")?.get()).ok()?;
    let mut changed = false;
    if method.as_deref() == Some("initialize")
        && let Some(declared) = params.get("capabilities").and_then(|c| strip_url(c))
    {
        params.insert("capabilities".to_owned(), declared);
        changed = true;
    }
    if let Some(mut meta) = params
        .get("_meta")
        .and_then(|m| serde_json::from_str::<Fields>(m.get()).ok())
        && let Some(declared) = meta.get(CAPABILITIES_META).and_then(|c| strip_url(c))
    {
        meta.insert(CAPABILITIES_META.to_owned(), declared);
        params.insert(
            "_meta".to_owned(),
            serde_json::value::to_raw_value(&meta).ok()?,
        );
        changed = true;
    }
    if !changed {
        return None;
    }
    message.insert(
        "params".to_owned(),
        serde_json::value::to_raw_value(&params).ok()?,
    );
    serde_json::to_vec(&message).ok()
}

/// A client's capabilities without the `url` mode of its elicitation, if it
/// declared that.
fn strip_url(capabilities: &RawValue) -> Option<Box<RawValue>> {
    let mut capabilities: Fields = serde_json::from_str(capabilities.get()).ok()?;
    let mut modes: Fields = serde_json::from_str(capabilities.get("elicitation")?.get()).ok()?;
    modes.remove("url")?;
    if modes.is_empty() {
        capabilities.remove("elicitation");
    } else {
        capabilities.insert(
            "elicitation".to_owned(),
            serde_json::value::to_raw_value(&modes).ok()?,
        );
    }
    serde_json::value::to_raw_value(&capabilities).ok()
}

/// Whether a JSON-RPC message from a server asks the client to open a URL.
pub fn asks_for_url(message: &Value) -> bool {
    if is_url_request(message)
        || message["error"]["code"].as_i64() == Some(URL_ELICITATION_REQUIRED)
    {
        return true;
    }
    let result = &message["result"];
    result["resultType"] == "input_required"
        && result["inputRequests"]
            .as_object()
            .is_some_and(|asks| asks.values().any(is_url_request))
}

/// An `elicitation/create` request for a URL. Without a `mode` it is a form,
/// unless it carries a URL.
fn is_url_request(message: &Value) -> bool {
    if message["method"] != "elicitation/create" {
        return false;
    }
    let params = &message["params"];
    match params["mode"].as_str() {
        Some(mode) => mode == "url",
        None => params.get("url").is_some(),
    }
}

/// One server-sent event: its bytes as received, and its data as text.
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    /// Everything up to and including the blank line that ended it.
    pub raw: Vec<u8>,
    /// The `data` lines, joined with a newline. `None` where there are
    /// none, as in a comment, or the text isn't UTF-8.
    pub data: Option<String>,
}

/// Cuts a stream of bytes into events.
#[derive(Default)]
pub struct Events {
    held: Vec<u8>,
    /// An event grew past [`MOST_READ`] before it ended.
    too_large: bool,
}

impl Events {
    /// The events `chunk` completes. A partial one is held for the next.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Event> {
        self.held.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(end) = event_end(&self.held) {
            let raw: Vec<u8> = self.held.drain(..end).collect();
            out.push(Event {
                data: data_of(&raw),
                raw,
            });
        }
        if self.held.len() > MOST_READ {
            self.held = Vec::new();
            self.too_large = true;
        }
        out
    }

    /// Whether an event grew too big to be read, so the stream can't be
    /// trusted from here on.
    pub fn too_large(&self) -> bool {
        self.too_large
    }

    /// What was held when the stream ended, which no blank line closed.
    pub fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }
}

/// Where the first event in `bytes` ends, after its blank line. A CR last of
/// all may be half of CR LF, so it waits for the next byte.
fn event_end(bytes: &[u8]) -> Option<usize> {
    let (mut i, mut line_start) = (0, 0);
    while i < bytes.len() {
        let next = match bytes[i] {
            b'\n' => i + 1,
            b'\r' if i + 1 >= bytes.len() => return None,
            b'\r' if bytes[i + 1] == b'\n' => i + 2,
            b'\r' => i + 1,
            _ => {
                i += 1;
                continue;
            }
        };
        if i == line_start {
            return Some(next);
        }
        (i, line_start) = (next, next);
    }
    None
}

/// An event's `data` lines.
fn data_of(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw)
        .ok()?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let lines: Vec<&str> = text
        .split('\n')
        .filter_map(|line| match line.strip_prefix("data") {
            Some("") => Some(""),
            Some(value) => value
                .strip_prefix(':')
                .map(|v| v.strip_prefix(' ').unwrap_or(v)),
            None => None,
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap()
    }

    fn declared(body: &Value) -> Value {
        let out = without_url_mode(body.to_string().as_bytes());
        serde_json::from_slice(&out.expect("changed")).unwrap()
    }

    fn initialize(elicitation: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": { "roots": {}, "elicitation": elicitation },
            "clientInfo": { "name": "t", "version": "1" },
        } })
    }

    fn call(elicitation: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {
            "name": "github_ask", "arguments": {},
            "_meta": { CAPABILITIES_META: { "elicitation": elicitation, "roots": {} } },
        } })
    }

    /// A key serde_json keeps for itself, beside `url`, doesn't keep it.
    #[test]
    fn url_goes_whatever_stands_beside_it() {
        let body = r#"{"id":1,"method":"initialize","params":{"capabilities":{"elicitation":
            {"url":{},"form":{},"x":{"$serde_json::private::RawValue":1}}}}}"#;
        let sent = without_url_mode(body.as_bytes()).expect("changed");
        assert!(!text(&sent).contains("url"), "{}", text(&sent));
    }

    #[test]
    fn form_stays_and_url_goes_on_the_old_protocol() {
        let both = initialize(json!({ "form": {}, "url": {} }));
        let sent = declared(&both);
        assert_eq!(
            sent["params"]["capabilities"]["elicitation"],
            json!({ "form": {} })
        );
        assert_eq!(sent["params"]["capabilities"]["roots"], json!({}));
        assert_eq!(sent["params"]["clientInfo"], both["params"]["clientInfo"]);
    }

    #[test]
    fn form_stays_and_url_goes_on_the_new_protocol() {
        let sent = declared(&call(json!({ "form": {}, "url": {} })));
        let meta = &sent["params"]["_meta"][CAPABILITIES_META];
        assert_eq!(meta["elicitation"], json!({ "form": {} }));
        assert_eq!(meta["roots"], json!({}));
        assert_eq!(sent["params"]["name"], "github_ask");
    }

    #[test]
    fn a_capability_url_alone_made_empty_is_removed() {
        let sent = declared(&initialize(json!({ "url": {} })));
        assert!(sent["params"]["capabilities"].get("elicitation").is_none());
        assert_eq!(sent["params"]["capabilities"]["roots"], json!({}));
        let sent = declared(&call(json!({ "url": {} })));
        assert!(
            sent["params"]["_meta"][CAPABILITIES_META]
                .get("elicitation")
                .is_none()
        );
    }

    #[test]
    fn what_is_not_changed_is_not_touched() {
        for body in [
            initialize(json!({ "form": {} })),
            // Empty already: form mode only, as before.
            initialize(json!({})),
            call(json!({ "form": {} })),
            call(json!({})),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            // A tool's argument that looks like a capability is no capability.
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "a_b", "arguments": { "capabilities": { "elicitation": { "url": {} } } },
            } }),
            json!([1, 2]),
        ] {
            assert_eq!(
                without_url_mode(body.to_string().as_bytes()),
                None,
                "{body}"
            );
        }
        assert_eq!(without_url_mode(b"not json"), None);
        assert_eq!(without_url_mode(b""), None);
    }

    #[test]
    fn an_initialize_capability_is_read_only_in_initialize() {
        // `params.capabilities` means the client's only for `initialize`.
        let mut body = initialize(json!({ "url": {} }));
        body["method"] = "tools/call".into();
        assert_eq!(without_url_mode(body.to_string().as_bytes()), None);
    }

    #[test]
    fn the_other_bytes_stay_as_sent() {
        let body = r#"{"jsonrpc":"2.0","id":12345678901234567890123,"method":"tools/call","params":{"name":"a_b","arguments":{"n":12345678901234567890123,"f":1.50,"s":"é"},"_meta":{"io.modelcontextprotocol/clientCapabilities":{"elicitation":{"form":{},"url":{}}}}}}"#
            .as_bytes();
        let out = without_url_mode(body).unwrap();
        let out = text(&out);
        for kept in [
            "12345678901234567890123",
            "1.50",
            r#""é""#,
            r#""name":"a_b""#,
        ] {
            assert!(out.contains(kept), "{kept} in {out}");
        }
        assert!(!out.contains("url"), "{out}");
    }

    #[test]
    fn a_url_request_error_or_input_is_one_asking_for_a_url() {
        let url_params = json!({ "mode": "url", "message": "m", "url": "https://x.test/", "elicitationId": "e" });
        let form_params =
            json!({ "mode": "form", "message": "m", "requestedSchema": { "type": "object" } });
        let request = |params: &Value| json!({ "jsonrpc": "2.0", "id": 3, "method": "elicitation/create", "params": params });
        assert!(asks_for_url(&request(&url_params)));
        assert!(!asks_for_url(&request(&form_params)));
        // No `mode` is form mode, unless it carries a URL.
        assert!(!asks_for_url(&request(
            &json!({ "message": "m", "requestedSchema": {} })
        )));
        assert!(asks_for_url(&request(
            &json!({ "message": "m", "url": "https://x.test/" })
        )));

        let error = json!({ "jsonrpc": "2.0", "id": 3, "error": { "code": -32042, "message": "m",
            "data": { "elicitations": [url_params] } } });
        assert!(asks_for_url(&error));
        let other =
            json!({ "jsonrpc": "2.0", "id": 3, "error": { "code": -32602, "message": "m" } });
        assert!(!asks_for_url(&other));

        let input = |inner: Value| {
            json!({ "jsonrpc": "2.0", "id": 3, "result": {
                "resultType": "input_required", "inputRequests": { "ask": inner } } })
        };
        assert!(asks_for_url(&input(request(&url_params))));
        assert!(!asks_for_url(&input(request(&form_params))));
        let mixed = json!({ "jsonrpc": "2.0", "id": 3, "result": { "resultType": "input_required",
            "inputRequests": { "a": request(&form_params), "b": request(&url_params) } } });
        assert!(asks_for_url(&mixed));
        // A result is no ask unless it asks for input.
        let complete = json!({ "jsonrpc": "2.0", "id": 3, "result": { "resultType": "complete",
            "content": [{ "type": "text", "text": "elicitation/create url" }] } });
        assert!(!asks_for_url(&complete));
        assert!(!asks_for_url(
            &json!({ "jsonrpc": "2.0", "method": "notifications/progress" })
        ));
        assert!(!asks_for_url(&json!("text")));
    }

    fn events(chunks: &[&[u8]]) -> (Vec<Event>, Vec<u8>) {
        let mut cutter = Events::default();
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend(cutter.push(chunk));
        }
        (out, cutter.finish())
    }

    #[test]
    fn events_are_cut_where_a_blank_line_ends_them() {
        let (out, rest) = events(&[b"data: {\"a\":1}\n\ndata: two\n\n"]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].raw, b"data: {\"a\":1}\n\n");
        assert_eq!(out[0].data.as_deref(), Some("{\"a\":1}"));
        assert_eq!(out[1].data.as_deref(), Some("two"));
        assert!(rest.is_empty());
    }

    #[test]
    fn an_event_split_anywhere_comes_out_whole() {
        let stream: &[u8] =
            b": ping\r\n\r\nid: 4\r\ndata: a\r\ndata: b\r\n\r\ndata: c\n\ndata: d\r\rdata: e\n\n";
        let whole = events(&[stream]);
        assert_eq!(whole.0.len(), 5);
        for cut in 1..stream.len() {
            let (first, second) = stream.split_at(cut);
            let split = events(&[first, second]);
            assert_eq!(split.0, whole.0, "cut at {cut}");
            assert_eq!(split.1, whole.1, "cut at {cut}");
        }
        let datas: Vec<_> = whole.0.iter().map(|e| e.data.as_deref()).collect();
        assert_eq!(datas, [None, Some("a\nb"), Some("c"), Some("d"), Some("e")]);
        // Together they are every byte received.
        let joined: Vec<u8> = whole.0.iter().flat_map(|e| e.raw.clone()).collect();
        assert_eq!(joined, stream);
    }

    #[test]
    fn what_no_blank_line_closed_comes_back_at_the_end() {
        let (out, rest) = events(&[b"data: a\n\ndata: b"]);
        assert_eq!(out.len(), 1);
        assert_eq!(rest, b"data: b");
    }

    #[test]
    fn data_that_is_not_text_has_none() {
        let (out, _) = events(&[b"data: \xff\xfe\n\n"]);
        assert_eq!(out[0].data, None);
        assert_eq!(out[0].raw, b"data: \xff\xfe\n\n");
    }
}
