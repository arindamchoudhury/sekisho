//! What Sekisho's probes record of an MCP server's tools (D339, D340): a
//! digest of each definition and whether the tool says it only reads.
//!
//! Annotations are a server's hints, which the MCP specification says
//! clients must not trust. They set a default only: every tool that isn't
//! read-only needs a grant that its owner approved, and an approved grant
//! holds only for the definition that was approved.

use std::fmt::Write;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The longest tool name Sekisho keeps. The MCP specification says 128; this
/// leaves room, and a longer name fails the probe instead of being cut.
pub const MAX_TOOL_NAME: usize = 256;

/// The most characters of a tool's description kept for the people who
/// approve a grant.
pub const MAX_DESCRIPTION: usize = 500;

/// One tool as a probe saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolDef {
    /// The server's own name for it.
    pub name: String,
    /// SHA-256 of the canonical JSON of its name, description, input schema
    /// and annotations: the same bytes whatever order the server wrote the
    /// fields in.
    pub digest: [u8; 32],
    /// `readOnlyHint` is true and `destructiveHint` is not true.
    pub read_only: bool,
    /// What it says it does, cut and with control characters taken out; for
    /// display only.
    pub description: String,
}

impl ToolDef {
    /// The tool a `tools/list` entry describes, or why it can't be read. A
    /// list with one such entry is a failed probe: nothing of it is kept.
    pub fn from_json(tool: &Value) -> Result<Self, String> {
        let object = tool.as_object().ok_or("a tool is not an object")?;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .ok_or("a tool has no name")?;
        if name.len() > MAX_TOOL_NAME {
            return Err(format!("a tool's name is over {MAX_TOOL_NAME} bytes"));
        }
        let field = |key: &str| object.get(key).cloned().unwrap_or(Value::Null);
        let definition = serde_json::json!({
            "name": name,
            "description": field("description"),
            "inputSchema": field("inputSchema"),
            "annotations": field("annotations"),
        });
        let mut canonical = String::new();
        write_canonical(&definition, &mut canonical);
        let description = object
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(Self {
            name: name.to_owned(),
            digest: Sha256::digest(canonical.as_bytes()).into(),
            read_only: read_only(object.get("annotations")),
            description: shown(description),
        })
    }
}

/// Whether the annotations say the tool only reads: `readOnlyHint` true and
/// `destructiveHint` absent or false. A missing object, a missing hint and a
/// hint of another type all say nothing, which is not read-only (the
/// specification's own defaults are `readOnlyHint` false and
/// `destructiveHint` true).
pub fn read_only(annotations: Option<&Value>) -> bool {
    let Some(annotations) = annotations.and_then(Value::as_object) else {
        return false;
    };
    annotations.get("readOnlyHint") == Some(&Value::Bool(true))
        && matches!(
            annotations.get("destructiveHint"),
            None | Some(Value::Bool(false))
        )
}

/// `text` for a person to read: at most [`MAX_DESCRIPTION`] characters, every
/// control character (a terminal escape among them) and every hidden one (a
/// bidirectional override, a tag character, a zero-width space: the sets the
/// catalog scanner uses) replaced by a space.
pub fn shown(text: &str) -> String {
    crate::hidden_chars::plain(&text.chars().take(MAX_DESCRIPTION).collect::<String>())
}

/// `value` as JSON with every object's keys in sorted order and no spacing.
fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key.as_str()], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => {
            let _ = write!(out, "{other}");
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_read_only_hint_without_a_destructive_one_reads() {
        assert!(read_only(Some(&json!({ "readOnlyHint": true }))));
        assert!(read_only(Some(
            &json!({ "readOnlyHint": true, "destructiveHint": false })
        )));
        assert!(!read_only(Some(
            &json!({ "readOnlyHint": true, "destructiveHint": true })
        )));
        // A hint of another type says nothing.
        assert!(!read_only(Some(&json!({ "readOnlyHint": "true" }))));
        assert!(!read_only(Some(
            &json!({ "readOnlyHint": true, "destructiveHint": "true" })
        )));
        assert!(!read_only(Some(&json!({ "readOnlyHint": false }))));
        assert!(!read_only(Some(&json!({}))));
        assert!(!read_only(Some(&Value::Null)));
        assert!(!read_only(None));
    }

    #[test]
    fn a_description_shows_no_control_or_hidden_characters() {
        // A terminal escape, a bidirectional override, a tag character and
        // a zero-width space can each make text read as it is not.
        let shown = shown("a\u{1b}b\u{202E}c\u{E0041}d\u{200B}e\u{2066}f\u{FEFF}g\u{AD}h");
        assert_eq!(shown, "a b c d e f g h");
        assert_eq!(
            super::shown("plain text, with é and 日本"),
            "plain text, with é and 日本"
        );
    }

    #[test]
    fn the_digest_follows_the_definition_and_not_the_field_order() {
        let a = ToolDef::from_json(&json!({
            "name": "t", "description": "d",
            "inputSchema": { "type": "object", "properties": { "a": {}, "b": {} } },
            "annotations": { "readOnlyHint": true },
        }))
        .unwrap();
        let reordered = ToolDef::from_json(&json!({
            "annotations": { "readOnlyHint": true },
            "inputSchema": { "properties": { "b": {}, "a": {} }, "type": "object" },
            "description": "d", "name": "t",
        }))
        .unwrap();
        assert_eq!(a.digest, reordered.digest);
        let described = ToolDef::from_json(&json!({
            "name": "t", "description": "changed",
            "inputSchema": { "type": "object", "properties": { "a": {}, "b": {} } },
            "annotations": { "readOnlyHint": true },
        }))
        .unwrap();
        assert_ne!(a.digest, described.digest);
        let annotated = ToolDef::from_json(&json!({
            "name": "t", "description": "d",
            "inputSchema": { "type": "object", "properties": { "a": {}, "b": {} } },
            "annotations": { "readOnlyHint": false },
        }))
        .unwrap();
        assert_ne!(a.digest, annotated.digest);
    }

    #[test]
    fn a_tool_that_cannot_be_read_is_an_error() {
        assert!(ToolDef::from_json(&json!("x")).is_err());
        assert!(ToolDef::from_json(&json!({})).is_err());
        assert!(ToolDef::from_json(&json!({ "name": "" })).is_err());
        assert!(ToolDef::from_json(&json!({ "name": 3 })).is_err());
        let long = "x".repeat(MAX_TOOL_NAME + 1);
        assert!(ToolDef::from_json(&json!({ "name": long })).is_err());
    }

    #[test]
    fn a_description_shown_has_no_control_characters() {
        let tool = ToolDef::from_json(&json!({
            "name": "t", "description": "a\u{1b}[31mb\nc",
        }))
        .unwrap();
        assert_eq!(tool.description, "a [31mb c");
        let long = "y".repeat(MAX_DESCRIPTION + 10);
        let tool = ToolDef::from_json(&json!({ "name": "t", "description": long })).unwrap();
        assert_eq!(tool.description.chars().count(), MAX_DESCRIPTION);
    }
}
