//! The audit record's closed lists and the one place its field names live
//! (plan 6, Task 3; D357, D359).

use std::collections::HashSet;

use sekisho_core::audit::{
    Actor, ActorKind, AuditEvent, COLLAPSING, Credential, CredentialKind, EVENTS, Outcome, REASONS,
    listed, listed_within,
};
use sekisho_core::semconv::{SCHEMA_VERSION, SEMCONV, SEMCONV_GENAI, field_name};
use time::OffsetDateTime;

/// `a.b` or `a.b.c`: lowercase words of letters, digits and underscores,
/// joined by dots, each starting with a letter.
fn dotted_lowercase(name: &str) -> bool {
    let words: Vec<&str> = name.split('.').collect();
    words.len() >= 2
        && words.iter().all(|word| {
            word.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
}

fn snake_case(reason: &str) -> bool {
    reason
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase())
        && reason
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[test]
fn every_event_and_reason_is_listed_once() {
    let mut seen = HashSet::new();
    for name in EVENTS {
        assert!(seen.insert(*name), "event {name} is listed twice");
        assert!(
            dotted_lowercase(name),
            "event {name} is not dotted lowercase"
        );
        assert!(name.len() <= 64, "event {name} is longer than its column");
    }
    let mut seen = HashSet::new();
    for reason in REASONS {
        assert!(seen.insert(*reason), "reason {reason} is listed twice");
        assert!(
            snake_case(reason),
            "reason {reason} is not lowercase snake_case"
        );
        assert!(
            reason.len() <= 64,
            "reason {reason} is longer than its column"
        );
    }
    // What the collapsing rule names must be an event.
    for name in COLLAPSING {
        assert!(
            EVENTS.contains(name),
            "{name} collapses but is not an event"
        );
    }
    // The events later tasks of the plan write by name.
    for name in [
        "access.refused",
        "auth.refused",
        "audit.started",
        "audit.records_lost",
        "token.delegated_issued",
        "key.created",
    ] {
        assert!(EVENTS.contains(&name), "{name} is missing");
    }
    for reason in ["wrong_environment", "delegation_refused", "no_credential"] {
        assert!(REASONS.contains(&reason), "{reason} is missing");
    }
}

#[test]
fn an_event_is_built_from_a_listed_name_and_keeps_a_cut_user_agent() {
    let now = OffsetDateTime::now_utc();
    let event = AuditEvent::new("auth.refused", Outcome::Failure, Actor::anonymous(), now)
        .with_reason("no_credential")
        .with_credential(Credential {
            kind: CredentialKind::Key,
            id: "abc123".into(),
        })
        .with_user_agent(&"x".repeat(1000));
    assert_eq!(event.name, "auth.refused");
    assert_eq!(event.actor.kind, ActorKind::Anonymous);
    assert_eq!(event.reason, Some("no_credential"));
    assert_eq!(event.user_agent.as_deref().map(str::len), Some(256));
    assert_eq!(event.occurred_at, now);
    assert!(event.collapses(), "a refusal collapses");
    let success = AuditEvent::new("auth.succeeded", Outcome::Success, Actor::anonymous(), now);
    assert!(!success.collapses(), "a success never does");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "not a listed audit event")]
fn an_unlisted_event_name_is_refused_in_tests() {
    let _ = AuditEvent::new(
        "made.up",
        Outcome::Unknown,
        Actor::system(),
        OffsetDateTime::now_utc(),
    );
}

#[test]
fn field_names_are_otel_where_otel_has_one() {
    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(SEMCONV, "1.46.0");
    assert_eq!(SEMCONV_GENAI, "0.1.0");
    for (column, name) in [
        ("client_address", "client.address"),
        ("user_agent", "user_agent.original"),
        ("tool_name", "user_agent.name"),
        ("tool_version", "user_agent.version"),
        ("model", "gen_ai.request.model"),
        ("provider", "gen_ai.provider.name"),
        ("input_tokens", "gen_ai.usage.input_tokens"),
        ("output_tokens", "gen_ai.usage.output_tokens"),
        ("cache_read_tokens", "gen_ai.usage.cache_read.input_tokens"),
        (
            "cache_write_tokens",
            "gen_ai.usage.cache_write.input_tokens",
        ),
        ("mcp_method", "mcp.method.name"),
        ("mcp_tool", "gen_ai.tool.name"),
        ("agent_id", "gen_ai.agent.id"),
        ("error_type", "error.type"),
        ("tool_session", "gen_ai.conversation.id"),
        ("trace_id", "trace_id"),
        // Sekisho's own, under `sekisho.`.
        ("actor_id", "sekisho.actor_id"),
        ("request_id", "sekisho.request_id"),
        ("on_behalf_of_id", "sekisho.on_behalf_of_id"),
        // Costs: `cost_<part>` is `sekisho.cost.<part>_usd`.
        ("cost_input", "sekisho.cost.input_usd"),
        ("cost_cache_write", "sekisho.cost.cache_write_usd"),
        ("cost_total", "sekisho.cost.total_usd"),
    ] {
        assert_eq!(field_name(column), name, "column {column}");
    }
}

/// What a client writes is cut where the record takes it (fix round 1): a
/// header of any length can neither break the table's checks nor fill the
/// writer's memory.
#[test]
fn what_a_client_writes_is_cut_where_the_record_takes_it() {
    use sekisho_core::audit::{AuditContext, Target};
    let now = OffsetDateTime::now_utc();
    let long = "é".repeat(5000);
    let context = AuditContext {
        actor: Actor::anonymous(),
        credential: Some(Credential {
            kind: CredentialKind::Session,
            id: long.clone(),
        }),
        client_address: None,
        user_agent: Some(long.clone()),
        request_id: Some(long.clone()),
    };
    let event = context.event("auth.refused", Outcome::Failure, now);
    assert_eq!(
        event.user_agent.as_deref().map(|s| s.chars().count()),
        Some(256)
    );
    assert_eq!(
        event.request_id.as_deref().map(|s| s.chars().count()),
        Some(128)
    );
    assert_eq!(
        event.credential.as_ref().map(|c| c.id.chars().count()),
        Some(128)
    );

    let event = AuditEvent::new("auth.refused", Outcome::Failure, Actor::anonymous(), now)
        .with_credential(Credential {
            kind: CredentialKind::Key,
            id: long.clone(),
        })
        .with_request_id(long.clone())
        .with_trace_id(long.clone())
        .with_target(Target {
            kind: "key",
            id: Some(long.clone()),
            name: Some(long),
        });
    let chars = |s: Option<&str>| s.map(|s| s.chars().count());
    assert_eq!(
        chars(event.credential.as_ref().map(|c| c.id.as_str())),
        Some(128)
    );
    assert_eq!(chars(event.request_id.as_deref()), Some(128));
    assert_eq!(chars(event.trace_id.as_deref()), Some(128));
    let target = event.target.as_ref().unwrap();
    assert_eq!(chars(target.id.as_deref()), Some(256));
    assert_eq!(chars(target.name.as_deref()), Some(256));
    // A short value is kept whole.
    let short = AuditEvent::new("auth.refused", Outcome::Failure, Actor::anonymous(), now)
        .with_request_id("req-1");
    assert_eq!(short.request_id.as_deref(), Some("req-1"));
}

/// However many scopes a server grants, a record keeps the first of them and
/// says how many it left out, within what `details` may hold.
#[test]
fn a_long_list_is_cut_and_says_how_much_is_missing() {
    let short = ["read".to_owned(), "write".to_owned()];
    assert_eq!(listed(&short), serde_json::json!(["read", "write"]));
    let long: Vec<String> = (0..1000).map(|i| format!("scope-{i:04}")).collect();
    let cut = listed(&long);
    assert!(cut.to_string().len() < 2200, "{}", cut.to_string().len());
    let kept = cut.as_array().unwrap();
    let missing = long.len() - (kept.len() - 1);
    assert_eq!(kept[0], "scope-0000");
    assert_eq!(*kept.last().unwrap(), format!("… and {missing} more"));
}

/// `jsonb` refuses a NUL, so one in a scope would lose the whole record.
#[test]
fn a_list_keeps_no_control_characters() {
    let scopes = ["ad\0min".to_owned(), "\u{1b}[2Jwrite\u{7f}".to_owned()];
    assert_eq!(listed(&scopes), serde_json::json!(["admin", "[2Jwrite"]));
}

/// The size is that of the JSON, where a quote or a backslash takes two bytes.
#[test]
fn a_list_given_a_size_stays_within_it_escaped() {
    let groups: Vec<String> = (0..1000).map(|i| format!(r#""\"\{i:04}"#)).collect();
    for size in [100, 1_536, 14_000] {
        let cut = listed_within(&groups, size);
        let mut kept = cut.as_array().unwrap().clone();
        assert!(kept.pop().unwrap().as_str().unwrap().ends_with(" more"));
        let bytes = serde_json::Value::from(kept).to_string().len();
        assert!(bytes <= size + 1, "{bytes} for {size}");
        assert!(bytes > size - 20, "{bytes} for {size}: room left unused");
    }
}
