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

/// What sets a digest apart from one of an earlier release (issue #73),
/// which was of four fields with nothing in front.
const DIGEST_FORMAT: &str = "sekisho-tool-definition-v2\n";

/// The keys of a tool's `_meta` that its digest leaves out: the MCP
/// specification reserves them for tracing one request, so an honest server
/// may change them on every listing.
const TRACE_KEYS: [&str; 3] = ["traceparent", "tracestate", "baggage"];

/// One tool as a probe saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolDef {
    /// The server's own name for it.
    pub name: String,
    /// SHA-256 of the canonical JSON of every field the server gave it, known
    /// to Sekisho or not, but for the [`TRACE_KEYS`] of its `_meta`: the same
    /// bytes whatever order the server wrote the fields in.
    pub digest: [u8; 32],
    /// The digest an earlier release stored for it, of its name, description,
    /// input schema and annotations only. It tells a tool that is unchanged as
    /// far as that release looked; never equal to a [`ToolDef::digest`].
    pub digest_before: [u8; 32],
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
        let before = serde_json::json!({
            "name": name,
            "description": field("description"),
            "inputSchema": field("inputSchema"),
            "annotations": field("annotations"),
        });
        let mut definition = object.clone();
        if let Some(Value::Object(meta)) = definition.get_mut("_meta") {
            meta.retain(|key, _| !TRACE_KEYS.contains(&key.as_str()));
            if meta.is_empty() {
                definition.remove("_meta");
            }
        }
        let description = object
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(Self {
            name: name.to_owned(),
            digest: sha256(DIGEST_FORMAT, &Value::Object(definition)),
            digest_before: sha256("", &before),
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

/// SHA-256 of `format` and then `value`'s canonical JSON.
fn sha256(format: &str, value: &Value) -> [u8; 32] {
    let mut canonical = format.to_owned();
    write_canonical(value, &mut canonical);
    Sha256::digest(canonical.as_bytes()).into()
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
    fn the_digest_covers_every_field_a_client_shows_or_uses() {
        let plain = json!({
            "name": "t", "description": "d", "inputSchema": { "type": "object" },
        });
        let before = ToolDef::from_json(&plain).unwrap().digest;
        for (field, value) in [
            ("title", json!("Another title")),
            ("outputSchema", json!({ "type": "object" })),
            ("execution", json!({ "taskSupport": "required" })),
            ("icons", json!([{ "src": "https://example.com/i.png" }])),
            ("_meta", json!({ "ui": { "visibility": ["app"] } })),
            // One that no version of the specification has yet.
            ("somethingNew", json!(true)),
        ] {
            let mut tool = plain.clone();
            tool[field] = value;
            let after = ToolDef::from_json(&tool).unwrap().digest;
            assert_ne!(before, after, "{field}");
        }
    }

    #[test]
    fn the_digest_leaves_out_what_traces_one_request() {
        let digest = |meta: Option<Value>| {
            let mut tool = json!({ "name": "t", "inputSchema": { "type": "object" } });
            if let Some(meta) = meta {
                tool["_meta"] = meta;
            }
            ToolDef::from_json(&tool).unwrap().digest
        };
        let traced = |id: &str| json!({ "traceparent": id, "tracestate": id, "baggage": id });
        assert_eq!(digest(None), digest(Some(traced("1"))));
        assert_eq!(digest(None), digest(Some(json!({}))));
        // Beside another key, which still counts; and only at the top.
        let mut beside = traced("1");
        beside["ui"] = json!({ "traceparent": "1" });
        let mut later = traced("2");
        later["ui"] = json!({ "traceparent": "1" });
        assert_eq!(digest(Some(beside)), digest(Some(later.clone())));
        let first = digest(Some(later.clone()));
        later["ui"] = json!({ "traceparent": "2" });
        assert_ne!(first, digest(Some(later)));
    }

    #[test]
    fn the_digest_of_an_earlier_release_is_known_and_is_never_todays() {
        // Only the fields that release looked at; then one of them missing,
        // which it took for null. Both computed outside Sekisho.
        let mut listed = json!({
            "name": "write", "description": "write v1",
            "inputSchema": { "type": "object" },
        });
        let bare = ToolDef::from_json(&listed).unwrap();
        listed["annotations"] = json!({ "readOnlyHint": false });
        let tool = ToolDef::from_json(&listed).unwrap();
        let hex =
            |digest: [u8; 32]| -> String { digest.iter().map(|b| format!("{b:02x}")).collect() };
        assert_eq!(
            hex(tool.digest_before),
            "cb18caceb5b67e7d633e120a110bd41e9877ff26d58ec9a6f3645ebc2b51458c"
        );
        assert_eq!(
            hex(bare.digest_before),
            "ce9a22be5cfb23ceb2e0763dbf2b6c7aa379ac5b2f7867b867816aae24307855"
        );
        assert_ne!(tool.digest, tool.digest_before);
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
