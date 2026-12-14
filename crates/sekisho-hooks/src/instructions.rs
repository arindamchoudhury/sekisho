//! What a kept server's `instructions` become in the answer to `initialize`
//! (D296, D297, D302).
//!
//! Each kept server's text comes under a `[<target>]` heading, in target
//! order, so a server can't pass its text off as another's: a line of its
//! own that starts with `[` gets a space before it. The whole
//! answer is at most [`LIMIT`] UTF-16 units, counted the way a client such
//! as a browser or a Java host counts them. A text that doesn't fit whole is
//! left out, never cut, and named in a last line.

/// The most UTF-16 units of instructions Sekisho passes on, headings and the
/// last line included.
pub const LIMIT: usize = 4096;

/// Room kept for the last line, however many servers it names.
const LINE_LIMIT: usize = 512;

const LEFT_OUT: &str = "left out: over Sekisho's 4,096-character limit";

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The last line, naming the servers left out. Past [`LINE_LIMIT`] it names
/// the first ones and counts the rest.
fn left_out_line(targets: &[&str]) -> String {
    let named = |names: &[&str]| -> String {
        names
            .iter()
            .map(|t| format!("[{t}]"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let all = format!("{} {LEFT_OUT}", named(targets));
    if units(&all) <= LINE_LIMIT {
        return all;
    }
    for shown in (0..targets.len()).rev() {
        let more = targets.len() - shown;
        let line = if shown == 0 {
            format!("{more} servers {LEFT_OUT}")
        } else {
            format!("{} and {more} more {LEFT_OUT}", named(&targets[..shown]))
        };
        if units(&line) <= LINE_LIMIT {
            return line;
        }
    }
    format!("some servers {LEFT_OUT}")
}

/// The room the last line may take, with the blank line before it: 0 when
/// nothing is left out.
fn reserve(targets: &[&str]) -> usize {
    if targets.is_empty() {
        0
    } else {
        2 + units(&left_out_line(targets))
    }
}

/// `text` with a space before each line that starts with `[`, so that
/// nothing a server writes reads as one of Sekisho's headings or as the last
/// line. Lines end at any of the characters a client may break them at.
fn no_headings(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut line_start = true;
    for c in text.chars() {
        if line_start && c == '[' {
            out.push(' ');
        }
        line_start = matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        out.push(c);
    }
    out
}

/// Composes the instructions of `servers` (target, text), in the order
/// given. `None` when there is nothing to pass on.
pub fn compose(servers: &[(String, String)]) -> Option<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut body_units = 0usize;
    let mut left_out: Vec<&str> = Vec::new();
    for (i, (target, text)) in servers.iter().enumerate() {
        let section = format!("[{target}]\n{}", no_headings(text));
        let joined = if kept.is_empty() {
            units(&section)
        } else {
            body_units + 2 + units(&section)
        };
        // What the last line would be if nothing later fit either.
        let mut worst = left_out.clone();
        worst.extend(servers[i + 1..].iter().map(|(t, _)| t.as_str()));
        if joined + reserve(&worst) <= LIMIT {
            body_units = joined;
            kept.push(section);
        } else {
            left_out.push(target);
        }
    }
    let mut out = kept.join("\n\n");
    if !left_out.is_empty() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&left_out_line(&left_out));
    }
    (!out.is_empty()).then_some(out)
}
