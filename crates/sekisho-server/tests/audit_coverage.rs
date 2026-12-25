//! Every change the API can make is recorded or says why it isn't, every
//! event has a writer, and no audit record is left as a log line (D345).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use sekisho_core::audit::EVENTS;
use sekisho_server::audited::{AUDITED, Audit, ELSEWHERE, Writer};

const ROUTER: &str = include_str!("../src/api/mod.rs");
const CHANGES: [&str; 4] = ["post", "put", "patch", "delete"];

/// The text from an opening parenthesis' inside to its closing one, with
/// parentheses in string literals skipped.
fn inside(text: &str) -> &str {
    let (mut depth, mut quoted, mut escaped) = (1, false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return &text[..at];
                }
            }
            _ => {}
        }
    }
    panic!("a route without an end: {}", &text[..80.min(text.len())]);
}

/// Every method and path that changes something, from the router's source.
fn changing_routes(source: &str) -> BTreeSet<(String, String)> {
    let mut routes = BTreeSet::new();
    for (at, call) in source.match_indices(".route(") {
        let route = inside(&source[at + call.len()..]);
        let path = route.split('"').nth(1).expect("a route has a path");
        let handlers = &route[route.find(path).unwrap() + path.len()..];
        // `post(…)` alone or `.post(…)` chained. `x::post(` and `my_post(`
        // could be either a route's method or something else, so they fail.
        for method in CHANGES {
            let call = format!("{method}(");
            for (at, _) in handlers.match_indices(&call) {
                let before = handlers[..at].chars().next_back();
                let part = before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':');
                assert!(!part, "{path}: write `{call}` by its own name");
                routes.insert((method.to_uppercase(), path.to_owned()));
            }
        }
        for other in ["any(", "on(", "MethodRouter", "method_routing"] {
            assert!(!handlers.contains(other), "{path}: unread method {other}");
        }
    }
    routes
}

#[test]
fn the_reader_finds_routes_over_many_lines() {
    let source = r#"
        .route("/one", get(a::list).post(a::create))
        .route(
            "/two/{id}",
            get(b::get)
                .put(b::put)
                .delete(b::delete),
        )
        .route("/three", get(c::post))
        .route_layer(middleware::from_fn(check))
    "#;
    let routes: Vec<String> = changing_routes(source)
        .into_iter()
        .map(|(method, path)| format!("{method} {path}"))
        .collect();
    assert_eq!(routes, ["DELETE /two/{id}", "POST /one", "PUT /two/{id}"]);
}

#[test]
#[should_panic(expected = "/one: write `post(` by its own name")]
fn the_reader_refuses_a_method_by_its_path() {
    changing_routes(r#".route("/one", axum::routing::post(a::create))"#);
}

#[test]
fn every_route_that_changes_something_says_what_it_records() {
    // The three other ways a route could be added go unseen: none is used.
    for unread in [".nest(", ".route_service(", ".fallback("] {
        assert!(!ROUTER.contains(unread), "api/mod.rs uses {unread}");
    }
    // The routers it merges are those it builds itself, read here too.
    let merged: Vec<&str> = ROUTER
        .match_indices(".merge(")
        .map(|(at, call)| inside(&ROUTER[at + call.len()..]))
        .collect();
    assert_eq!(merged, ["agents", "machines", "admin", "internal"]);
    for router in merged {
        assert!(
            ROUTER.contains(&format!("let {router} = Router::new()")),
            "{router} isn't built here"
        );
    }
    let routes = changing_routes(ROUTER);
    assert!(routes.len() > 60, "found only {} routes", routes.len());
    let mut listed = BTreeSet::new();
    for (method, path, audit) in AUDITED {
        let route = ((*method).to_owned(), (*path).to_owned());
        assert!(listed.insert(route), "{method} {path} is listed twice");
        match audit {
            Audit::Events(events) => assert!(!events.is_empty(), "{method} {path}: no event"),
            Audit::None(why) => assert!(!why.is_empty(), "{method} {path}: no reason"),
            Audit::Pending(task) => assert_eq!(*task, 10, "{method} {path}"),
        }
    }
    let missing: Vec<_> = routes.difference(&listed).collect();
    assert!(missing.is_empty(), "not in api/audited.rs: {missing:#?}");
    let gone: Vec<_> = listed.difference(&routes).collect();
    assert!(gone.is_empty(), "no such route: {gone:#?}");
}

#[test]
fn every_event_has_a_writer() {
    let mut writers: BTreeMap<&str, usize> = EVENTS.iter().map(|e| (*e, 0)).collect();
    for (method, path, audit) in AUDITED {
        if let Audit::Events(events) = audit {
            for event in *events {
                let count = writers.get_mut(event);
                *count.unwrap_or_else(|| panic!("{method} {path}: {event} is no event")) += 1;
            }
        }
    }
    let mut elsewhere = BTreeSet::new();
    for (event, writer) in ELSEWHERE {
        assert!(elsewhere.insert(*event), "{event} is listed twice");
        let count = writers.get_mut(event);
        let count = count.unwrap_or_else(|| panic!("{event} is no event"));
        if let Writer::Pending(task) = writer {
            assert!((10..=17).contains(task), "{event}: task {task}");
            assert_eq!(*count, 0, "{event} is pending, and a route writes it");
        }
        *count += 1;
    }
    let without: Vec<_> = writers.iter().filter(|(_, n)| **n == 0).collect();
    assert!(without.is_empty(), "nothing writes {without:?}");
}

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// Every source file of the workspace.
fn all_sources() -> (PathBuf, Vec<PathBuf>) {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            sources(&src, &mut files);
        }
    }
    assert!(files.len() > 100, "found only {} files", files.len());
    (crates.to_owned(), files)
}

/// The tables say what should be written; this, that some code outside them
/// and the list of events names each event that isn't still to come.
#[test]
fn every_event_is_named_by_some_code() {
    let pending = |event: &str| {
        let mut elsewhere = ELSEWHERE.iter();
        elsewhere.any(|(e, writer)| *e == event && matches!(writer, Writer::Pending(_)))
    };
    let (crates, files) = all_sources();
    let lists = [
        crates.join("sekisho-core").join("src").join("audit.rs"),
        crates.join("sekisho-server/src/api/audited.rs"),
    ];
    let mut code = String::new();
    let mut skipped = 0;
    for file in files {
        if lists.contains(&file) {
            skipped += 1;
            continue;
        }
        code += &std::fs::read_to_string(&file).unwrap();
    }
    assert_eq!(skipped, lists.len());
    let unwritten: Vec<_> = EVENTS
        .iter()
        .filter(|event| !pending(event) && !code.contains(&format!("\"{event}\"")))
        .collect();
    assert!(unwritten.is_empty(), "no code writes {unwritten:?}");
}

/// An audit record is a row. The log keeps three `debug` lines about a call's
/// credential, whose record is the call's, and the writer's own line for each
/// refusal it takes.
#[test]
fn no_change_is_only_a_log_line() {
    let (crates, files) = all_sources();
    let mut lines = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for (at, _) in text.match_indices("target: \"audit\"") {
            let macro_name = text[..at].rsplit("tracing::").next().unwrap();
            let macro_name = macro_name.split('!').next().unwrap();
            let action = text[at..].split("action = \"").nth(1);
            let action = action.and_then(|rest| rest.split('"').next());
            let file = file.strip_prefix(&crates).unwrap();
            let file = file.to_string_lossy().replace('\\', "/");
            lines.push((file, macro_name.to_owned(), action.unwrap_or("").to_owned()));
        }
    }
    lines.retain(|(file, ..)| file != "sekisho-store/src/audit/writer.rs");
    lines.sort();
    let debug = |file: &str, action: &str| (file.to_owned(), "debug".to_owned(), action.to_owned());
    assert_eq!(
        lines,
        [
            debug("sekisho-hooks/src/a2a.rs", "a2a.call"),
            debug("sekisho-hooks/src/authz.rs", "agent_key.used"),
            debug("sekisho-hooks/src/authz.rs", "delegated_token.used"),
        ]
    );
}
