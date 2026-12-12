//! Models that call tools (plan 5, task 17): what a real coding tool needs to
//! list an MCP server's tools and call one, with no model behind it.
//!
//! A model whose name starts with [`PREFIX`] reads the request it is sent:
//!
//! - the **tools the request offers** are recorded with it (`"tools"` in
//!   `GET /_requests`), so a test sees which tools the coding tool listed
//!   for its model, whatever the request's format;
//! - a prompt holding `E2ECALL:<tool>:<arguments>` makes the model call the
//!   offered tool whose name is, or ends with, `<tool>` (`~<text>`: whose
//!   description ends with `<text>`, for a tool that cuts long names) (so `echo` finds
//!   `mcp__sekisho-pay__open_echo`), with the arguments, which are JSON
//!   written as base64url so that no format's quoting touches them
//!   ([`directive_text`] writes one);
//! - after it, `E2ETHEN:<tool>:<arguments>` names a call to make once the
//!   one before it has been answered ([`then_text`]), so a test can change
//!   what is offered between the calls;
//! - `E2EWAIT:<milliseconds>` has it wait that long before its first call
//!   ([`pause`]), as a real model takes a while;
//! - an argument that says `$conversation_id` is given the one the last
//!   answer named (`conversation_id: …`), so a test can fetch an agent's
//!   result;
//! - once the conversation holds as many tool answers as there are calls
//!   named, the model says what the last tool said, so the tool's own output
//!   shows that the calls came back.
//!
//! Anthropic's Messages, OpenAI's Responses and Gemini's `generateContent`
//! are answered, each streamed or not (the three formats the release 1
//! tools use for their default models).

use axum::body::Body;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use std::time::Duration;

/// A model name that starts with this calls tools.
pub const PREFIX: &str = "caller-";

/// The tokens every answer reports, as the other models' do.
const PROMPT: u64 = 1000;

/// What a caller model does with a request.
#[derive(Debug, Clone, PartialEq)]
pub enum Move {
    /// Calls the tool `name` with `args`, in `namespace` where the request
    /// offered it as one of a namespace's tools (Codex does).
    Call {
        namespace: Option<String>,
        name: String,
        args: Value,
        /// Which of the prompt's calls this is, from 0: it makes the call's
        /// ID, which a conversation of several calls needs to be its own.
        step: usize,
    },
    /// Answers with text.
    Say(String),
}

/// The text a prompt holds to make a caller model call `tool` with `args`.
pub fn directive_text(tool: &str, args: &Value) -> String {
    format!(
        "E2ECALL:{tool}:{}",
        URL_SAFE_NO_PAD.encode(args.to_string())
    )
}

/// The text that follows a [`directive_text`] to make a call after the one
/// before it was answered.
pub fn then_text(tool: &str, args: &Value) -> String {
    format!(
        "E2ETHEN:{tool}:{}",
        URL_SAFE_NO_PAD.encode(args.to_string())
    )
}

/// A tool a request offers.
struct Offered {
    /// Its namespace, if it is one of a namespace's tools.
    namespace: Option<String>,
    name: String,
    description: String,
}

fn offer(namespace: Option<String>, tool: &Value) -> Option<Offered> {
    Some(Offered {
        namespace,
        name: tool["name"].as_str()?.to_owned(),
        description: tool["description"].as_str().unwrap_or_default().to_owned(),
    })
}

/// The tools `body` offers, in Anthropic's, OpenAI's (Chat and Responses) or
/// Gemini's format. A Responses namespace is not itself a tool: its tools are.
fn offered_tools(body: &Value) -> Vec<Offered> {
    let mut found = Vec::new();
    for tool in body["tools"].as_array().into_iter().flatten() {
        if tool["type"] == "namespace" {
            let space = tool["name"].as_str().map(str::to_owned);
            let inner = tool["tools"].as_array().into_iter().flatten();
            found.extend(inner.filter_map(|t| offer(space.clone(), t)));
            continue;
        }
        found.extend(offer(None, tool));
        found.extend(offer(None, &tool["function"]));
        let declared = tool["functionDeclarations"].as_array().into_iter();
        found.extend(declared.flatten().filter_map(|t| offer(None, t)));
    }
    found
}

/// The names of the tools `body` offers (a namespace's tools by their own
/// names).
pub fn offered(body: &Value) -> Vec<String> {
    offered_tools(body).into_iter().map(|t| t.name).collect()
}

/// The calls a prompt in `body` asks for, in order: the first
/// `E2ECALL:`, and each `E2ETHEN:` that follows it after a space. A request
/// can hold the prompt more than once; only the first is read.
fn directives(body: &Value) -> Vec<(String, Value)> {
    let text = body.to_string();
    let Some(at) = text.find("E2ECALL:") else {
        return Vec::new();
    };
    let mut rest = &text[at + "E2ECALL:".len()..];
    let mut found = Vec::new();
    while let Some((tool, after)) = rest.split_once(':') {
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(after.len());
        let Some(args) = URL_SAFE_NO_PAD
            .decode(&after[..end])
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
        else {
            break;
        };
        found.push((tool.to_owned(), args));
        match after[end..].strip_prefix(" E2ETHEN:") {
            Some(next) => rest = next,
            None => break,
        }
    }
    found
}

/// The text of a tool result's content: a string, or a list of text parts.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().map(text_of).collect::<Vec<_>>().join(" "),
        Value::Object(o) if o.contains_key("text") => text_of(&o["text"]),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// What each tool answer in `body` said, in order, in any format:
/// Anthropic's `tool_result`, Responses' `function_call_output`, Gemini's
/// `functionResponse` and Chat's `tool` message.
fn answers(body: &Value) -> Vec<String> {
    fn walk(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(o) => {
                match o.get("type").and_then(Value::as_str) {
                    Some("tool_result") => found.push(text_of(&o["content"])),
                    Some("function_call_output") => found.push(text_of(&o["output"])),
                    _ => {}
                }
                if let Some(r) = o.get("functionResponse") {
                    found.push(text_of(&r["response"]));
                }
                if o.get("role").and_then(Value::as_str) == Some("tool") {
                    found.push(text_of(&o["content"]));
                }
                o.values().for_each(|v| walk(v, found));
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(body, &mut found);
    found
}

/// An argument that says `$conversation_id` is given the `conversation_id:`
/// of the last answer that had one, as a model reads it there.
fn hand_on(args: &mut Value, answered: &[String]) {
    let Some(id) = answered.iter().rev().find_map(|said| {
        let after = said.split("conversation_id: ").nth(1)?;
        let id: String = after
            .chars()
            .take_while(|c| c.is_ascii_hexdigit() || *c == '-')
            .collect();
        (!id.is_empty()).then_some(id)
    }) else {
        return;
    };
    for value in args.as_object_mut().into_iter().flatten().map(|(_, v)| v) {
        if value == "$conversation_id" {
            *value = json!(id);
        }
    }
}

/// How long `body`'s prompt has the model wait before its first call
/// (`E2EWAIT:<milliseconds>`). A real model takes a while to answer; a coding
/// tool can still be connecting to a server when one that answers at once
/// calls its tool.
pub fn pause(body: &Value) -> Option<Duration> {
    if !answers(body).is_empty() {
        return None;
    }
    let text = body.to_string();
    let after = &text[text.find("E2EWAIT:")? + "E2EWAIT:".len()..];
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().map(Duration::from_millis)
}

/// [`decide`], after the wait the prompt asks for.
pub async fn answer(body: &Value) -> Move {
    if let Some(wait) = pause(body) {
        tokio::time::sleep(wait).await;
    }
    decide(body)
}

/// What the model does with `body`.
pub fn decide(body: &Value) -> Move {
    let (answered, asked) = (answers(body), directives(body));
    // Every call named has been answered (or none was named, and one was
    // made anyway): the last answer is what there is to say.
    if let Some(said) = answered.last().filter(|_| answered.len() >= asked.len()) {
        return Move::Say(format!("The tool said: {said}"));
    }
    let tools = offered_tools(body);
    let step = answered.len();
    match asked.into_iter().nth(step) {
        Some((tool, mut args)) => {
            hand_on(&mut args, &answered);
            // `~echo` is a tool whose description ends with "echo": what a
            // model chooses by where a tool has cut the name.
            let about = tool.strip_prefix('~');
            let found = match about {
                Some(end) => tools
                    .iter()
                    .find(|t| t.description.trim_end_matches('.').ends_with(end)),
                None => tools
                    .iter()
                    .find(|t| t.name == tool)
                    .or_else(|| tools.iter().find(|t| t.name.ends_with(&tool))),
            };
            match found {
                Some(found) => Move::Call {
                    namespace: found.namespace.clone(),
                    name: found.name.clone(),
                    args,
                    step,
                },
                // Pi keeps MCP tools out of the model's tools: a model there
                // writes a script that finds the tool and calls it.
                None if tools.iter().any(|t| t.name == "codemode") => {
                    let query = about.unwrap_or(&tool);
                    Move::Call {
                        namespace: None,
                        step,
                        name: "codemode".into(),
                        args: json!({ "code": format!(
                            "const hits = await searchTools(\"{query}\", {{ limit: 1 }});\n\
                             if (!hits.length) return \"no tool {query}\";\n\
                             const r = await tools[hits[0].name]({args});\n\
                             return (r.content || []).map((c) => c.text).join(\" \");",
                            args = args
                        ) }),
                    }
                }
                None => Move::Say(format!(
                    "No tool {tool} among {:?}",
                    tools.iter().map(|t| &t.name).collect::<Vec<_>>()
                )),
            }
        }
        None => Move::Say(format!("Hi, with {} tools", tools.len())),
    }
}

fn events(events: Vec<(String, Value)>, named: bool) -> Response {
    let mut out = String::new();
    for (name, value) in events {
        if named {
            out.push_str(&format!("event: {name}\n"));
        }
        out.push_str(&format!("data: {value}\n\n"));
    }
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from(out),
    )
        .into_response()
}

fn json_response(value: Value) -> Response {
    axum::Json(value).into_response()
}

/// An answer in Anthropic's Messages format.
pub fn anthropic(model: &str, stream: bool, mv: &Move) -> Response {
    let (block, stop) = match mv {
        Move::Call {
            name, args, step, ..
        } => (
            json!({ "type": "tool_use", "id": format!("toolu_mock{step}"), "name": name, "input": args }),
            "tool_use",
        ),
        Move::Say(text) => (json!({ "type": "text", "text": text }), "end_turn"),
    };
    let usage = json!({ "input_tokens": PROMPT, "output_tokens": 1 });
    if !stream {
        return json_response(json!({
            "id": "msg_mock", "type": "message", "role": "assistant", "model": model,
            "content": [block], "stop_reason": stop, "stop_sequence": null, "usage": usage,
        }));
    }
    let (start, delta) = match mv {
        Move::Call {
            name, args, step, ..
        } => (
            json!({ "type": "tool_use", "id": format!("toolu_mock{step}"), "name": name, "input": {} }),
            json!({ "type": "input_json_delta", "partial_json": args.to_string() }),
        ),
        Move::Say(text) => (
            json!({ "type": "text", "text": "" }),
            json!({ "type": "text_delta", "text": text }),
        ),
    };
    events(
        vec![
            (
                "message_start".into(),
                json!({ "type": "message_start", "message": {
                    "id": "msg_mock", "type": "message", "role": "assistant", "model": model,
                    "content": [], "stop_reason": null, "stop_sequence": null,
                    "usage": { "input_tokens": PROMPT, "output_tokens": 1 },
                } }),
            ),
            (
                "content_block_start".into(),
                json!({ "type": "content_block_start", "index": 0, "content_block": start }),
            ),
            (
                "content_block_delta".into(),
                json!({ "type": "content_block_delta", "index": 0, "delta": delta }),
            ),
            (
                "content_block_stop".into(),
                json!({ "type": "content_block_stop", "index": 0 }),
            ),
            (
                "message_delta".into(),
                json!({ "type": "message_delta",
                    "delta": { "stop_reason": stop, "stop_sequence": null },
                    "usage": { "output_tokens": 1 } }),
            ),
            ("message_stop".into(), json!({ "type": "message_stop" })),
        ],
        true,
    )
}

/// What a Responses answer holds for `mv`: a function call (in its
/// namespace, if it has one) or a message.
fn responses_item(mv: &Move, status: &str) -> Value {
    match mv {
        Move::Call {
            namespace,
            name,
            args,
            step,
        } => {
            let mut call = json!({
                "type": "function_call", "id": format!("fc_mock{step}"),
                "call_id": format!("call_mock{step}"), "name": name,
                "arguments": args.to_string(), "status": status,
            });
            if let Some(space) = namespace {
                call["namespace"] = json!(space);
            }
            call
        }
        Move::Say(text) => json!({
            "type": "message", "id": "msg_mock", "status": status, "role": "assistant",
            "content": [{ "type": "output_text", "text": text, "annotations": [] }],
        }),
    }
}

/// An answer in OpenAI's Responses format.
pub fn responses(model: &str, stream: bool, mv: &Move) -> Response {
    let usage = json!({
        "input_tokens": PROMPT, "input_tokens_details": { "cached_tokens": 0 },
        "output_tokens": 1, "output_tokens_details": { "reasoning_tokens": 0 },
        "total_tokens": PROMPT + 1,
    });
    let item = |status: &str| responses_item(mv, status);
    let response = |status: &str, output: Value, usage: Value| {
        json!({
            "id": "resp_mock", "object": "response", "created_at": 0, "status": status,
            "model": model, "output": output, "usage": usage,
            "error": null, "incomplete_details": null,
        })
    };
    if !stream {
        return json_response(response("completed", json!([item("completed")]), usage));
    }
    let mut list = vec![
        (
            "response.created",
            json!({ "response": response("in_progress", json!([]), Value::Null) }),
        ),
        (
            "response.output_item.added",
            json!({ "output_index": 0, "item": match mv {
                Move::Call { .. } => {
                    let mut started = responses_item(mv, "in_progress");
                    started["arguments"] = json!("");
                    started
                }
                Move::Say(_) => json!({
                    "type": "message", "id": "msg_mock", "status": "in_progress",
                    "role": "assistant", "content": [],
                }),
            } }),
        ),
    ];
    match mv {
        Move::Call { args, step, .. } => {
            list.push((
                "response.function_call_arguments.delta",
                json!({ "item_id": format!("fc_mock{step}"), "output_index": 0,
                    "delta": args.to_string() }),
            ));
            list.push((
                "response.function_call_arguments.done",
                json!({ "item_id": format!("fc_mock{step}"), "output_index": 0,
                    "arguments": args.to_string() }),
            ));
        }
        Move::Say(text) => {
            list.push((
                "response.content_part.added",
                json!({ "item_id": "msg_mock", "output_index": 0, "content_index": 0,
                    "part": { "type": "output_text", "text": "", "annotations": [] } }),
            ));
            list.push((
                "response.output_text.delta",
                json!({ "item_id": "msg_mock", "output_index": 0, "content_index": 0,
                    "delta": text, "logprobs": [] }),
            ));
            list.push((
                "response.output_text.done",
                json!({ "item_id": "msg_mock", "output_index": 0, "content_index": 0,
                    "text": text, "logprobs": [] }),
            ));
            list.push((
                "response.content_part.done",
                json!({ "item_id": "msg_mock", "output_index": 0, "content_index": 0,
                    "part": { "type": "output_text", "text": text, "annotations": [] } }),
            ));
        }
    }
    list.push((
        "response.output_item.done",
        json!({ "output_index": 0, "item": item("completed") }),
    ));
    list.push((
        "response.completed",
        json!({ "response": response("completed", json!([item("completed")]), usage) }),
    ));
    events(
        list.into_iter()
            .enumerate()
            .map(|(i, (name, mut value))| {
                value["type"] = json!(name);
                value["sequence_number"] = json!(i);
                (name.to_owned(), value)
            })
            .collect(),
        true,
    )
}

/// An answer in Gemini's `generateContent` format.
pub fn gemini(model: &str, stream: bool, mv: &Move) -> Response {
    let part = match mv {
        Move::Call { name, args, .. } => json!({ "functionCall": { "name": name, "args": args } }),
        Move::Say(text) => json!({ "text": text }),
    };
    let chunk = json!({
        "candidates": [{
            "content": { "role": "model", "parts": [part] },
            "finishReason": "STOP", "index": 0,
        }],
        "usageMetadata": {
            "promptTokenCount": PROMPT, "candidatesTokenCount": 1,
            "totalTokenCount": PROMPT + 1,
        },
        "modelVersion": model,
    });
    if !stream {
        return json_response(chunk);
    }
    let body = format!("data: {chunk}\r\n\r\n");
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Body::from(body),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anthropic_request(prompt: &str) -> Value {
        json!({
            "model": "caller-claude",
            "tools": [
                { "name": "Bash", "input_schema": {} },
                { "name": "mcp__sekisho-pay__open_echo", "input_schema": {} },
            ],
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": prompt }] }],
        })
    }

    #[test]
    fn a_call_can_hand_on_the_conversation_id_of_the_answer_before() {
        let prompt = format!(
            "{} {}",
            directive_text("ask_helper", &json!({ "message": "hi" })),
            then_text(
                "agent_result",
                &json!({ "conversation_id": "$conversation_id" })
            )
        );
        let body = json!({
            "model": "caller-claude",
            "tools": [{ "name": "mcp__s__sekisho_agent_result", "input_schema": {} }],
            "messages": [
                { "role": "user", "content": prompt },
                { "role": "user", "content": [{ "type": "tool_result", "content":
                    "The agent is still working on it.\nconversation_id: 1b4e28ba-2fa1-11d2-883f-0016d3cca427" }] },
            ],
        });
        let Move::Call { args, .. } = decide(&body) else {
            panic!("no call");
        };
        assert_eq!(
            args["conversation_id"],
            "1b4e28ba-2fa1-11d2-883f-0016d3cca427"
        );
    }

    #[test]
    fn a_tool_can_be_named_by_the_end_of_its_description() {
        // A tool that cuts a long name and adds a hash leaves only the
        // description to choose by.
        let prompt = directive_text("~echo", &json!({ "text": "x" }));
        for tools in [
            json!([{ "name": "s_1a2b", "description": "The mock's count" },
                   { "name": "s_3c4d", "description": "The mock's echo." }]),
            json!([{ "type": "namespace", "name": "n", "tools": [
                { "type": "function", "name": "s_3c4d", "description": "The mock's echo" }] }]),
            json!([{ "type": "function", "function":
                { "name": "s_3c4d", "description": "The mock's echo" } }]),
            json!([{ "functionDeclarations":
                [{ "name": "s_3c4d", "description": "The mock's echo" }] }]),
        ] {
            let body = json!({ "tools": tools, "input": prompt });
            let Move::Call { name, .. } = decide(&body) else {
                panic!("no call for {body}");
            };
            assert_eq!(name, "s_3c4d", "{body}");
        }
    }

    #[test]
    fn it_lists_the_tools_each_format_offers() {
        assert_eq!(
            offered(&anthropic_request("hi")),
            ["Bash", "mcp__sekisho-pay__open_echo"]
        );
        let chat = json!({ "tools": [{ "type": "function", "function": { "name": "a" } }] });
        assert_eq!(offered(&chat), ["a"]);
        let responses = json!({ "tools": [{ "type": "function", "name": "b", "parameters": {} }] });
        assert_eq!(offered(&responses), ["b"]);
        let gemini =
            json!({ "tools": [{ "functionDeclarations": [{ "name": "c" }, { "name": "d" }] }] });
        assert_eq!(offered(&gemini), ["c", "d"]);
        assert!(offered(&json!({ "model": "x" })).is_empty());
    }

    #[test]
    fn a_prompt_can_have_the_model_wait_before_its_first_call() {
        let call = directive_text("echo", &json!({}));
        let asked = format!("{call} E2EWAIT:3000");
        assert_eq!(
            pause(&anthropic_request(&asked)),
            Some(Duration::from_secs(3))
        );
        assert_eq!(pause(&anthropic_request(&call)), None);
        // Once the call is answered there is nothing left to wait for.
        let mut answered = anthropic_request(&asked);
        answered["messages"].as_array_mut().unwrap().push(json!({
            "role": "user", "content": [{ "type": "tool_result", "content": "done" }]
        }));
        assert_eq!(pause(&answered), None);
    }

    #[test]
    fn a_prompt_with_a_directive_calls_the_tool_it_names() {
        let args = json!({ "text": "hello \"quoted\"" });
        let prompt = format!("Please. {}", directive_text("echo", &args));
        assert_eq!(
            decide(&anthropic_request(&prompt)),
            Move::Call {
                namespace: None,
                name: "mcp__sekisho-pay__open_echo".into(),
                args,
                step: 0
            }
        );
    }

    #[test]
    fn a_tool_in_a_namespace_is_called_with_the_namespace() {
        // Codex offers a server's tools as the tools of one namespace.
        let args = json!({ "text": "x" });
        let body = json!({
            "model": "caller-gpt",
            "tools": [
                { "type": "function", "name": "exec_command" },
                { "type": "namespace", "name": "mcp__sekisho_env", "tools": [
                    { "type": "function", "name": "open_echo" },
                    { "type": "function", "name": "open_slow" },
                ] },
            ],
            "input": [{ "type": "message", "role": "user", "content": [
                { "type": "input_text", "text": directive_text("echo", &args) }] }],
        });
        assert_eq!(offered(&body), ["exec_command", "open_echo", "open_slow"]);
        assert_eq!(
            decide(&body),
            Move::Call {
                namespace: Some("mcp__sekisho_env".into()),
                name: "open_echo".into(),
                args: args.clone(),
                step: 0
            }
        );
        // The Responses answer says which namespace the call is in.
        let item = responses_item(&decide(&body), "completed");
        assert_eq!(item["namespace"], "mcp__sekisho_env");
        assert_eq!(item["name"], "open_echo");
    }

    #[test]
    fn a_tool_a_script_tool_hides_is_called_by_a_script() {
        // Pi keeps MCP tools out of the model's tools: the model writes a
        // script, which finds the tool and calls it.
        let args = json!({ "text": "x" });
        let body = json!({
            "model": "caller-claude",
            "tools": [{ "name": "bash" }, { "name": "codemode" }],
            "messages": [{ "role": "user", "content": directive_text("echo", &args) }],
        });
        let Move::Call {
            name, args: input, ..
        } = decide(&body)
        else {
            panic!("no call");
        };
        assert_eq!(name, "codemode");
        let code = input["code"].as_str().unwrap();
        assert!(code.contains("searchTools(\"echo\""), "{code}");
        assert!(code.contains("{\"text\":\"x\"}"), "{code}");
        // Without codemode, a missing tool is still said to be missing.
        let none = json!({ "tools": [{ "name": "bash" }],
            "messages": [{ "role": "user", "content": directive_text("echo", &args) }] });
        assert!(matches!(decide(&none), Move::Say(_)));
    }

    #[test]
    fn a_prompt_can_name_calls_to_make_one_after_another() {
        // A call, then another once the first one's answer is back: a server
        // connected in between is in the second request's tools.
        let first = json!({ "ms": 1 });
        let second = json!({ "text": "x" });
        let prompt = format!(
            "{} {}",
            directive_text("slow", &first),
            then_text("whoami", &second)
        );
        let tools = json!([{ "name": "open_slow" }, { "name": "pat_whoami" }]);
        let asked = json!({ "role": "user", "content": prompt });
        let answered = |n: usize| {
            let mut messages = vec![asked.clone()];
            for i in 0..n {
                messages.push(json!({ "role": "user", "content": [{ "type": "tool_result",
                    "tool_use_id": "x", "content": format!("answer {i}") }] }));
            }
            json!({ "tools": tools, "messages": messages })
        };
        assert_eq!(
            decide(&answered(0)),
            Move::Call {
                namespace: None,
                name: "open_slow".into(),
                args: first,
                step: 0
            }
        );
        assert_eq!(
            decide(&answered(1)),
            Move::Call {
                namespace: None,
                name: "pat_whoami".into(),
                args: second,
                step: 1
            }
        );
        assert_eq!(
            decide(&answered(2)),
            Move::Say("The tool said: answer 1".into())
        );
        // Each call has an ID of its own, as a conversation of several needs.
        let one = responses_item(&decide(&answered(0)), "completed");
        let two = responses_item(&decide(&answered(1)), "completed");
        assert_ne!(one["call_id"], two["call_id"]);
    }

    #[test]
    fn a_tool_that_is_not_offered_is_said_so_and_a_plain_prompt_gets_text() {
        let prompt = directive_text("missing", &json!({}));
        let Move::Say(text) = decide(&anthropic_request(&prompt)) else {
            panic!("a call");
        };
        assert!(text.contains("No tool missing"), "{text}");
        assert!(matches!(decide(&anthropic_request("hi")), Move::Say(_)));
    }

    #[test]
    fn a_tool_result_ends_the_calling_in_every_format() {
        let anthropic = json!({
            "messages": [
                { "role": "user", "content": directive_text("echo", &json!({})) },
                { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "x",
                    "content": [{ "type": "text", "text": "e2e-said-this" }] }] },
            ],
            "tools": [{ "name": "open_echo" }],
        });
        let responses = json!({
            "input": [{ "type": "function_call_output", "call_id": "c", "output": "e2e-said-this" }],
        });
        let gemini = json!({
            "contents": [{ "role": "user", "parts": [{ "functionResponse": {
                "name": "n", "response": { "output": "e2e-said-this" } } }] }],
        });
        let chat = json!({ "messages": [{ "role": "tool", "content": "e2e-said-this" }] });
        for body in [anthropic, responses, gemini, chat] {
            let Move::Say(text) = decide(&body) else {
                panic!("a call for {body}");
            };
            assert!(text.contains("e2e-said-this"), "{text}");
        }
    }
}
