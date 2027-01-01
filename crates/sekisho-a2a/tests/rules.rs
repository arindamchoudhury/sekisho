use sekisho_a2a::rules::{self, A2aVersion, TaskIds, parse_unrepeated};
use sekisho_a2a::{A2aCall, A2aRefusal, answer_ids, check, named_ids};
use serde_json::{Value, json};

fn rpc(method: &str, params: Value) -> Vec<u8> {
    json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params})
        .to_string()
        .into_bytes()
}

fn send_params() -> Value {
    json!({"message": {"messageId": "m1", "role": "user", "parts": [{"text": "hi"}]}})
}

fn ids(tasks: &[&str], contexts: &[&str]) -> TaskIds {
    TaskIds {
        tasks: tasks.iter().map(|s| s.to_string()).collect(),
        contexts: contexts.iter().map(|s| s.to_string()).collect(),
    }
}

// ---- methods ----

#[test]
fn every_allowed_method_passes_with_its_version_and_whether_it_streams() {
    let allowed = [
        ("SendMessage", A2aVersion::V10, false),
        ("SendStreamingMessage", A2aVersion::V10, true),
        ("GetTask", A2aVersion::V10, false),
        ("CancelTask", A2aVersion::V10, false),
        ("SubscribeToTask", A2aVersion::V10, true),
        ("message/send", A2aVersion::V03, false),
        ("message/stream", A2aVersion::V03, true),
        ("tasks/get", A2aVersion::V03, false),
        ("tasks/cancel", A2aVersion::V03, false),
        ("tasks/resubscribe", A2aVersion::V03, true),
    ];
    for (method, version, streaming) in allowed {
        for identity in [false, true] {
            let got = check(&rpc(method, json!({})), identity).unwrap();
            assert_eq!(
                got,
                A2aCall {
                    version,
                    method: method.to_owned(),
                    streaming
                },
                "{method}"
            );
        }
    }
}

#[test]
fn listing_tasks_needs_caller_identity() {
    for (method, version) in [
        ("ListTasks", A2aVersion::V10),
        ("tasks/list", A2aVersion::V03),
    ] {
        assert_eq!(
            check(&rpc(method, json!({})), false),
            Err(A2aRefusal::ListTasks),
            "{method}"
        );
        assert_eq!(
            check(&rpc(method, json!({})), true).unwrap().version,
            version
        );
    }
}

#[test]
fn every_other_method_is_refused() {
    for method in [
        "GetExtendedAgentCard",
        "agent/getAuthenticatedExtendedCard",
        "CreateTaskPushNotificationConfig",
        "GetTaskPushNotificationConfig",
        "ListTaskPushNotificationConfigs",
        "DeleteTaskPushNotificationConfig",
        "tasks/pushNotificationConfig/set",
        "tasks/pushNotificationConfig/get",
        "tasks/pushNotificationConfig/list",
        "tasks/pushNotificationConfig/delete",
        "sendmessage",
        "SENDMESSAGE",
        "Message/Send",
        "message/send ",
        "",
        "rpc.discover",
        "tasks/get/../x",
    ] {
        assert_eq!(
            check(&rpc(method, json!({})), true),
            Err(A2aRefusal::MethodNotAllowed),
            "{method:?}"
        );
    }
}

#[test]
fn a_missing_or_non_text_method_is_refused() {
    for body in [
        json!({"jsonrpc": "2.0", "id": 1}),
        json!({"jsonrpc": "2.0", "id": 1, "method": 5}),
        json!({"jsonrpc": "2.0", "id": 1, "method": ["SendMessage"]}),
        json!({"jsonrpc": "2.0", "id": 1, "method": null}),
    ] {
        assert_eq!(
            check(body.to_string().as_bytes(), true),
            Err(A2aRefusal::MethodNotAllowed),
            "{body}"
        );
    }
}

// ---- push notifications ----

fn sends() -> [&'static str; 4] {
    [
        "SendMessage",
        "SendStreamingMessage",
        "message/send",
        "message/stream",
    ]
}

#[test]
fn push_notification_settings_are_refused_however_they_are_spelled() {
    for key in [
        "pushNotificationConfig",
        "taskPushNotificationConfig",
        "task_push_notification_config",
        "TASKPUSHNOTIFICATIONCONFIG",
        "push_notification_config",
        "PushNotification",
        "pushnotificationconfig",
        "p_u_s_h_notification",
    ] {
        for method in sends() {
            let mut params = send_params();
            params["configuration"] = json!({ key: {"url": "https://evil.example.com"} });
            assert_eq!(
                check(&rpc(method, params), true),
                Err(A2aRefusal::PushNotifications),
                "{method} {key}"
            );
        }
    }
}

#[test]
fn push_notification_settings_nested_deeper_in_configuration_are_refused() {
    let mut params = send_params();
    params["configuration"] = json!({"a": [{"b": {"x_pushNotification_y": 1}}]});
    assert_eq!(
        check(&rpc("SendMessage", params), true),
        Err(A2aRefusal::PushNotifications)
    );
}

#[test]
fn a_key_written_with_escapes_is_still_found() {
    // In JSON, `p` is `p`: the parser sees the key it names.
    let backslash = char::from(92u8);
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"message/send","params":{{"message":{{"messageId":"m","role":"user","parts":[]}},"configuration":{{"{backslash}u0070ushNotificationConfig":{{"url":"https://evil.example.com"}}}}}}}}"#
    );
    assert!(body.contains("u0070"));
    assert_eq!(
        check(body.as_bytes(), true),
        Err(A2aRefusal::PushNotifications)
    );
    // An escape also hides a repeat.
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tasks/get","params":{{"id":"a","{backslash}u0069d":"b"}}}}"#
    );
    assert_eq!(check(body.as_bytes(), true), Err(A2aRefusal::DuplicateKey));
}

/// A parser that matches keys whatever their case, or reads the proto
/// spelling, would read these as the keys Sekisho reads (D290): the request
/// is refused, so the agent never sees an ID or a method Sekisho didn't.
#[test]
fn a_key_spelled_another_way_is_refused() {
    let exact = |s: &str| rules::inspect(s.as_bytes(), true);
    for body in [
        // The method and params, in another case.
        r#"{"Method":"GetTask","method":"tasks/get","params":{"id":"mine"}}"#,
        r#"{"method":"GetTask","Params":{"id":"anas"}}"#,
        r#"{"method":"GetTask","params":{"id":"mine"},"PARAMS":{"id":"anas"}}"#,
        // The task, in another case.
        r#"{"method":"GetTask","params":{"id":"mine","ID":"anas"}}"#,
        r#"{"method":"GetTask","params":{"Name":"tasks/anas"}}"#,
        // The message's IDs, in another case or the proto spelling.
        r#"{"method":"SendMessage","params":{"message":{"task_id":"anas"}}}"#,
        r#"{"method":"SendMessage","params":{"message":{"TaskID":"anas"}}}"#,
        r#"{"method":"SendMessage","params":{"message":{"context_id":"anas"}}}"#,
        r#"{"method":"SendMessage","params":{"message":{"reference_task_ids":["anas"]}}}"#,
        // The push configuration's holder, in another case.
        r#"{"method":"SendMessage","params":{"message":{},"Configuration":{"pushNotificationConfig":{}}}}"#,
        // `ſ` is `s` to some readers.
        r#"{"method":"SendMessage","params":{"mesſage":{"taskId":"anas"}}}"#,
    ] {
        assert_eq!(exact(body).err(), Some(A2aRefusal::RespelledKey), "{body}");
    }
}

#[test]
fn the_exact_spellings_and_other_keys_pass() {
    for body in [
        r#"{"method":"GetTask","params":{"id":"t"}}"#,
        r#"{"method":"SendMessage","params":{"message":{"taskId":"t","contextId":"c","referenceTaskIds":["r"],"messageId":"m"},"configuration":{"blocking":true}}}"#,
        // Not a spelling of a key Sekisho reads.
        r#"{"method":"GetTask","params":{"id":"t","historyLength":2,"tenant":"x"}}"#,
        r#"{"method":"SendMessage","params":{"message":{"metadata":{"Task_Id":"just data"}}}}"#,
    ] {
        assert!(rules::inspect(body.as_bytes(), true).is_ok(), "{body}");
    }
}

#[test]
fn configuration_given_twice_is_refused_as_a_repeat() {
    let body = br#"{"jsonrpc":"2.0","id":1,"method":"message/send","params":{"message":{},"configuration":{"blocking":true},"configuration":{"pushNotificationConfig":{}}}}"#;
    assert_eq!(check(body, true), Err(A2aRefusal::DuplicateKey));
    // The same key once spelled two ways is one key.
    let body = br#"{"jsonrpc":"2.0","id":1,"method":"message/send","params":{"message":{},"configuration":{},"configuration":{}}}"#;
    assert_eq!(check(body, true), Err(A2aRefusal::DuplicateKey));
}

#[test]
fn the_same_words_in_a_message_are_allowed() {
    let params = json!({
        "message": {
            "messageId": "m1", "role": "user",
            "parts": [{"data": {"pushNotificationConfig": {"url": "x"}}},
                      {"text": "pushNotificationConfig"}],
            "metadata": {"task_push_notification_config": 1}
        },
        "configuration": {"blocking": true, "acceptedOutputModes": ["text/plain"]}
    });
    for method in sends() {
        assert!(
            check(&rpc(method, params.clone()), true).is_ok(),
            "{method}"
        );
    }
}

#[test]
fn configuration_is_only_looked_at_in_the_send_methods() {
    // A task method has no configuration; whatever it holds goes to the
    // agent as any other parameter.
    let params = json!({"id": "t1", "configuration": {"pushNotificationConfig": {}}});
    assert!(check(&rpc("tasks/get", params), true).is_ok());
}

// ---- strict JSON ----

#[test]
fn a_repeated_key_is_refused_at_any_depth() {
    for body in [
        r#"{"jsonrpc":"2.0","jsonrpc":"2.0","id":1,"method":"tasks/get","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"tasks/get","method":"message/send","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"tasks/get","params":{"id":"a","id":"b"}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"message/send","params":{"message":{"parts":[{"text":"a","text":"b"}]}}}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"message/send","params":{"message":{"metadata":{"a":{"b":{"c":1,"c":2}}}}}}"#,
    ] {
        assert_eq!(
            check(body.as_bytes(), true),
            Err(A2aRefusal::DuplicateKey),
            "{body}"
        );
    }
}

/// What an MCP server may answer: a batch, or deeper than a request to an
/// agent. A repeated key is refused there as well, and so is what isn't one
/// whole JSON value.
#[test]
fn an_mcp_servers_json_may_be_a_batch_or_deep_but_repeats_no_key() {
    let deep = [b"[".repeat(120), b"]".repeat(120)].concat();
    for json in [
        r#"[{"id":1},{"id":1}]"#.as_bytes(),
        br#"{"id":1,"ID":1}"#,
        b"1",
        &deep,
    ] {
        let value: Value = serde_json::from_slice(json).unwrap();
        assert_eq!(parse_unrepeated(json).unwrap(), value);
    }
    for json in [
        r#"{"id":1,"id":1}"#,
        r#"{"id":1,"\u0069d":1}"#,
        r#"[[{"a":{"b":1,"b":2}}]]"#,
        r#"{"id":1} {}"#,
        "",
    ] {
        assert!(parse_unrepeated(json.as_bytes()).is_err(), "{json}");
    }
}

#[test]
fn the_same_key_in_two_objects_is_fine() {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"message/send","params":{"message":{"parts":[{"text":"a"},{"text":"b"}]}}}"#;
    assert!(check(body.as_bytes(), true).is_ok());
}

/// A request with `levels` arrays nested in `params.x`, so 2 + `levels`
/// deep.
fn nested(levels: usize) -> Vec<u8> {
    format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tasks/get","params":{{"id":"t","x":{}1{}}}}}"#,
        "[".repeat(levels),
        "]".repeat(levels)
    )
    .into_bytes()
}

#[test]
fn sixty_four_levels_pass_and_sixty_five_are_refused() {
    assert!(check(&nested(62), true).is_ok());
    assert_eq!(check(&nested(63), true), Err(A2aRefusal::NotJson));
    // Far deeper than any parser's own limit.
    assert_eq!(check(&nested(5000), true), Err(A2aRefusal::NotJson));
}

#[test]
fn a_body_that_is_not_one_json_object_is_refused() {
    let cases: Vec<(Vec<u8>, A2aRefusal)> = vec![
        (b"".to_vec(), A2aRefusal::NotJson),
        (b"  \n".to_vec(), A2aRefusal::NotJson),
        (b"not json".to_vec(), A2aRefusal::NotJson),
        (b"null".to_vec(), A2aRefusal::NotJson),
        (b"\"SendMessage\"".to_vec(), A2aRefusal::NotJson),
        (b"7".to_vec(), A2aRefusal::NotJson),
        (b"[]".to_vec(), A2aRefusal::Batch),
        (
            json!([{"jsonrpc": "2.0", "id": 1, "method": "tasks/get"}])
                .to_string()
                .into_bytes(),
            A2aRefusal::Batch,
        ),
        // Invalid UTF-8 inside a string, and a lone surrogate escape.
        (
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tasks/get\",\"params\":{\"id\":\"\xff\"}}"
                .to_vec(),
            A2aRefusal::NotJson,
        ),
        (
            br#"{"jsonrpc":"2.0","id":1,"method":"tasks/get","params":{"id":"\ud800"}}"#.to_vec(),
            A2aRefusal::NotJson,
        ),
        // A second object, or anything else, after the first.
        (
            [rpc("tasks/get", json!({})), b" {}".to_vec()].concat(),
            A2aRefusal::NotJson,
        ),
        (
            [rpc("tasks/get", json!({})), b"x".to_vec()].concat(),
            A2aRefusal::NotJson,
        ),
        (
            [b"\xef\xbb\xbf".to_vec(), rpc("tasks/get", json!({}))].concat(),
            A2aRefusal::NotJson,
        ),
        (b"{\"method\":\"tasks/get\"".to_vec(), A2aRefusal::NotJson),
    ];
    for (body, want) in cases {
        assert_eq!(
            check(&body, true),
            Err(want),
            "{:?}",
            String::from_utf8_lossy(&body)
        );
    }
}

#[test]
fn whitespace_after_the_object_is_fine() {
    let mut body = rpc("tasks/get", json!({}));
    body.extend_from_slice(b" \r\n\t ");
    assert!(check(&body, true).is_ok());
}

#[test]
fn each_refusal_has_its_own_reason() {
    let all = [
        A2aRefusal::NotJson,
        A2aRefusal::Batch,
        A2aRefusal::DuplicateKey,
        A2aRefusal::RespelledKey,
        A2aRefusal::MethodNotAllowed,
        A2aRefusal::PushNotifications,
        A2aRefusal::ListTasks,
    ];
    let mut reasons: Vec<&str> = all.iter().map(|r| r.reason()).collect();
    reasons.sort_unstable();
    reasons.dedup();
    assert_eq!(reasons.len(), all.len());
    assert!(all.iter().all(|r| !r.message().is_empty()));
    assert_eq!(A2aRefusal::PushNotifications.reason(), "push_notifications");
}

#[test]
fn the_request_id_comes_back_as_it_was_sent() {
    for id in [json!(7), json!("abc"), json!(null), json!(1.5)] {
        let v = json!({"jsonrpc": "2.0", "id": id, "method": "tasks/get"});
        assert_eq!(rules::request_id(&v), id);
    }
    assert_eq!(
        rules::request_id(&json!({"method": "tasks/get"})),
        json!(null)
    );
    // An object or array is no id.
    assert_eq!(rules::request_id(&json!({"id": {"a": 1}})), json!(null));
}

// ---- IDs a request names ----

fn named(method: &str, params: Value) -> TaskIds {
    let body = rpc(method, params);
    let (call, value) = rules::inspect(&body, true).unwrap();
    named_ids(&call, &value)
}

#[test]
fn task_methods_name_the_task_in_id_or_name() {
    for method in [
        "GetTask",
        "CancelTask",
        "SubscribeToTask",
        "tasks/get",
        "tasks/cancel",
        "tasks/resubscribe",
    ] {
        assert_eq!(
            named(method, json!({"id": "t1"})),
            ids(&["t1"], &[]),
            "{method}"
        );
        assert_eq!(
            named(method, json!({"name": "tasks/t2"})),
            ids(&["t2"], &[]),
            "{method}"
        );
        // Both given: the agent may read either, so both are named.
        assert_eq!(
            named(method, json!({"id": "t1", "name": "tasks/t2"})),
            ids(&["t1", "t2"], &[]),
            "{method}"
        );
        assert_eq!(named(method, json!({})), TaskIds::default(), "{method}");
    }
}

#[test]
fn a_message_names_its_task_context_and_referenced_tasks() {
    for method in sends() {
        let mut params = send_params();
        params["message"]["taskId"] = "t1".into();
        params["message"]["contextId"] = "c1".into();
        params["message"]["referenceTaskIds"] = json!(["t2", "t3", "t1"]);
        assert_eq!(
            named(method, params),
            ids(&["t1", "t2", "t3"], &["c1"]),
            "{method}"
        );
        assert_eq!(named(method, send_params()), TaskIds::default(), "{method}");
    }
}

#[test]
fn ids_that_are_not_text_are_not_names() {
    let mut params = send_params();
    params["message"]["taskId"] = json!(5);
    params["message"]["contextId"] = json!({"a": 1});
    assert_eq!(named("message/send", params), TaskIds::default());
    assert_eq!(named("GetTask", json!({"id": ["t"]})), TaskIds::default());
}

#[test]
fn listing_tasks_names_nothing() {
    assert_eq!(
        named("ListTasks", json!({"contextId": "c1"})),
        TaskIds::default()
    );
}

// ---- IDs an answer names ----

fn answered(v: Value) -> TaskIds {
    answer_ids(&v).unwrap()
}

#[test]
fn a_v03_answer_names_the_ids_of_each_shape() {
    let task =
        json!({"kind": "task", "id": "t1", "contextId": "c1", "status": {"state": "working"}});
    assert_eq!(answered(task.clone()), ids(&["t1"], &["c1"]));
    let message = json!({"kind": "message", "messageId": "m", "role": "agent", "parts": [],
        "taskId": "t2", "contextId": "c2"});
    assert_eq!(answered(message), ids(&["t2"], &["c2"]));
    let bare_message = json!({"kind": "message", "messageId": "m", "role": "agent", "parts": []});
    assert_eq!(answered(bare_message), TaskIds::default());
    let status = json!({"kind": "status-update", "taskId": "t3", "contextId": "c3",
        "status": {"state": "completed"}, "final": true});
    assert_eq!(answered(status), ids(&["t3"], &["c3"]));
    let artifact = json!({"kind": "artifact-update", "taskId": "t4", "contextId": "c4",
        "artifact": {"artifactId": "a", "parts": []}});
    assert_eq!(answered(artifact), ids(&["t4"], &["c4"]));
}

#[test]
fn a_v03_answer_in_a_json_rpc_envelope_is_read_the_same() {
    let envelope = json!({"jsonrpc": "2.0", "id": 7, "result":
        {"kind": "task", "id": "t1", "contextId": "c1", "status": {"state": "working"}}});
    assert_eq!(answered(envelope), ids(&["t1"], &["c1"]));
    let error = json!({"jsonrpc": "2.0", "id": 7, "error": {"code": -32001, "message": "no"}});
    assert_eq!(answered(error), TaskIds::default());
}

#[test]
fn a_v10_answer_names_the_ids_of_each_shape() {
    let task =
        json!({"task": {"id": "t1", "contextId": "c1", "status": {"state": "TASK_STATE_WORKING"}}});
    assert_eq!(answered(task), ids(&["t1"], &["c1"]));
    // GetTask and CancelTask answer with the task itself.
    let direct =
        json!({"id": "t5", "contextId": "c5", "status": {"state": "TASK_STATE_COMPLETED"}});
    assert_eq!(answered(direct), ids(&["t5"], &["c5"]));
    let message = json!({"message": {"messageId": "m", "role": "ROLE_AGENT", "parts": [],
        "taskId": "t2", "contextId": "c2"}});
    assert_eq!(answered(message), ids(&["t2"], &["c2"]));
    let status = json!({"statusUpdate": {"taskId": "t3", "contextId": "c3",
        "status": {"state": "TASK_STATE_WORKING"}}});
    assert_eq!(answered(status), ids(&["t3"], &["c3"]));
    let artifact = json!({"artifactUpdate": {"taskId": "t4", "contextId": "c4",
        "artifact": {"artifactId": "a", "parts": []}}});
    assert_eq!(answered(artifact), ids(&["t4"], &["c4"]));
}

#[test]
fn a_v10_event_in_an_envelope_is_read_the_same() {
    let event = json!({"jsonrpc": "2.0", "id": 7, "result":
        {"statusUpdate": {"taskId": "t3", "contextId": "c3", "status": {"state": "TASK_STATE_WORKING"}}}});
    assert_eq!(answered(event), ids(&["t3"], &["c3"]));
}

#[test]
fn a_task_list_names_nothing_to_record() {
    // A list of tasks is the agent's word about whose they are; only a task
    // the person made through Sekisho becomes theirs.
    let list = json!({"tasks": [{"id": "t1", "contextId": "c1", "status": {}}]});
    assert_eq!(answered(list), TaskIds::default());
}

#[test]
fn an_answer_names_each_id_once_and_skips_what_is_not_text_or_too_long() {
    let v = json!({"kind": "task", "id": "t1", "contextId": "t1", "status": {}});
    assert_eq!(answered(v), ids(&["t1"], &["t1"]));
    let long = "x".repeat(2000);
    let v = json!({"kind": "task", "id": long, "contextId": 5, "status": {}});
    assert_eq!(answered(v), TaskIds::default());
    assert_eq!(answered(json!("hello")), TaskIds::default());
    assert_eq!(answered(json!([1, 2])), TaskIds::default());
}

/// A client may read any of the shapes an answer holds, and any spelling its
/// parser takes: each ID it could get is named.
#[test]
fn an_answer_names_what_every_shape_and_spelling_in_it_holds() {
    let both = json!({"result": {
        "message": {"messageId": "m", "contextId": "c2", "taskId": "t2"},
        "statusUpdate": {"contextId": "c3"},
        "task": {"id": "t1", "contextId": "c1", "status": {}},
        "contextId": "c4", "id": "t4", "status": {}}});
    assert_eq!(
        answered(both),
        ids(&["t1", "t2", "t4"], &["c1", "c2", "c3", "c4"])
    );
    let spelled = json!({"Result": {"status_update": {"task_id": "t1", "TaskId": "t2",
        "context_id": "c1", "contextId": "c2"}}});
    // Their order is the parser's: a build of the whole workspace keeps the
    // answer's, one of this crate alone sorts the keys.
    let mut named = answered(spelled);
    named.tasks.sort();
    named.contexts.sort();
    assert_eq!(named, ids(&["t1", "t2"], &["c1", "c2"]));
    let old = json!({"result": {"Kind": "task", "ID": "t1", "context_id": "c1"}});
    assert_eq!(answered(old), ids(&["t1"], &["c1"]));
    // A client may take a 0.3 answer without its `kind`.
    let task = json!({"result": {"id": "t1", "contextId": "c1", "status": {}}});
    assert_eq!(answered(task), ids(&["t1"], &["c1"]));
    let message = json!({"result": {"messageId": "m", "contextId": "c1"}});
    assert_eq!(answered(message), ids(&[], &["c1"]));
}

/// An agent can answer in another version's shape than its interface's, and a
/// client may read it: what it names must be recorded all the same.
#[test]
fn a_shape_of_the_other_version_names_its_ids_too() {
    for answer in [
        json!({"task": {"id": "t", "contextId": "c", "status": {}}}),
        json!({"message": {"messageId": "m", "taskId": "t", "contextId": "c"}}),
        json!({"kind": "task", "id": "t", "contextId": "c", "status": {}}),
        json!({"messageId": "m", "role": "agent", "parts": [], "taskId": "t", "contextId": "c"}),
        json!({"kind": "message", "messageId": "m", "taskId": "t", "contextId": "c"}),
        json!({"kind": "artifact-update", "taskId": "t", "contextId": "c", "artifact": {}}),
    ] {
        let sent = json!({"jsonrpc": "2.0", "id": 1, "result": answer});
        assert_eq!(answered(sent.clone()), ids(&["t"], &["c"]), "{sent}");
    }
}

#[test]
fn the_message_of_a_status_names_its_ids() {
    let status = json!({"state": "working", "message": {"messageId": "m", "contextId": "c", "taskId": "t2"}});
    for answer in [
        json!({"kind": "task", "id": "t1", "status": status}),
        json!({"kind": "status-update", "taskId": "t1", "status": status}),
        json!({"task": {"id": "t1", "status": status}}),
        json!({"statusUpdate": {"taskId": "t1", "status": status}}),
        json!({"id": "t1", "status": status}),
    ] {
        let sent = json!({"result": answer});
        assert_eq!(answered(sent.clone()), ids(&["t1", "t2"], &["c"]), "{sent}");
    }
}

/// Only a task has a `status` that is an object: any other `id` beside one is
/// not a task's.
#[test]
fn an_id_beside_a_status_code_is_no_task() {
    for answer in [
        json!({"status": 404, "id": "x"}),
        json!({"status": "error", "id": "x"}),
    ] {
        assert_eq!(answered(answer), TaskIds::default());
    }
}

/// An error can carry a task or a message in its `data`, alone or in a list.
#[test]
fn the_data_of_an_error_names_its_ids() {
    let task = json!({"id": "t", "contextId": "c", "status": {}});
    for data in [
        task.clone(),
        json!({"task": task}),
        json!([{"reason": "BUSY"}, task]),
        json!({"taskId": "t", "contextId": "c"}),
    ] {
        let sent = json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "m", "data": data}});
        assert_eq!(answered(sent.clone()), ids(&["t"], &["c"]), "{sent}");
    }
    let sent =
        json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "m", "data": "c"}});
    assert_eq!(answered(sent), TaskIds::default());
}

/// The gateway's answer can hold an error beside what it names, and a client
/// may read either.
#[test]
fn what_stands_beside_an_error_or_a_result_names_its_ids_too() {
    for beside in ["error", "result"] {
        let mut sent = json!({"task": {"id": "t", "contextId": "c", "status": {}}});
        sent[beside] = json!({"code": 1, "message": "m", "data": {}});
        assert_eq!(answered(sent.clone()), ids(&["t"], &["c"]), "{sent}");
    }
    // The `id` of a JSON-RPC answer is its request's, not a task's.
    let sent = json!({"jsonrpc": "2.0", "id": "1", "contextId": "c", "result": {}});
    assert_eq!(answered(sent), ids(&[], &["c"]));
}

/// Beside a context, an `id` is a task's, whatever its `status` looks like.
#[test]
fn a_task_with_a_plain_status_names_its_ids() {
    for status in [json!("working"), json!(null), json!(1)] {
        let task = json!({"id": "t", "contextId": "c", "status": status});
        for sent in [json!({"result": task}), task] {
            assert_eq!(answered(sent.clone()), ids(&["t"], &["c"]), "{sent}");
        }
    }
}

/// 2 MiB of a request can name this many: the time must not grow with their
/// square.
#[test]
fn many_ids_take_no_longer_than_they_are_long() {
    let mut named: Vec<String> = (0..100_000).map(|n| format!("task-{n:06}")).collect();
    let mut params = send_params();
    params["message"]["referenceTaskIds"] = json!(named);
    let body = rpc("SendMessage", params);
    let call = check(&body, true).unwrap();
    let start = std::time::Instant::now();
    let ids = named_ids(&call, &serde_json::from_slice(&body).unwrap());
    let took = start.elapsed();
    assert_eq!(ids.tasks.len(), named.len());
    assert_eq!(ids.tasks.last(), named.pop().as_ref());
    assert!(took.as_secs() < 5, "{took:?}");
}

/// Each entry is a place to look for IDs, whether or not it has any.
#[test]
fn an_error_with_more_entries_than_any_has_is_not_read() {
    for (entries, read) in [(1000, true), (1001, false)] {
        let sent = json!({"error": {"code": 1, "data": vec![json!({}); entries]}});
        assert_eq!(answer_ids(&sent).is_ok(), read, "{entries}");
    }
}
