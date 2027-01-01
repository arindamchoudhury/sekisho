//! What a request to an agent may be, and the IDs it and the answer name.
//!
//! The body is parsed strictly: one JSON object, no repeated key at any
//! depth, at most 64 levels and nothing after it. The agent reads the same
//! bytes, and parsers differ on a repeated key, so a request that could be
//! read two ways is refused rather than guessed at (D248).

use std::collections::HashSet;
use std::fmt;

use serde::Deserializer;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

/// The most levels of objects and arrays a request may have.
pub const MAX_DEPTH: usize = 64;
/// The most of a request's body Sekisho reads and passes to an agent. The
/// gateway asks the hook for this much and answers a larger body with 413.
pub const MAX_BODY: usize = 2 * 1024 * 1024;
/// An ID longer than this is not recorded or accepted.
const MAX_ID: usize = 1024;
/// The most IDs an answer may name, and the most entries of an error's `data`.
/// Each ID is a write before the answer goes on, and a real answer names a
/// task and a context.
const MOST_NAMED: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A2aVersion {
    V03,
    V10,
}

impl A2aVersion {
    /// As the protocol writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            A2aVersion::V03 => "0.3",
            A2aVersion::V10 => "1.0",
        }
    }
}

/// A request that passed [`check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A2aCall {
    /// The version the method belongs to.
    pub version: A2aVersion,
    pub method: String,
    /// The answer is a stream of events.
    pub streaming: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum A2aRefusal {
    /// Not one JSON object: empty, malformed, not UTF-8, trailing data, a
    /// scalar, or more than 64 levels deep.
    NotJson,
    Batch,
    DuplicateKey,
    /// A key Sekisho reads, spelled another way (`Params`, `task_id`).
    RespelledKey,
    MethodNotAllowed,
    PushNotifications,
    ListTasks,
}

impl A2aRefusal {
    /// The `reason` a refusal carries, stable.
    pub fn reason(self) -> &'static str {
        match self {
            A2aRefusal::NotJson => "not_json",
            A2aRefusal::Batch => "batch",
            A2aRefusal::DuplicateKey => "duplicate_key",
            A2aRefusal::RespelledKey => "respelled_key",
            A2aRefusal::MethodNotAllowed => "method_not_allowed",
            A2aRefusal::PushNotifications => "push_notifications",
            A2aRefusal::ListTasks => "list_tasks",
        }
    }

    /// What it says to a person.
    pub fn message(self) -> &'static str {
        match self {
            A2aRefusal::NotJson => {
                "the request isn't one JSON object (at most 64 levels deep, nothing after it)"
            }
            A2aRefusal::Batch => "Sekisho doesn't pass batches of requests to agents",
            A2aRefusal::DuplicateKey => "the request repeats a key, so it could be read two ways",
            A2aRefusal::RespelledKey => {
                "the request spells a key another way than the protocol does (another case, or \
                 with underscores), which some agents read as the same key"
            }
            A2aRefusal::MethodNotAllowed => "Sekisho doesn't pass this method to agents",
            A2aRefusal::PushNotifications => {
                "Sekisho doesn't allow push notifications: an agent would send task updates \
                 to an address Sekisho can't govern"
            }
            A2aRefusal::ListTasks => {
                "listing tasks is allowed only for agents that are told who is calling, so \
                 each person sees their own"
            }
        }
    }
}

/// Task and context IDs, each once, in the order they were named.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskIds {
    pub tasks: Vec<String>,
    pub contexts: Vec<String>,
}

impl TaskIds {
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.contexts.is_empty()
    }

    fn task(&mut self, id: &Value) {
        push_id(&mut self.tasks, id);
    }

    fn context(&mut self, id: &Value) {
        push_id(&mut self.contexts, id);
    }

    /// Without the IDs that were named before.
    fn each_once(mut self) -> Self {
        for list in [&mut self.tasks, &mut self.contexts] {
            let mut known = HashSet::new();
            list.retain(|id| known.insert(id.clone()));
        }
        self
    }
}

/// An answer names, or could name, more IDs than any has a use for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooManyIds;

fn push_id(list: &mut Vec<String>, id: &Value) {
    if let Some(id) = id.as_str().filter(|s| !s.is_empty() && s.len() <= MAX_ID) {
        list.push(id.to_owned());
    }
}

// ---- strict parsing ----

const REPEATED: &str = "sekisho: repeated key";
const TOO_DEEP: &str = "sekisho: too deep";

/// A JSON value that refuses a repeated key and too many levels as it is
/// read, so nothing it drops is ever seen by the agent but not by Sekisho.
struct Strict {
    depth: usize,
    /// The most levels it may have.
    most: usize,
}

impl Strict {
    /// For what is in an object or array of this one.
    fn inner(&self) -> Self {
        Strict {
            depth: self.depth + 1,
            most: self.most,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number))
    }

    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        if self.depth > self.most {
            return Err(de::Error::custom(TOO_DEEP));
        }
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(self.inner())? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        if self.depth > self.most {
            return Err(de::Error::custom(TOO_DEEP));
        }
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(self.inner())?;
            if out.insert(key, value).is_some() {
                return Err(de::Error::custom(REPEATED));
            }
        }
        Ok(Value::Object(out))
    }
}

/// Any one JSON value in which no object repeats a key, at most `most` levels
/// deep.
fn strict(json: &[u8], most: usize) -> serde_json::Result<Value> {
    let mut de = serde_json::Deserializer::from_slice(json);
    let value = Strict { depth: 1, most }.deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

/// Parses any JSON, a batch too, and refuses a repeated key at any depth. It
/// may be as deep as `serde_json` reads. For the answers of an MCP server,
/// whose rules are not an agent's (D403).
pub fn parse_unrepeated(json: &[u8]) -> serde_json::Result<Value> {
    strict(json, usize::MAX)
}

/// Parses `body` strictly: one JSON object, no repeated key at any depth,
/// at most [`MAX_DEPTH`] levels, nothing after it.
pub fn parse(body: &[u8]) -> Result<Value, A2aRefusal> {
    match parse_answer(body)? {
        value @ Value::Object(_) => Ok(value),
        _ => Err(A2aRefusal::NotJson),
    }
}

/// Parses an agent's answer as strictly as [`parse`] does a request, since a
/// client may read a repeated key either way too. A lone string or number is
/// allowed: it names nothing.
pub fn parse_answer(body: &[u8]) -> Result<Value, A2aRefusal> {
    let value = strict(body, MAX_DEPTH).map_err(|e| {
        if e.to_string().contains(REPEATED) {
            A2aRefusal::DuplicateKey
        } else {
            A2aRefusal::NotJson
        }
    })?;
    match value {
        Value::Array(_) => Err(A2aRefusal::Batch),
        value => Ok(value),
    }
}

// ---- methods ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Send,
    Task,
    List,
}

struct Method {
    name: &'static str,
    version: A2aVersion,
    kind: Kind,
    streaming: bool,
}

const METHODS: [Method; 12] = [
    Method {
        name: "SendMessage",
        version: A2aVersion::V10,
        kind: Kind::Send,
        streaming: false,
    },
    Method {
        name: "SendStreamingMessage",
        version: A2aVersion::V10,
        kind: Kind::Send,
        streaming: true,
    },
    Method {
        name: "GetTask",
        version: A2aVersion::V10,
        kind: Kind::Task,
        streaming: false,
    },
    Method {
        name: "CancelTask",
        version: A2aVersion::V10,
        kind: Kind::Task,
        streaming: false,
    },
    Method {
        name: "SubscribeToTask",
        version: A2aVersion::V10,
        kind: Kind::Task,
        streaming: true,
    },
    Method {
        name: "ListTasks",
        version: A2aVersion::V10,
        kind: Kind::List,
        streaming: false,
    },
    Method {
        name: "message/send",
        version: A2aVersion::V03,
        kind: Kind::Send,
        streaming: false,
    },
    Method {
        name: "message/stream",
        version: A2aVersion::V03,
        kind: Kind::Send,
        streaming: true,
    },
    Method {
        name: "tasks/get",
        version: A2aVersion::V03,
        kind: Kind::Task,
        streaming: false,
    },
    Method {
        name: "tasks/cancel",
        version: A2aVersion::V03,
        kind: Kind::Task,
        streaming: false,
    },
    Method {
        name: "tasks/resubscribe",
        version: A2aVersion::V03,
        kind: Kind::Task,
        streaming: true,
    },
    Method {
        name: "tasks/list",
        version: A2aVersion::V03,
        kind: Kind::List,
        streaming: false,
    },
];

fn method_of(call: &A2aCall) -> Option<&'static Method> {
    METHODS.iter().find(|m| m.name == call.method)
}

/// A key as a lenient parser may read it: in lower case and without `_`
/// (ProtoJSON also reads the proto spelling `task_id`; Go's and .NET's JSON
/// readers match a key whatever its case). `ſ` is `s` to Go's reader.
fn fold(key: &str) -> String {
    folded(key).collect()
}

/// The characters of [`fold`].
fn folded(key: &str) -> impl Iterator<Item = char> {
    key.chars()
        .filter(|c| *c != '_')
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ſ' { 's' } else { c })
}

/// Whether `key`, in lower case and without `_`, holds
/// `pushnotification`.
fn is_push_key(key: &str) -> bool {
    fold(key).contains("pushnotification")
}

/// The keys Sekisho reads in a request, by the object that holds them.
const TOP_KEYS: [&str; 2] = ["method", "params"];
const PARAMS_KEYS: [&str; 4] = ["id", "name", "message", "configuration"];
const MESSAGE_KEYS: [&str; 3] = ["taskId", "contextId", "referenceTaskIds"];

/// Whether `object` has a key that a lenient parser would read as one of
/// `known` although it is spelled another way. Sekisho reads only the exact
/// spelling, so the agent could be told something Sekisho never saw (D290).
fn respelled(object: Option<&Value>, known: &[&str]) -> bool {
    let Some(Value::Object(map)) = object else {
        return false;
    };
    map.keys().any(|key| {
        let folded = fold(key);
        known.iter().any(|name| folded == fold(name) && key != name)
    })
}

/// Whether the request spells any key Sekisho reads another way.
fn has_respelled_key(value: &Value) -> bool {
    let params = value.get("params");
    respelled(Some(value), &TOP_KEYS)
        || respelled(params, &PARAMS_KEYS)
        || respelled(params.and_then(|p| p.get("message")), &MESSAGE_KEYS)
}

/// Whether any key at any depth of `value` is a push notification key.
fn has_push_key(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(k, v)| is_push_key(k) || has_push_key(v)),
        Value::Array(list) => list.iter().any(has_push_key),
        _ => false,
    }
}

/// [`check`], keeping what it parsed.
pub fn inspect(body: &[u8], caller_identity: bool) -> Result<(A2aCall, Value), A2aRefusal> {
    let value = parse(body)?;
    if has_respelled_key(&value) {
        return Err(A2aRefusal::RespelledKey);
    }
    let name = value
        .get("method")
        .and_then(Value::as_str)
        .ok_or(A2aRefusal::MethodNotAllowed)?;
    let method = METHODS
        .iter()
        .find(|m| m.name == name)
        .ok_or(A2aRefusal::MethodNotAllowed)?;
    if method.kind == Kind::List && !caller_identity {
        return Err(A2aRefusal::ListTasks);
    }
    if method.kind == Kind::Send
        && value
            .pointer("/params/configuration")
            .is_some_and(has_push_key)
    {
        return Err(A2aRefusal::PushNotifications);
    }
    let call = A2aCall {
        version: method.version,
        method: method.name.to_owned(),
        streaming: method.streaming,
    };
    Ok((call, value))
}

/// Whether `body` may go to an agent, and what it asks for.
pub fn check(body: &[u8], caller_identity: bool) -> Result<A2aCall, A2aRefusal> {
    inspect(body, caller_identity).map(|(call, _)| call)
}

/// The request's `id`, for an error that answers it: a string, a number or
/// `null`.
pub fn request_id(body: &Value) -> Value {
    match body.get("id") {
        Some(id @ (Value::String(_) | Value::Number(_))) => id.clone(),
        _ => Value::Null,
    }
}

// ---- IDs ----

/// The IDs a request names: `params.id` (and `params.name`, `tasks/<id>`)
/// of the task methods, and `params.message.taskId`, `contextId` and
/// `referenceTaskIds` of the sends. Both `id` and `name` are named when both
/// are given, because the agent may read either.
pub fn named_ids(call: &A2aCall, body: &Value) -> TaskIds {
    let mut ids = TaskIds::default();
    let Some(method) = method_of(call) else {
        return ids;
    };
    let params = body.get("params");
    match method.kind {
        Kind::Task => {
            if let Some(id) = params.and_then(|p| p.get("id")) {
                ids.task(id);
            }
            if let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) {
                ids.task(&Value::String(
                    name.strip_prefix("tasks/").unwrap_or(name).to_owned(),
                ));
            }
        }
        Kind::Send => {
            let Some(message) = params.and_then(|p| p.get("message")) else {
                return ids;
            };
            if let Some(id) = message.get("taskId") {
                ids.task(id);
            }
            if let Some(id) = message.get("contextId") {
                ids.context(id);
            }
            for id in message
                .get("referenceTaskIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                ids.task(id);
            }
        }
        Kind::List => {}
    }
    ids.each_once()
}

/// The IDs an answer names: a JSON answer (with or without its JSON-RPC
/// envelope), or one event of a stream. A list of tasks names none, because
/// the agent's word on whose they are is not an owner.
///
/// Each ID a client could read is named, whatever the interface's version:
/// an agent can answer in the other one's shape, in several shapes, or with
/// a key spelled another way (see [`fold`]). Agents do write `context_id`,
/// so such an answer isn't refused as a request is.
pub fn answer_ids(value: &Value) -> Result<TaskIds, TooManyIds> {
    let mut ids = TaskIds::default();
    let mut results: Vec<&Value> = spelled(value, "result").collect();
    for data in spelled(value, "error").flat_map(|error| spelled(error, "data")) {
        match data {
            Value::Array(details) => results.extend(details),
            data => results.push(data),
        }
    }
    if results.len() > MOST_NAMED {
        return Err(TooManyIds);
    }
    // What stands beside a result or an error, or without either.
    results.push(value);
    for result in results {
        for task in spelled(result, "task") {
            from_task(task, &mut ids);
        }
        for name in ["message", "statusUpdate", "artifactUpdate"] {
            spelled(result, name).for_each(|event| from_event(event, &mut ids));
        }
        // What isn't wrapped: any answer in 0.3, whose `kind` a client may
        // not look at, and in 1.0 what GetTask and CancelTask answer. Only a
        // task has an `id` that is a task's: beside a context, or a `status`
        // that is more than a code. Beside `jsonrpc` it is the request's.
        let is_task = spelled(result, "status").any(Value::is_object)
            || spelled(result, "kind").any(|kind| kind == "task")
            || spelled(result, "contextId").next().is_some();
        if is_task && result.get("jsonrpc").is_none() {
            from_task(result, &mut ids);
        }
        from_event(result, &mut ids);
    }
    let ids = ids.each_once();
    if ids.tasks.len() + ids.contexts.len() > MOST_NAMED {
        return Err(TooManyIds);
    }
    Ok(ids)
}

/// The values of `object` whose key a client could read as `name`.
fn spelled<'a>(object: &'a Value, name: &'static str) -> impl Iterator<Item = &'a Value> {
    object
        .as_object()
        .into_iter()
        .flatten()
        .filter(move |(key, _)| folded(key).eq(folded(name)))
        .map(|(_, value)| value)
}

fn from_task(task: &Value, ids: &mut TaskIds) {
    spelled(task, "id").for_each(|id| ids.task(id));
    from_event(task, ids);
}

/// A message or an update, or a task but for its own ID.
fn from_event(event: &Value, ids: &mut TaskIds) {
    let messages = spelled(event, "status").flat_map(|status| spelled(status, "message"));
    for named in std::iter::once(event).chain(messages) {
        spelled(named, "taskId").for_each(|id| ids.task(id));
        spelled(named, "contextId").for_each(|id| ids.context(id));
    }
}
