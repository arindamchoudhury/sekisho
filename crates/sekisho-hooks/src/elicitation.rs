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
//! -32042, and on 2026-07-28 a result with such a request among its
//! `inputRequests`. An MCP task carries the last two in its state, which is
//! the result of `tasks/get` and the `params` of `notifications/tasks`.
//!
//! What a server sends is read as a client would read it. What can't be read
//! is not passed on: it could hold such a request.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use sekisho_a2a::rules::parse_unrepeated;
use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use serde_json::value::RawValue;

/// Where 2026-07-28 carries the client's capabilities in each request.
const CAPABILITIES_META: &str = "io.modelcontextprotocol/clientCapabilities";
/// A server's error asking for a URL elicitation.
const URL_ELICITATION_REQUIRED: i32 = -32042;
/// An event or body held for reading is never more than this. What is
/// bigger can't be read, and so isn't passed on: a request to open a URL
/// could hide behind padding (a control message is small).
pub const MOST_READ: usize = 4 << 20;

/// An object read one level deep, its members as sent.
pub(crate) type Fields = BTreeMap<String, Box<RawValue>>;

/// A request the gateway could read as something else than is read here, so
/// it isn't passed on (D391).
///
/// - It holds [`RESERVED`] as a key. Where an object starts with it, the
///   gateway reads the text under it as JSON of its own, in place of the
///   object. It counts wherever it stands, since the gateway takes members
///   such as `_meta` out first, which can leave it at the start.
/// - Where an object belongs stands something else. The gateway takes an
///   array too, its items as the object's members in their order.
/// - It can't be read whole: nested too deep, a number out of range, half a
///   surrogate pair.
#[derive(Debug, PartialEq, Eq)]
pub struct Unclear;

/// The key `serde_json` keeps for itself where it is built with `raw_value`.
const RESERVED: &str = "$serde_json::private::RawValue";
/// The key it keeps for a number where it is built with `arbitrary_precision`.
/// The gateway isn't, so a request may hold it, but a client may be.
const RESERVED_NUMBER: &str = "$serde_json::private::Number";

/// Any JSON without the key [`RESERVED`]; it doesn't deserialize from other.
struct Clear;

impl<'de> Deserialize<'de> for Clear {
    fn deserialize<D: Deserializer<'de>>(json: D) -> Result<Self, D::Error> {
        json.deserialize_any(Clear)
    }
}

impl<'de> Visitor<'de> for Clear {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON without a reserved key")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            if key == RESERVED {
                return Err(de::Error::custom("a reserved key"));
            }
            map.next_value::<Self>()?;
        }
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }
}

/// The body with the `url` mode left out of the elicitation the client
/// declares, if it declares one. Every other byte of every other member stays
/// as sent. A capability that is empty because of this is removed, since an
/// empty one means form mode only. `None` when nothing changes, and for what
/// isn't one JSON object, which the gateway refuses.
pub fn without_url_mode(body: &[u8]) -> Result<Option<Vec<u8>>, Unclear> {
    if serde_json::from_slice::<IgnoredAny>(body).is_err() {
        return Ok(None);
    }
    let Clear = serde_json::from_slice(body).map_err(|_| Unclear)?;
    if body.trim_ascii_start().first() != Some(&b'{') {
        return Ok(None);
    }
    let mut message: Fields = serde_json::from_slice(body).map_err(|_| Unclear)?;
    let method: Option<String> = message
        .get("method")
        .and_then(|m| serde_json::from_str(m.get()).ok());
    let Some(mut params) = object(&message, "params")? else {
        return Ok(None);
    };
    let mut changed = false;
    if method.as_deref() == Some("initialize")
        && let Some(declared) = strip_url(&params, "capabilities")?
    {
        params.insert("capabilities".to_owned(), declared);
        changed = true;
    }
    if let Some(mut meta) = object(&params, "_meta")?
        && let Some(declared) = strip_url(&meta, CAPABILITIES_META)?
    {
        meta.insert(CAPABILITIES_META.to_owned(), declared);
        params.insert("_meta".to_owned(), raw(&meta)?);
        changed = true;
    }
    if !changed {
        return Ok(None);
    }
    message.insert("params".to_owned(), raw(&params)?);
    Ok(Some(raw(&message)?.get().as_bytes().to_vec()))
}

/// The object `of` has as `name`, if it has one.
fn object(of: &Fields, name: &str) -> Result<Option<Fields>, Unclear> {
    match of.get(name).map(|value| value.get()) {
        None | Some("null") => Ok(None),
        Some(value) => serde_json::from_str(value).map(Some).map_err(|_| Unclear),
    }
}

fn raw(fields: &Fields) -> Result<Box<RawValue>, Unclear> {
    serde_json::value::to_raw_value(fields).map_err(|_| Unclear)
}

/// The client's capabilities, which `of` has as `name`, without the `url`
/// mode of its elicitation, if it declared that.
fn strip_url(of: &Fields, name: &str) -> Result<Option<Box<RawValue>>, Unclear> {
    let Some(mut capabilities) = object(of, name)? else {
        return Ok(None);
    };
    let Some(mut modes) = object(&capabilities, "elicitation")? else {
        return Ok(None);
    };
    if modes.remove("url").is_none() {
        return Ok(None);
    }
    if modes.is_empty() {
        capabilities.remove("elicitation");
    } else {
        capabilities.insert("elicitation".to_owned(), raw(&modes)?);
    }
    raw(&capabilities).map(Some)
}

/// A message from a server, or a batch of them. `None` for what a client could
/// read as something else: it repeats a key, of which a client may take
/// another value than is taken here (D403), or it holds [`RESERVED`] or
/// [`RESERVED_NUMBER`], under which a client built on `serde_json` may find
/// other JSON.
pub(crate) fn message_of(json: &str) -> Option<Value> {
    parse_unrepeated(json.as_bytes())
        .ok()
        .filter(|message| !holds_reserved(message))
}

fn holds_reserved(json: &Value) -> bool {
    match json {
        Value::Object(members) => {
            members.contains_key(RESERVED)
                || members.contains_key(RESERVED_NUMBER)
                || members.values().any(holds_reserved)
        }
        Value::Array(items) => items.iter().any(holds_reserved),
        _ => false,
    }
}

/// Whether a JSON-RPC message from a server, or one in a batch of them, asks
/// the client to open a URL.
pub fn asks_for_url(message: &Value) -> bool {
    if let Value::Array(batch) = message {
        return batch.iter().any(asks_for_url);
    }
    is_url_request(message)
        || is_url_error(&message["error"])
        || wants_url(&message["result"])
        || wants_url(&message["params"])
}

/// Whether a result, or a task's state, wants a URL opened: among the input
/// it waits for, whatever its `resultType` says, or in the error or result
/// the task ended in.
fn wants_url(state: &Value) -> bool {
    let asks = state["inputRequests"].as_object();
    asks.is_some_and(|asks| asks.values().any(is_url_request))
        || is_url_error(&state["error"])
        || state.get("result").is_some_and(wants_url)
}

/// Compared as a client compares it: -32042.0 is the same number.
fn is_url_error(error: &Value) -> bool {
    error["code"].as_f64() == Some(URL_ELICITATION_REQUIRED.into())
}

/// A message that no one waits for an answer to.
pub(crate) fn is_notice(message: &Value) -> bool {
    message["method"]
        .as_str()
        .is_some_and(|method| method.starts_with("notifications/"))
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

/// Whether a content type names a charset where a byte below 0x80 can be
/// something else than in ASCII, so that text in it could be read as other
/// text than the guard reads. In GBK, Big5 and Shift_JIS such a byte can be
/// half of a character, so a backslash can hide in one.
pub(crate) fn says_other_charset(content_type: &str) -> bool {
    content_type
        .split(';')
        .filter_map(|parameter| parameter.trim().strip_prefix("charset"))
        .filter_map(|value| value.trim_start().strip_prefix('='))
        .any(|charset| !is_like_ascii(charset.trim().trim_matches('"')))
}

/// Whether text is in such a charset without saying so: UTF-16 and UTF-32
/// have a mark or NULs, ISO-2022 has escape sequences.
pub(crate) fn is_other_text(body: &[u8]) -> bool {
    // An escape sequence that picks another charset goes on with one of
    // these; a terminal's colours go on with `[`.
    let picks_charset = |two: &[u8]| two[0] == 0x1b && matches!(two[1], 0x20..=0x2f);
    body.starts_with(b"\xff\xfe")
        || body.starts_with(b"\xfe\xff")
        || body.contains(&0)
        || body.windows(2).any(picks_charset)
}

/// Whether every byte below 0x80 means in `charset` what it does in ASCII,
/// wherever it stands.
fn is_like_ascii(charset: &str) -> bool {
    const NAMES: [&str; 7] = [
        "utf-8",
        "utf8",
        "us-ascii",
        "ascii",
        "latin1",
        "macintosh",
        "euc-jp",
    ];
    const FAMILIES: [&str; 3] = ["iso-8859-", "windows-125", "koi8-"];
    NAMES.contains(&charset) || FAMILIES.iter().any(|family| charset.starts_with(family))
}

/// `text` without what a client may trim off it before it reads it: spaces,
/// byte order marks, and bytes of another charset, one of which can be a
/// space there.
pub(crate) fn trimmed(text: &str) -> &str {
    text.trim_matches(|c: char| {
        c.is_whitespace() || c.is_control() || matches!(c, '\u{feff}' | '\u{fffd}')
    })
}

/// Bytes as a client decodes them: past a byte order mark, with what isn't
/// UTF-8 taken as U+FFFD.
pub(crate) fn decoded(bytes: &[u8]) -> Cow<'_, str> {
    let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(bytes);
    String::from_utf8_lossy(bytes)
}

/// One server-sent event: its bytes as received, and its data as text.
#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    /// Everything up to and including the blank line that ended it.
    pub raw: Vec<u8>,
    /// The `data` lines, joined with a newline, as a client decodes them.
    /// `None` where there are none, as in a comment.
    pub data: Option<String>,
}

impl Event {
    fn of(raw: Vec<u8>) -> Self {
        Self {
            data: data_of(&raw),
            raw,
        }
    }
}

/// Cuts a stream of bytes into events. Each byte is looked at once, however
/// the stream is cut into chunks and events.
#[derive(Default)]
pub struct Events {
    held: Vec<u8>,
    /// Where in `held` the next byte to look at is.
    at: usize,
    /// Where in `held` the line that byte is in starts.
    line: usize,
    /// An event grew past [`MOST_READ`] before it ended.
    too_large: bool,
}

impl Events {
    /// The events `chunk` completes. A partial one is held for the next.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Event> {
        self.held.extend_from_slice(chunk);
        let mut out = Vec::new();
        let mut begun = 0;
        while let Some(&byte) = self.held.get(self.at) {
            let next = match (byte, self.held.get(self.at + 1)) {
                (b'\n', _) => self.at + 1,
                (b'\r', Some(b'\n')) => self.at + 2,
                (b'\r', Some(_)) => self.at + 1,
                // It may be half of CR LF, so it waits for the next byte.
                (b'\r', None) => break,
                _ => {
                    self.at += 1;
                    continue;
                }
            };
            // A blank line ends the event.
            if self.at == self.line {
                out.push(Event::of(self.held[begun..next].to_vec()));
                begun = next;
            }
            (self.at, self.line) = (next, next);
        }
        self.held.drain(..begun);
        self.at -= begun;
        self.line -= begun;
        if self.held.len() > MOST_READ {
            *self = Self {
                too_large: true,
                ..Self::default()
            };
        }
        out
    }

    /// Whether an event grew too big to be read, so the stream can't be
    /// trusted from here on.
    pub fn too_large(&self) -> bool {
        self.too_large
    }

    /// What was held when the stream ended, which no blank line closed.
    pub fn finish(&mut self) -> Option<Event> {
        (self.at, self.line) = (0, 0);
        let held = std::mem::take(&mut self.held);
        (!held.is_empty()).then(|| Event::of(held))
    }
}

/// An event's `data` lines.
fn data_of(raw: &[u8]) -> Option<String> {
    let text = decoded(raw).replace("\r\n", "\n").replace('\r', "\n");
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
        serde_json::from_slice(&out.unwrap().expect("changed")).unwrap()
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

    /// What the gateway takes for a declaration of `url`, or could, though it
    /// isn't written as one. It isn't guessed at, wherever it stands.
    #[test]
    fn what_the_gateway_could_read_another_way_is_unclear() {
        const KEY: &str = RESERVED;
        let new = |declared: &str| {
            format!(
                r#"{{"method":"tools/call","params":{{"_meta":{{"{CAPABILITIES_META}":{declared}}}}}}}"#
            )
        };
        let old = |declared: &str| {
            format!(r#"{{"method":"initialize","params":{{"capabilities":{declared}}}}}"#)
        };
        // The gateway reads each of these as `{"elicitation":{"url":{}}}`.
        let wrapped = [
            format!(r#"{{"{KEY}":"{{\"elicitation\":{{\"url\":{{}}}}}}"}}"#),
            format!(r#"{{"elicitation":{{"{KEY}":"{{\"url\":{{}}}}"}}}}"#),
            r#"{"elicitation":{"\u0024serde_json::private::RawValue":"{\"url\":{}}"}}"#.to_owned(),
            r#"{"elicitation":[null,{}]}"#.to_owned(),
            r#"[null,null,null,null,{"url":{}}]"#.to_owned(),
        ];
        let mut bodies: Vec<String> = wrapped.iter().flat_map(|d| [new(d), old(d)]).collect();
        for value in ["1", "\"1\"", "{}"] {
            let object = format!(r#"{{"{KEY}":{value}}}"#);
            bodies.extend([
                object.clone(),
                format!(r#"{{"id":{object},"method":"ping"}}"#),
                format!(r#"{{"method":"tools/call","params":{object}}}"#),
                format!(r#"{{"method":"tools/call","params":{{"arguments":{{"a":[{object}]}}}}}}"#),
                format!("[{object}]"),
                // Not first, which it becomes once the gateway takes out
                // `_meta`, or the guard `url`.
                format!(r#"{{"method":"x/y","params":{{"_meta":{{}},"{KEY}":{value}}}}}"#),
                format!(r#"{{"method":"x/y","params":{{"a":{{"b":1,"{KEY}":{value}}}}}}}"#),
                new(&format!(
                    r#"{{"elicitation":{{"url":{{}},"{KEY}":{value}}}}}"#
                )),
                old(&format!(
                    r#"{{"elicitation":{{"url":{{}},"{KEY}":{value}}}}}"#
                )),
                new(&format!(
                    r#"{{"elicitation":{{"url":{{}}}},"{KEY}":{value}}}"#
                )),
                new(r#"{"elicitation":{"url":{}}}"#).replacen(
                    '{',
                    &format!(r#"{{"a":1,"{KEY}":{value},"#),
                    1,
                ),
            ]);
        }
        bodies.extend(
            [
                r#"{"method":"initialize","params":["2025-11-25",{"elicitation":{"url":{}}}]}"#,
                r#"{"method":"tools/call","params":{"_meta":[1]}}"#,
                r#"{"method":"tools/call","params":"x"}"#,
            ]
            .map(str::to_owned),
        );
        for body in bodies {
            assert!(serde_json::from_str::<IgnoredAny>(&body).is_ok(), "{body}");
            assert_eq!(without_url_mode(body.as_bytes()), Err(Unclear), "{body}");
        }
    }

    /// Text that names the key is no key.
    #[test]
    fn the_reserved_key_as_text_changes_nothing() {
        let body = r#"{"method":"tools/call","params":{"arguments":{"code":"$serde_json::private::RawValue","x":"{\"$serde_json::private::RawValue\":1}"}}}"#;
        assert_eq!(without_url_mode(body.as_bytes()), Ok(None));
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
                Ok(None),
                "{body}"
            );
        }
        assert_eq!(without_url_mode(b"not json"), Ok(None));
        assert_eq!(without_url_mode(b""), Ok(None));
    }

    #[test]
    fn an_initialize_capability_is_read_only_in_initialize() {
        // `params.capabilities` means the client's only for `initialize`.
        let mut body = initialize(json!({ "url": {} }));
        body["method"] = "tools/call".into();
        assert_eq!(without_url_mode(body.to_string().as_bytes()), Ok(None));
    }

    #[test]
    fn the_other_bytes_stay_as_sent() {
        let body = r#"{"jsonrpc":"2.0","id":12345678901234567890123,"method":"tools/call","params":{"name":"a_b","arguments":{"n":12345678901234567890123,"f":1.50,"s":"é"},"_meta":{"io.modelcontextprotocol/clientCapabilities":{"elicitation":{"form":{},"url":{}}}}}}"#
            .as_bytes();
        let out = without_url_mode(body).unwrap().expect("changed");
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
        let fraction = r#"{"id":3,"error":{"code":-32042.0,"message":"m"}}"#;
        assert!(asks_for_url(&serde_json::from_str(fraction).unwrap()));
    }

    #[test]
    fn a_task_or_a_batch_can_ask_for_a_url() {
        let ask = json!({ "method": "elicitation/create",
                          "params": { "mode": "url", "url": "https://x.test/" } });
        let form = json!({ "method": "elicitation/create", "params": { "message": "m" } });
        let error = json!({ "code": -32042, "message": "m" });
        let get = |task: Value| json!({ "jsonrpc": "2.0", "id": 1, "result": task });
        let notice = |task: Value| json!({ "jsonrpc": "2.0", "method": "notifications/tasks", "params": task });
        for of in [get, notice] {
            for task in [
                json!({ "status": "input_required", "inputRequests": { "f": form, "k": ask } }),
                json!({ "status": "failed", "error": error }),
                json!({ "status": "completed", "result": {
                    "resultType": "input_required", "inputRequests": { "k": ask } } }),
            ] {
                assert!(asks_for_url(&of(task.clone())), "{task}");
                assert!(asks_for_url(&json!([1, of(task.clone())])), "{task}");
            }
            for task in [
                json!({ "status": "working" }),
                json!({ "status": "input_required", "inputRequests": { "k": form } }),
                json!({ "status": "failed", "error": { "code": -32603, "message": "m" } }),
                json!({ "status": "completed", "result": { "content": [] } }),
            ] {
                assert!(!asks_for_url(&of(task.clone())), "{task}");
            }
        }
        assert!(!asks_for_url(&json!([])));
    }

    fn events(chunks: &[&[u8]]) -> (Vec<Event>, Option<Event>) {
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
        assert_eq!(rest, None);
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

    /// A chunk of nothing but event ends, and one event in tiny chunks, are
    /// read in time that grows with their size. It took minutes when each
    /// event moved the rest and each chunk was read from the event's start.
    #[test]
    fn many_events_and_many_chunks_take_no_longer_than_their_bytes() {
        let begun = std::time::Instant::now();
        let (out, rest) = events(&[&vec![b'\n'; 1 << 20]]);
        assert_eq!((out.len(), rest), (1 << 20, None));
        let mut cutter = Events::default();
        for _ in 0..(1 << 20) / 16 {
            assert_eq!(cutter.push(b"data: 9 bytes..\n"), []);
        }
        assert_eq!(cutter.push(b"\n").len(), 1);
        let took = begun.elapsed();
        assert!(took < std::time::Duration::from_secs(10), "{took:?}");
    }

    #[test]
    fn what_no_blank_line_closed_comes_back_at_the_end() {
        let (out, rest) = events(&[b"data: a\n\ndata: b"]);
        assert_eq!(out.len(), 1);
        let rest = rest.expect("held");
        assert_eq!(rest.raw, b"data: b");
        assert_eq!(rest.data.as_deref(), Some("b"));
    }

    #[test]
    fn data_is_decoded_as_a_client_decodes_it() {
        let (out, _) = events(&[b"\xef\xbb\xbfdata: \xff\n\n"]);
        assert_eq!(out[0].data.as_deref(), Some("\u{fffd}"));
        assert_eq!(out[0].raw, b"\xef\xbb\xbfdata: \xff\n\n");
    }
}
