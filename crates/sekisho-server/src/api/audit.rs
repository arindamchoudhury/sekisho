//! Reading the audit records (D360, D361, D381): what may be asked for, who
//! gets what, and the pages. An answer in NDJSON or CSV is
//! [`audit_export`](super::audit_export)'s.
//!
//! Records have the field names of [`semconv`](sekisho_core::semconv), the
//! same here and in both exports: OpenTelemetry's where it has one, and not
//! the rest of the API's snake_case.
//!
//! **Two orders.** A browse goes back from now by when things happened. A pull
//! goes on from a time by when they were recorded, which is how to get each
//! record once. The cursor holds the window, so that a page asked for a minute
//! later is of the same one. It isn't signed: who may read what is worked out
//! again for each request, whatever the cursor or the filter says.
//!
//! **Each read of everyone's records leaves `audit.viewed`**: an admin's, an
//! auditor's and an audit key's, but not one of an admin's or an auditor's own
//! records.

use std::collections::BTreeMap;

use axum::extract::{Path, RawQuery, State};
use axum::http::header::ACCEPT;
use axum::http::{HeaderMap, Version};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sekisho_core::audit::{AuditContext, EVENTS, Outcome, REASONS};
use sekisho_core::coding_tool::ToolName;
use sekisho_core::money::MicroUsd;
use sekisho_core::semconv::{SCHEMA_VERSION, field_name};
use sekisho_store::audit::query::{
    AuditFilter, AuditPosition, AuditQuery, AuditReader, AuditRecord, AuditSource, Cell,
    EnvironmentFilter, EventFilter, RecordKind,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime, UtcOffset};
use uuid::Uuid;

use super::audit_export::{Export, Format};
use super::{ApiError, Fields};
use crate::app::AppState;
use crate::auth::AuditCaller;

/// The most of a parameter's value.
const VALUE_MAX: usize = 256;
/// The most of a cursor, which is far shorter.
const CURSOR_MAX: usize = 1024;
/// The most records of a page, and how many without a `limit`.
const LIMIT_MAX: usize = 1000;
const LIMIT_DEFAULT: usize = 100;
/// What a browse covers when it doesn't say.
const BROWSED: Duration = Duration::DAY;
/// The most an export covers.
const EXPORTED_MAX: Duration = Duration::days(31);

/// The filters, and which records have what each is about: events, and calls
/// of MCP servers, of agents and of models.
const FILTERS: [(&str, [bool; 4]); 14] = [
    ("actor", [true; 4]),
    ("on_behalf_of", [true; 4]),
    ("environment", [true; 4]),
    ("credential", [true; 4]),
    ("request_id", [true; 4]),
    ("coding_tool", [true; 4]),
    ("event", [true, false, false, false]),
    ("reason", [true, false, false, false]),
    ("key", [true, false, false, false]),
    ("outcome", [true, true, true, false]),
    ("target", [true, true, true, false]),
    ("tool", [false, true, false, false]),
    ("model", [false, false, false, true]),
    ("kind", [false, true, true, true]),
];

/// The parameters that aren't filters.
const OTHERS: [&str; 6] = ["order", "from", "to", "limit", "cursor", "format"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Events,
    Calls,
}

impl Route {
    fn as_str(self) -> &'static str {
        match self {
            Self::Events => "events",
            Self::Calls => "calls",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Events => "/api/v1/audit/events",
            Self::Calls => "/api/v1/audit/calls",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    /// By when it happened, newest first: a browse.
    Occurred,
    /// By when it was recorded, oldest first: a pull.
    Recorded,
}

impl Order {
    fn parse(name: &str) -> Option<Self> {
        [Self::Occurred, Self::Recorded]
            .into_iter()
            .find(|order| order.as_str() == name)
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Occurred => "occurred",
            Self::Recorded => "recorded",
        }
    }
}

/// `GET /api/v1/audit/events`.
pub(super) async fn events(
    State(state): State<AppState>,
    Extension(caller): Extension<AuditCaller>,
    ctx: AuditContext,
    version: Version,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let asked = Asked::parse(Route::Events, query.as_deref(), &headers)?;
    read(state, caller, ctx, Route::Events, asked, version).await
}

/// `GET /api/v1/audit/calls`.
pub(super) async fn calls(
    State(state): State<AppState>,
    Extension(caller): Extension<AuditCaller>,
    ctx: AuditContext,
    version: Version,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let asked = Asked::parse(Route::Calls, query.as_deref(), &headers)?;
    read(state, caller, ctx, Route::Calls, asked, version).await
}

/// `GET /api/v1/audit/calls/{request_id}`: what one request left.
pub(super) async fn request(
    State(state): State<AppState>,
    Extension(caller): Extension<AuditCaller>,
    ctx: AuditContext,
    Path(request_id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Json<Value>, ApiError> {
    if let Some((name, _)) = pairs(query.as_deref()).next() {
        return Err(unknown(&name));
    }
    value_allowed("request_id", &request_id)?;
    let found = state
        .store()
        .audit_of_request(&request_id, reader(&caller))
        .await?;
    if found.calls.is_empty() && found.events.is_empty() {
        return Err(ApiError::NotFound);
    }
    if caller.reads_everything() {
        let route = format!("{}/{{request_id}}", Route::Calls.path());
        viewed(
            &state,
            &ctx,
            json!({ "route": route, "request_id": request_id }),
        );
    }
    let calls = objects(AuditSource::Calls(None), &found.calls);
    let events = objects(AuditSource::Events, &found.events);
    Ok(Json(json!({ "calls": calls, "events": events })))
}

async fn read(
    state: AppState,
    caller: AuditCaller,
    ctx: AuditContext,
    route: Route,
    asked: Asked,
    version: Version,
) -> Result<Response, ApiError> {
    let me = caller.id();
    let everything = caller.reads_everything();
    if !everything && me.is_none_or(|me| asked.names_other_than(me)) {
        // One answer for a person, an agent and nobody.
        return Err(ApiError::Denied(
            "only admins and auditors read other people's records: actor, \
             on_behalf_of and target=person: take your own ID"
                .to_owned(),
        ));
    }
    let query = AuditQuery {
        source: asked.source,
        filter: asked.filter.clone(),
        reader: reader(&caller),
    };
    let details = asked.details(route);
    let window = match asked.page {
        Page::Export { format, from, to } => {
            // Over HTTP/1.0 an answer ends with the connection, so a cut one
            // would look whole.
            if version < Version::HTTP_11 {
                return Err(bad(
                    "an export needs HTTP/1.1 or later: over HTTP/1.0 a cut one would \
                     look whole (in nginx, `proxy_http_version 1.1`)"
                        .to_owned(),
                ));
            }
            let mark = state.store().audit_watermark().await?;
            if to > mark.settled {
                return Err(invalid("to", "must be 5 seconds past, or more"));
            }
            if mark.served.is_none_or(|served| served < to) {
                return Err(ApiError::Unavailable(
                    "records from before `to` are still being written; try again".to_owned(),
                ));
            }
            let export = Export {
                state,
                caller,
                ctx,
                query,
                format,
                from,
                to,
                name: route.as_str(),
                details,
            };
            return Ok(export.answer());
        }
        Page::Browse(window) | Page::Pull(window) => window,
    };
    let (mut records, next) = match asked.page {
        Page::Pull(_) => {
            // One at the start has the ID before every other.
            let after = window.after.unwrap_or(AuditPosition {
                at: window.from,
                id: Uuid::nil(),
            });
            let records = state.store().pull_audit(&query, after, asked.limit).await?;
            let last = records.last().map(|r| AuditPosition {
                at: r.recorded_at,
                id: r.id,
            });
            (records, Some(last.unwrap_or(after)))
        }
        _ => {
            // One more than the page says whether there is another.
            let to = window.to.unwrap_or(window.from);
            let records = state
                .store()
                .browse_audit(&query, window.from, to, window.after, asked.limit + 1)
                .await?;
            let more = records.len() > asked.limit;
            let last = records.get(asked.limit - 1).filter(|_| more);
            let next = last.map(|r| AuditPosition {
                at: r.occurred_at,
                id: r.id,
            });
            (records, next)
        }
    };
    records.truncate(asked.limit);
    if everything && !me.is_some_and(|me| asked.is_about(me)) {
        viewed(&state, &ctx, details);
    }
    let next = next.map(|position| {
        Cursor {
            v: Cursor::VERSION,
            route: route.as_str().to_owned(),
            order: asked.order.as_str().to_owned(),
            at: micros(position.at),
            id: position.id,
            from: micros(window.from),
            to: window.to.map(micros),
            filter: digest(&asked.given),
        }
        .to_text()
    });
    let records = objects(asked.source, &records);
    Ok(Json(json!({ "records": records, "next_cursor": next })).into_response())
}

fn reader(caller: &AuditCaller) -> AuditReader {
    match caller {
        AuditCaller::Person(person) if !person.reads_everything() => {
            AuditReader::Person(person.user.id)
        }
        _ => AuditReader::Everything,
    }
}

/// A read of everyone's records on the record. The people it is about aren't
/// told, so it has no target (D381).
fn viewed(state: &AppState, ctx: &AuditContext, details: Value) {
    let now = OffsetDateTime::now_utc();
    let event = ctx.event("audit.viewed", Outcome::Success, now);
    state.audit().submit(event.with_details(details));
}

/// The part of the records that one page starts in.
#[derive(Clone, Copy, Debug)]
struct Window {
    from: OffsetDateTime,
    /// None in a pull, which has no end.
    to: Option<OffsetDateTime>,
    after: Option<AuditPosition>,
}

#[derive(Clone, Copy, Debug)]
enum Page {
    Browse(Window),
    Pull(Window),
    Export {
        format: Format,
        from: OffsetDateTime,
        to: OffsetDateTime,
    },
}

/// What a request asks for, once every parameter of it is one.
struct Asked {
    source: AuditSource,
    filter: AuditFilter,
    order: Order,
    limit: usize,
    page: Page,
    /// The filters, as given.
    given: BTreeMap<&'static str, String>,
    /// `from` and `to`, as given; a cursor's, where the request has none.
    times: BTreeMap<&'static str, String>,
}

impl Asked {
    fn parse(route: Route, query: Option<&str>, headers: &HeaderMap) -> Result<Self, ApiError> {
        let mut given = parameters(route, query)?;
        let mut others = BTreeMap::new();
        for name in OTHERS {
            if let Some(value) = given.remove(name) {
                others.insert(name, value);
            }
        }
        let mut fields = Fields::default();
        let source = source(route, &given)?;
        let filter = filter(source, &given, &mut fields)?;
        let order = others.get("order").and_then(|name| {
            Order::parse(name).or_else(|| {
                fields.push("order", "must be occurred or recorded");
                None
            })
        });
        let format = match others.get("format") {
            Some(name) => Format::parse(name).or_else(|| {
                fields.push("format", "must be ndjson or csv");
                None
            }),
            None => accepted(headers),
        };
        let limit = match others.get("limit") {
            Some(text) => limit(text, &mut fields)?,
            None => LIMIT_DEFAULT,
        };
        let from = others.get("from").map(|t| moment("from", t)).transpose()?;
        let to = others.get("to").map(|t| moment("to", t)).transpose()?;
        fields.finish()?;
        let mut paged = Order::Occurred;
        let page = if let Some(format) = format {
            for name in ["order", "cursor", "limit"] {
                if others.contains_key(name) {
                    return Err(bad(format!("`{name}` doesn't go with an export")));
                }
            }
            let (Some(from), Some(to)) = (from, to) else {
                let missing = if from.is_none() { "from" } else { "to" };
                return Err(bad(format!("an export needs `{missing}`")));
            };
            check_window(from, to, "to")?;
            if to - from > EXPORTED_MAX {
                return Err(invalid("to", "must be at most 31 days after from"));
            }
            Page::Export { format, from, to }
        } else {
            let cursor = match others.get("cursor") {
                Some(text) => Some(Cursor::read(text, route, order, &given, from, to)?),
                None => None,
            };
            // A cursor brings its order.
            let (order, window) = match cursor {
                Some((order, window)) => (order, Some(window)),
                None => (order.unwrap_or(Order::Occurred), None),
            };
            paged = order;
            // And its times, which the record of the read would lack.
            if let Some(window) = window
                && from.is_none()
            {
                others.insert("from", stamp(window.from));
                if let Some(end) = window.to {
                    others.entry("to").or_insert_with(|| stamp(end));
                }
            }
            match (order, window) {
                (Order::Recorded, _) if to.is_some() => {
                    return Err(bad("`to` doesn't go with order=recorded".to_owned()));
                }
                (Order::Recorded, Some(window)) => Page::Pull(window),
                (Order::Recorded, None) => Page::Pull(Window {
                    from: from.ok_or_else(|| {
                        bad("order=recorded needs `from` or a `cursor`".to_owned())
                    })?,
                    to: None,
                    after: None,
                }),
                (Order::Occurred, Some(window)) => Page::Browse(window),
                (Order::Occurred, None) => Page::Browse(browsed(from, to)?),
            }
        };
        others.retain(|name, _| matches!(*name, "from" | "to"));
        Ok(Self {
            source,
            filter,
            order: paged,
            limit,
            page,
            given,
            times: others,
        })
    }

    /// Whether a filter names a person, an agent or nobody but `me`.
    fn names_other_than(&self, me: Uuid) -> bool {
        self.people().any(|id| id != me)
    }

    /// Whether a filter leaves only records of `me`.
    fn is_about(&self, me: Uuid) -> bool {
        self.people().any(|id| id == me)
    }

    fn people(&self) -> impl Iterator<Item = Uuid> {
        let target = self.filter.target.as_ref();
        let target = target
            .filter(|(kind, _)| kind == "person")
            .and_then(|(_, id)| id.parse().ok());
        [self.filter.actor, self.filter.on_behalf_of, target]
            .into_iter()
            .flatten()
    }

    /// What is recorded of the read. An export's order is the pull's, always.
    fn details(&self, route: Route) -> Value {
        let filter: BTreeMap<_, _> = self.given.iter().chain(&self.times).collect();
        let mut details = json!({ "route": route.path(), "filter": filter });
        if let Some(kind) = self.given.get("kind") {
            details["kind"] = json!(kind);
        }
        if !matches!(self.page, Page::Export { .. }) {
            details["order"] = json!(self.order.as_str());
        }
        details
    }
}

fn bad(message: String) -> ApiError {
    ApiError::BadRequest(message)
}

fn invalid(field: &str, message: &str) -> ApiError {
    let mut fields = Fields::default();
    fields.push(field, message);
    fields.fail()
}

fn unknown(name: &str) -> ApiError {
    let short: String = name.chars().take(64).collect();
    bad(format!("unknown parameter `{}`", short.escape_debug()))
}

fn pairs(query: Option<&str>) -> impl Iterator<Item = (String, String)> {
    url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()).into_owned()
}

/// The parameters given, each known, once, and with a value that can be one.
fn parameters(
    route: Route,
    query: Option<&str>,
) -> Result<BTreeMap<&'static str, String>, ApiError> {
    let mut given = BTreeMap::new();
    for (name, value) in pairs(query) {
        let filter = FILTERS.iter().find(|(known, _)| *known == name);
        let known = match filter {
            Some((known, [true, ..])) if route == Route::Events => *known,
            Some((known, [_, calls @ ..])) if route == Route::Calls && calls.contains(&true) => {
                *known
            }
            Some((known, _)) => {
                return Err(bad(format!(
                    "`{known}` isn't recorded for {}",
                    route.as_str()
                )));
            }
            None => OTHERS
                .into_iter()
                .find(|known| *known == name)
                .ok_or_else(|| unknown(&name))?,
        };
        if known == "cursor" && !value.is_empty() {
            if value.len() > CURSOR_MAX {
                return Err(ApiError::InvalidCursor);
            }
        } else {
            value_allowed(known, &value)?;
        }
        if given.insert(known, value).is_some() {
            return Err(bad(format!("`{known}` is given twice")));
        }
    }
    Ok(given)
}

fn value_allowed(name: &str, value: &str) -> Result<(), ApiError> {
    if value.is_empty() {
        return Err(bad(format!("`{name}` is empty")));
    }
    if value.len() > VALUE_MAX {
        return Err(bad(format!("`{name}` is over {VALUE_MAX} bytes")));
    }
    if value.chars().any(char::is_control) {
        return Err(bad(format!("`{name}` has a control character")));
    }
    Ok(())
}

/// Which records are read, once every filter is one they have.
fn source(route: Route, given: &BTreeMap<&str, String>) -> Result<AuditSource, ApiError> {
    if route == Route::Events {
        return Ok(AuditSource::Events);
    }
    let kind = match given.get("kind") {
        Some(name) => Some(
            RecordKind::parse(name)
                .ok_or_else(|| invalid("kind", "must be model, mcp or agent"))?,
        ),
        None => None,
    };
    for (name, [_, mcp, agent, model]) in FILTERS {
        let Some(value) = given.get(name) else {
            continue;
        };
        // A model call records a key's ID, and never a session's or a
        // token's.
        let model = model && !(name == "credential" && uuid(value).is_some());
        let has = match kind {
            None => mcp && agent && model,
            Some(RecordKind::Mcp) => mcp,
            Some(RecordKind::Agent) => agent,
            Some(RecordKind::Model) => model,
        };
        if has {
            continue;
        }
        if let Some(kind) = kind {
            let kind = kind.as_str();
            let what = if name == "credential" {
                "`credential` takes a key's ID"
            } else {
                &format!("`{name}` isn't recorded")
            };
            return Err(bad(format!("{what} with kind={kind}")));
        }
        let add: Vec<&str> = [
            (mcp, "kind=mcp"),
            (agent, "kind=agent"),
            (model, "kind=model"),
        ]
        .into_iter()
        .filter_map(|(has, kind)| has.then_some(kind))
        .collect();
        return Err(bad(format!(
            "`{name}` isn't recorded for every call: add {}",
            add.join(" or ")
        )));
    }
    Ok(AuditSource::Calls(kind))
}

/// An ID as Sekisho writes one, in either case.
fn uuid(text: &str) -> Option<Uuid> {
    (text.len() == 36).then(|| text.parse().ok()).flatten()
}

fn person(name: &str, text: &str) -> Result<Uuid, ApiError> {
    uuid(text).ok_or_else(|| bad(format!("`{name}` must be a UUID")))
}

fn filter(
    source: AuditSource,
    given: &BTreeMap<&'static str, String>,
    fields: &mut Fields,
) -> Result<AuditFilter, ApiError> {
    let mut filter = AuditFilter::default();
    for (name, value) in given {
        let text = value.clone();
        match *name {
            "actor" => filter.actor = Some(person(name, value)?),
            "on_behalf_of" => filter.on_behalf_of = Some(person(name, value)?),
            "environment" => {
                filter.environment = Some(match uuid(value) {
                    Some(id) => EnvironmentFilter::Id(id),
                    None => EnvironmentFilter::Name(text),
                });
            }
            "credential" => filter.credential = Some(text),
            "request_id" => filter.request_id = Some(text),
            "coding_tool" => {
                filter.coding_tool = ToolName::parse(value);
                if filter.coding_tool.is_none() {
                    fields.push(*name, "isn't a coding tool's name, such as claude-code");
                }
            }
            "event" => {
                let known = if value.ends_with('.') {
                    filter.event = Some(EventFilter::Prefix(text));
                    EVENTS.iter().any(|event| event.starts_with(value.as_str()))
                } else {
                    filter.event = Some(EventFilter::Name(text));
                    EVENTS.contains(&value.as_str())
                };
                if !known {
                    fields.push(*name, "isn't an event, or the start of one up to a dot");
                }
            }
            "reason" => {
                if !REASONS.contains(&value.as_str()) {
                    fields.push(*name, "isn't a reason");
                }
                filter.reason = Some(text);
            }
            "key" => filter.key = Some(text),
            "outcome" => {
                let all = [Outcome::Success, Outcome::Failure, Outcome::Unknown];
                filter.outcome = all.into_iter().find(|o| o.as_str() == value);
                if filter.outcome.is_none() {
                    fields.push(*name, "must be success, failure or unknown");
                }
            }
            "target" => {
                let parts = value.split_once(':');
                let Some((kind, id)) =
                    parts.filter(|(kind, id)| !kind.is_empty() && !id.is_empty())
                else {
                    return Err(bad("`target` must be <kind>:<id>".to_owned()));
                };
                let id = if kind == "person" {
                    let id = uuid(id)
                        .ok_or_else(|| bad("`target=person:` must have a UUID".to_owned()))?;
                    id.to_string()
                } else {
                    id.to_owned()
                };
                filter.target = Some((kind.to_owned(), id));
            }
            "tool" => filter.tool = Some(text),
            "model" => filter.model = Some(text),
            // In `source`.
            "kind" => debug_assert!(matches!(source, AuditSource::Calls(Some(_)))),
            other => unreachable!("no filter {other}"),
        }
    }
    Ok(filter)
}

fn limit(text: &str, fields: &mut Fields) -> Result<usize, ApiError> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad("`limit` must be a whole number".to_owned()));
    }
    let limit = text.parse().unwrap_or(usize::MAX);
    if !(1..=LIMIT_MAX).contains(&limit) {
        fields.push("limit", "must be from 1 to 1000");
    }
    Ok(limit)
}

/// The first type the request accepts, when an export has it.
fn accepted(headers: &HeaderMap) -> Option<Format> {
    let first = headers.get(ACCEPT)?.to_str().ok()?.split(',').next()?;
    let media = first.split(';').next()?.trim();
    [Format::Ndjson, Format::Csv]
        .into_iter()
        .find(|format| media.eq_ignore_ascii_case(format.media_type()))
}

/// A time as given, in the microseconds the records have.
fn moment(name: &str, text: &str) -> Result<OffsetDateTime, ApiError> {
    OffsetDateTime::parse(text, &Rfc3339)
        .ok()
        .and_then(|at| from_micros(micros(at)))
        .ok_or_else(|| {
            bad(format!(
                "`{name}` must be an RFC 3339 time with an offset, such as \
                 2026-01-31T09:00:00Z (write a `+` as %2B)"
            ))
        })
}

fn micros(at: OffsetDateTime) -> i64 {
    // Years 0 to 9999 fit many times over.
    i64::try_from(at.unix_timestamp_nanos().div_euclid(1000)).unwrap_or(i64::MAX)
}

/// The time of `micros`, if it is in the years RFC 3339 can write.
fn from_micros(micros: i64) -> Option<OffsetDateTime> {
    let at = OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros) * 1000).ok()?;
    (0..=9999).contains(&at.year()).then_some(at)
}

fn check_window(from: OffsetDateTime, to: OffsetDateTime, field: &str) -> Result<(), ApiError> {
    if from < to {
        return Ok(());
    }
    Err(match field {
        "to" => invalid("to", "must be after from"),
        _ => invalid("from", "must be in the past"),
    })
}

/// What a browse covers: a day, unless both its ends are given.
fn browsed(from: Option<OffsetDateTime>, to: Option<OffsetDateTime>) -> Result<Window, ApiError> {
    let blamed = if to.is_some() { "to" } else { "from" };
    let now = OffsetDateTime::now_utc();
    let to = to.unwrap_or_else(|| from_micros(micros(now)).unwrap_or(now));
    let from = match from {
        Some(from) => from,
        None => to
            .checked_sub(BROWSED)
            .filter(|from| from.year() >= 0)
            .ok_or_else(|| invalid("to", "is too long ago"))?,
    };
    check_window(from, to, blamed)?;
    Ok(Window {
        from,
        to: Some(to),
        after: None,
    })
}

/// Where the next page goes on, and of which query.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    v: u8,
    route: String,
    order: String,
    /// The last record's time by the order, in microseconds since 1970, as
    /// the window's.
    at: i64,
    id: Uuid,
    from: i64,
    to: Option<i64>,
    /// [`digest`] of the filters.
    filter: String,
}

impl Cursor {
    const VERSION: u8 = 1;

    fn to_text(&self) -> String {
        let json = serde_json::to_vec(self).expect("a cursor serializes");
        URL_SAFE_NO_PAD.encode(json)
    }

    /// The order, window and place a cursor holds, if it is of this very
    /// query; `order`, `from` and `to` are what the request says of them.
    fn read(
        text: &str,
        route: Route,
        order: Option<Order>,
        given: &BTreeMap<&'static str, String>,
        from: Option<OffsetDateTime>,
        to: Option<OffsetDateTime>,
    ) -> Result<(Order, Window), ApiError> {
        let read = || {
            let json = URL_SAFE_NO_PAD.decode(text).ok()?;
            let cursor: Self = serde_json::from_slice(&json).ok()?;
            let its = Order::parse(&cursor.order)?;
            let own = cursor.v == Self::VERSION
                && cursor.route == route.as_str()
                && order.is_none_or(|order| order == its)
                && cursor.filter == digest(given)
                && cursor.to.is_some() == (its == Order::Occurred)
                && from.is_none_or(|from| micros(from) == cursor.from)
                // A pull has no `to`, which is said by the caller.
                && (to.is_none() || cursor.to.is_none() || to.map(micros) == cursor.to);
            if !own {
                return None;
            }
            let window = Window {
                from: from_micros(cursor.from)?,
                to: match cursor.to {
                    Some(to) => Some(from_micros(to)?),
                    None => None,
                },
                after: Some(AuditPosition {
                    at: from_micros(cursor.at)?,
                    id: cursor.id,
                }),
            };
            Some((its, window))
        };
        read().ok_or(ApiError::InvalidCursor)
    }
}

/// The SHA-256, in hex, of the filters as given: by name, a line each.
fn digest(given: &BTreeMap<&'static str, String>) -> String {
    let mut hash = Sha256::new();
    for (name, value) in given {
        hash.update(format!("{name}={value}\n"));
    }
    hex(&hash.finalize())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The columns of a source's records and the field names they are answered
/// under, in the CSV's order.
pub(super) fn fields_of(source: AuditSource) -> Vec<(&'static str, &'static str)> {
    source
        .columns()
        .into_iter()
        .chain(["schema_version"])
        .map(|column| (column, field_name(column)))
        .collect()
}

fn objects(source: AuditSource, records: &[AuditRecord]) -> Vec<Value> {
    let fields = fields_of(source);
    records
        .iter()
        .map(|record| Value::Object(object(&fields, record)))
        .collect()
}

/// A record in JSON, without what it doesn't have.
pub(super) fn object(
    fields: &[(&'static str, &'static str)],
    record: &AuditRecord,
) -> Map<String, Value> {
    fields
        .iter()
        .map(|(column, field)| (*field, value(record, column)))
        .filter(|(_, value)| !value.is_null())
        .map(|(field, value)| (field.to_owned(), value))
        .collect()
}

/// A column's value as it is answered; null when the record hasn't got it.
pub(super) fn value(record: &AuditRecord, column: &str) -> Value {
    let cell = record.cell(column);
    match (column, cell) {
        // The names are made now, by the mapping of this version.
        ("schema_version", _) => json!(SCHEMA_VERSION),
        ("kind", _) => json!(record.kind.map(RecordKind::as_str)),
        // OpenTelemetry's count has the cached tokens in it.
        ("input_tokens", _) => {
            let parts = ["input_tokens", "cache_read_tokens", "cache_write_tokens"];
            let counts = parts.map(|part| match record.cell(part) {
                Cell::Int(n) => Some(*n),
                _ => None,
            });
            let sum = counts
                .iter()
                .flatten()
                .fold(0i64, |a, b| a.saturating_add(*b));
            json!(counts.iter().any(Option::is_some).then_some(sum))
        }
        (_, Cell::Int(micro)) if column.starts_with("cost_") => {
            json!(MicroUsd(*micro).to_usd_string())
        }
        (_, Cell::Null) => Value::Null,
        (_, Cell::Text(text)) => json!(text),
        (_, Cell::Int(n)) => json!(n),
        (_, Cell::Bool(b)) => json!(b),
        (_, Cell::Time(at)) => json!(stamp(*at)),
        (_, Cell::Bytes(bytes)) => json!(hex(bytes)),
        (_, Cell::Json(value)) => value.clone(),
    }
}

/// RFC 3339 in UTC, always with six decimals.
fn stamp(at: OffsetDateTime) -> String {
    let at = at.to_offset(UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        at.microsecond()
    )
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    fn given(filters: &[(&'static str, &str)]) -> BTreeMap<&'static str, String> {
        let owned = filters
            .iter()
            .map(|(name, value)| (*name, (*value).to_owned()));
        owned.collect()
    }

    #[test]
    fn a_cursor_reads_back() {
        let filters = given(&[("event", "key."), ("actor", "a")]);
        let cursor = Cursor {
            v: 1,
            route: "events".into(),
            order: "occurred".into(),
            at: micros(datetime!(2026-12-26 09:00:00.000001 UTC)),
            id: Uuid::from_u128(9),
            from: micros(datetime!(2026-12-26 00:00 UTC)),
            to: Some(micros(datetime!(2026-12-27 00:00 UTC))),
            filter: digest(&filters),
        };
        let text = cursor.to_text();
        assert!(!text.contains('='), "{text}");
        let read = |route, order, filters| Cursor::read(&text, route, order, filters, None, None);
        let (order, window) = read(Route::Events, Some(Order::Occurred), &filters).unwrap();
        assert_eq!(order, Order::Occurred);
        let unsaid = read(Route::Events, None, &filters);
        assert!(matches!(unsaid, Ok((Order::Occurred, _))));
        assert_eq!(window.from, datetime!(2026-12-26 00:00 UTC));
        assert_eq!(window.to, Some(datetime!(2026-12-27 00:00 UTC)));
        let after = window.after.unwrap();
        assert_eq!(after.at, datetime!(2026-12-26 09:00:00.000001 UTC));
        assert_eq!(after.id, Uuid::from_u128(9));
        for (route, order, filters) in [
            (Route::Calls, Order::Occurred, &filters),
            (Route::Events, Order::Recorded, &filters),
            (Route::Events, Order::Occurred, &given(&[("event", "key.")])),
        ] {
            let read = read(route, Some(order), filters);
            assert!(matches!(read, Err(ApiError::InvalidCursor)));
        }
    }

    /// The hash is of `name=value` lines, by name, so another version of
    /// Sekisho finds the same.
    #[test]
    fn a_filters_hash_is_of_its_lines() {
        let filters = given(&[("event", "key."), ("actor", "a")]);
        let lines = Sha256::digest("actor=a\nevent=key.\n");
        assert_eq!(digest(&filters), hex(&lines));
        assert_eq!(digest(&given(&[])), hex(&Sha256::digest("")));
    }

    #[test]
    fn times_before_1970_round_down() {
        let at = datetime!(1969-12-31 23:59:59.999999500 UTC);
        assert_eq!(micros(at), -1);
        assert_eq!(
            from_micros(-1),
            Some(datetime!(1969-12-31 23:59:59.999999 UTC))
        );
        assert_eq!(from_micros(i64::MAX), None);
        assert_eq!(from_micros(i64::MIN), None);
    }

    #[test]
    fn times_have_six_decimals() {
        let at = datetime!(2026-01-02 03:04:05 +01:00);
        assert_eq!(stamp(at), "2026-01-02T02:04:05.000000Z");
        let at = datetime!(2026-01-02 03:04:05.000120 UTC);
        assert_eq!(stamp(at), "2026-01-02T03:04:05.000120Z");
    }

    #[test]
    fn only_the_first_type_accepted_makes_an_export() {
        for (accept, format) in [
            ("text/csv", Some(Format::Csv)),
            ("Text/CSV; header=present, */*;q=0.1", Some(Format::Csv)),
            ("application/x-ndjson", Some(Format::Ndjson)),
            ("application/json, text/csv", None),
            ("*/*", None),
            ("text/*", None),
            ("", None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(ACCEPT, accept.parse().unwrap());
            assert_eq!(accepted(&headers), format, "{accept}");
        }
        assert_eq!(accepted(&HeaderMap::new()), None);
    }
}
