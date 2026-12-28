//! Webhooks: the admin API, and deliveries to receivers in this process.
//!
//! The deliverers here are the tests' own, run at the times the tests choose:
//! nothing waits for a schedule.

mod common;

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use axum::routing::post;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{ADMIN_GROUP, TestApp, app_from, settings};
use sekisho_core::mac::hmac_sha256;
use sekisho_outbound::{Outbound, OwnAddresses};
use sekisho_server::alerts::deliver::Deliverer;
use sekisho_server::app::{Settings, start_webhook_delivery};
use sekisho_store::webhooks::{Alert, EventType, SigningSecret, enqueue};
use sekisho_store::{LogLevel, Store, StoreOptions};
use sekisho_testkit::webhooks as receivers;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::Notify;
use tracing_subscriber::util::SubscriberInitExt as _;
use uuid::Uuid;

/// [`settings`] whose own addresses need no lookup.
fn at_addresses() -> Settings {
    let mut settings = settings();
    settings.hooks.authz_http = "127.0.0.1:9080".into();
    settings.hooks.grpc = "127.0.0.1:9081".into();
    settings.hooks.services = "127.0.0.1:9082".into();
    settings
}

/// The server, and receivers that answer as their URL says.
struct Hooks {
    app: TestApp,
    receiver: String,
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

async fn hooks() -> Hooks {
    Hooks {
        app: app_from(at_addresses()).await,
        receiver: serve(receivers::router()).await,
    }
}

impl Hooks {
    /// Where `test` gets `answer`.
    fn url(&self, answer: &str, test: &str) -> String {
        format!("{}/_webhooks/{answer}/{test}", self.receiver)
    }

    /// An endpoint at `url` for the whole install: its ID and secret.
    async fn endpoint(&self, url: &str) -> (Uuid, String) {
        let r = self
            .app
            .admin("POST", "/api/v1/webhooks", Some(new(url)))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
        let secret = r.body["secret"].as_str().unwrap().to_owned();
        (id_in(&r.body), secret)
    }

    /// Queues a test event: the delivery's ID.
    async fn test(&self, endpoint: Uuid) -> Uuid {
        let path = format!("/api/v1/webhooks/{endpoint}/test");
        let r = self.app.admin("POST", &path, None).await;
        assert_eq!(r.status, 202, "{}", r.text);
        id_in(&r.body)
    }

    async fn patch(&self, endpoint: Uuid, change: Value) -> common::Reply {
        let path = format!("/api/v1/webhooks/{endpoint}");
        self.app.admin("PATCH", &path, Some(change)).await
    }

    async fn rotate(&self, endpoint: Uuid) -> Value {
        let path = format!("/api/v1/webhooks/{endpoint}/rotate-secret");
        let r = self.app.admin("POST", &path, None).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body
    }

    async fn get(&self, endpoint: Uuid) -> Value {
        let path = format!("/api/v1/webhooks/{endpoint}");
        let r = self.app.admin("GET", &path, None).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body
    }

    /// The delivery log, newest first.
    async fn deliveries(&self, endpoint: Uuid) -> Vec<Value> {
        let path = format!("/api/v1/webhooks/{endpoint}/deliveries");
        let r = self.app.admin("GET", &path, None).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body.as_array().unwrap().clone()
    }

    /// The endpoint's only delivery.
    async fn delivery(&self, endpoint: Uuid) -> Value {
        let mut deliveries = self.deliveries(endpoint).await;
        assert_eq!(deliveries.len(), 1, "{deliveries:?}");
        deliveries.remove(0)
    }

    /// What `test` got, oldest first.
    async fn got(&self, test: &str) -> Vec<Value> {
        let url = format!("{}/_webhooks/{test}", self.receiver);
        let answer = self.app.http.get(url).send().await.unwrap();
        answer.json().await.unwrap()
    }

    async fn now(&self) -> OffsetDateTime {
        self.app.store.database_time().await.unwrap()
    }

    fn deliverer(&self) -> Deliverer {
        self.deliverer_on((*self.app.store).clone(), Duration::from_secs(10))
    }

    fn deliverer_on(&self, store: Store, deadline: Duration) -> Deliverer {
        let own = OwnAddresses::default();
        let outbound = Outbound::new(true);
        Deliverer::new(
            store,
            self.app.sb.clone(),
            outbound,
            Arc::new(own),
            deadline,
        )
    }

    /// Sends what is due now, one delivery for each endpoint, and waits.
    async fn send_now(&self) {
        self.send_at(self.now().await).await;
    }

    async fn send_at(&self, now: OffsetDateTime) {
        let deliverer = self.deliverer();
        deliverer.run_due(now).await.unwrap();
        deliverer.idle().await;
    }
}

fn new(url: &str) -> Value {
    json!({
        "name": "Ops",
        "url": url,
        "format": "standard",
        "allow_private_network": true,
    })
}

fn id_in(body: &Value) -> Uuid {
    body["id"].as_str().unwrap().parse().unwrap()
}

fn time_in(body: &Value, field: &str) -> OffsetDateTime {
    let text = body[field].as_str();
    let text = text.unwrap_or_else(|| panic!("no {field} in {body}"));
    OffsetDateTime::parse(text, &Rfc3339).unwrap()
}

/// Refused with exactly this field.
fn refused(r: &common::Reply, field: &str) -> String {
    assert_eq!(r.status, 422, "{}", r.text);
    let fields = r.body["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 1, "{}", r.text);
    assert_eq!(fields[0]["field"], field, "{}", r.text);
    fields[0]["message"].as_str().unwrap().to_owned()
}

fn header<'a>(request: &'a Value, name: &str) -> &'a str {
    request["headers"][name].as_str().unwrap()
}

fn raw(request: &Value) -> Vec<u8> {
    STANDARD.decode(request["body"].as_str().unwrap()).unwrap()
}

/// Which of a request's signatures `secret` made, by its place.
fn signed_by(request: &Value, secret: &str) -> Option<usize> {
    let secret = SigningSecret::parse(secret).unwrap();
    let (id, timestamp) = (
        header(request, "webhook-id"),
        header(request, "webhook-timestamp"),
    );
    let signed = [format!("{id}.{timestamp}.").as_bytes(), &raw(request)].concat();
    let own = format!("v1,{}", STANDARD.encode(hmac_sha256(secret.key(), &signed)));
    header(request, "webhook-signature")
        .split(' ')
        .position(|signature| signature == own)
}

fn signatures(request: &Value) -> usize {
    header(request, "webhook-signature").split(' ').count()
}

/// A receiver that keeps each request until it is released.
struct Holding {
    url: String,
    got: Arc<AtomicUsize>,
    arrived: Arc<Notify>,
    release: Arc<Notify>,
}

impl Holding {
    async fn answering(status: u16) -> Self {
        let status = StatusCode::from_u16(status).unwrap();
        let (got, arrived, release) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(Notify::new()),
            Arc::new(Notify::new()),
        );
        let held = (got.clone(), arrived.clone(), release.clone());
        let hold = move || {
            let (got, arrived, release) = held.clone();
            async move {
                got.fetch_add(1, Ordering::SeqCst);
                arrived.notify_one();
                release.notified().await;
                status
            }
        };
        Self {
            url: serve(Router::new().route("/hold", post(hold))).await + "/hold",
            got,
            arrived,
            release,
        }
    }

    async fn arrived(&self) {
        let arrived = self.arrived.notified();
        let waited = tokio::time::timeout(Duration::from_secs(10), arrived).await;
        waited.expect("no request came");
    }
}

#[tokio::test]
async fn a_2xx_is_delivered_whatever_its_body() {
    let hooks = hooks().await;
    for (answer, status) in [("204", 204), ("200", 200), ("endless", 200)] {
        let (id, _) = hooks.endpoint(&hooks.url(answer, answer)).await;
        let delivery = hooks.test(id).await;
        let waiting = hooks.delivery(id).await;
        assert_eq!(waiting["state"], "pending");
        assert_eq!(waiting["attempts"], 0);
        assert_eq!(waiting["finished_at"], Value::Null);
        hooks.send_now().await;
        let sent = hooks.delivery(id).await;
        assert_eq!(id_in(&sent), delivery);
        assert_eq!(sent["event_type"], "webhook.test");
        assert_eq!(sent["state"], "delivered", "{answer}: {sent}");
        assert_eq!(sent["attempts"], 1);
        assert_eq!(sent["next_attempt_at"], Value::Null);
        assert!(sent["finished_at"].is_string());
        let log = sent["log"].as_array().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0]["status"], status);
        assert_eq!(log[0]["error"], Value::Null);
        assert!(log[0]["started_at"].is_string());
        // Not the deadline: the body isn't waited for.
        assert!(log[0]["duration_ms"].as_i64().unwrap() < 5_000, "{sent}");
        assert_eq!(hooks.got(answer).await.len(), 1);
    }
}

#[tokio::test]
async fn a_redirect_is_a_failure() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("302", "moved")).await;
    hooks.test(id).await;
    hooks.send_now().await;
    let got = hooks.got("moved").await;
    assert_eq!(got.len(), 1, "the target got nothing");
    assert_eq!(got[0]["answer"], "302");
    let sent = hooks.delivery(id).await;
    assert_eq!(sent["state"], "pending");
    assert_eq!(sent["log"][0]["status"], 302);
    assert_eq!(sent["log"][0]["error"], "redirects aren't followed");
}

#[tokio::test]
async fn a_410_disables_the_endpoint() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("410", "gone")).await;
    hooks.test(id).await;
    hooks.test(id).await;
    hooks.send_now().await;
    let deliveries = hooks.deliveries(id).await;
    let states: Vec<_> = deliveries.iter().map(|d| &d["state"]).collect();
    assert_eq!(states, ["cancelled", "failed"]);
    let endpoint = hooks.get(id).await;
    assert_eq!(endpoint["disabled_reason"], "gone");
    assert!(endpoint["disabled_at"].is_string());
    let records = hooks.app.events("webhook.disabled").await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].actor_kind, "system");
    assert_eq!(records[0].target_id, Some(id.to_string()));
    let later = hooks.now().await + time::Duration::days(2);
    hooks.send_at(later).await;
    assert_eq!(hooks.got("gone").await.len(), 1);
}

#[tokio::test]
async fn a_410_from_a_replaced_url_doesnt() {
    let hooks = hooks().await;
    let old = Holding::answering(410).await;
    let (id, _) = hooks.endpoint(&old.url).await;
    hooks.test(id).await;
    let deliverer = hooks.deliverer();
    deliverer.run_due(hooks.now().await).await.unwrap();
    old.arrived().await;
    let new = hooks.url("200", "replaced");
    let r = hooks.patch(id, json!({ "url": new })).await;
    assert_eq!(r.status, 200, "{}", r.text);
    old.release.notify_one();
    deliverer.idle().await;
    assert_eq!(hooks.get(id).await["disabled_at"], Value::Null);
    let failed = hooks.delivery(id).await;
    assert_eq!(failed["state"], "pending");
    assert_eq!(failed["log"][0]["status"], 410);
    assert!(hooks.app.events("webhook.disabled").await.is_empty());
    // What waits goes to the new URL.
    hooks.send_at(time_in(&failed, "next_attempt_at")).await;
    assert_eq!(hooks.got("replaced").await.len(), 1);
    assert_eq!(hooks.delivery(id).await["state"], "delivered");
}

#[tokio::test]
async fn each_attempt_is_signed_afresh() {
    let hooks = hooks().await;
    let (id, old) = hooks.endpoint(&hooks.url("500", "signed")).await;
    hooks.test(id).await;
    let first = hooks.now().await;
    hooks.send_at(first).await;
    let rotated = hooks.rotate(id).await;
    let new = rotated["secret"].as_str().unwrap();
    assert_ne!(new, old);
    let retry = time_in(&hooks.delivery(id).await, "next_attempt_at");
    hooks.send_at(retry).await;
    let until = time_in(&rotated, "previous_secret_until");
    hooks.send_at(until + time::Duration::SECOND).await;

    let got = hooks.got("signed").await;
    assert_eq!(got.len(), 3);
    for request in &got[1..] {
        assert_eq!(header(request, "webhook-id"), header(&got[0], "webhook-id"));
        assert_eq!(raw(request), raw(&got[0]));
    }
    let times: Vec<i64> = got
        .iter()
        .map(|r| header(r, "webhook-timestamp").parse().unwrap())
        .collect();
    assert!((times[0] - first.unix_timestamp()).abs() <= 2, "{times:?}");
    assert!((times[1] - retry.unix_timestamp()).abs() <= 2, "{times:?}");
    assert!(times[0] < times[1] && times[1] < times[2], "{times:?}");
    assert_eq!(
        (signatures(&got[0]), signed_by(&got[0], &old)),
        (1, Some(0))
    );
    assert_eq!(signatures(&got[1]), 2);
    assert_eq!(signed_by(&got[1], new), Some(0));
    assert_eq!(signed_by(&got[1], &old), Some(1));
    assert_eq!((signatures(&got[2]), signed_by(&got[2], new)), (1, Some(0)));
}

#[tokio::test]
async fn a_second_rotation_drops_the_oldest_secret() {
    let hooks = hooks().await;
    let (id, first) = hooks.endpoint(&hooks.url("200", "rotated")).await;
    let second = hooks.rotate(id).await["secret"].clone();
    let third = hooks.rotate(id).await["secret"].clone();
    hooks.test(id).await;
    hooks.send_now().await;
    let got = hooks.got("rotated").await;
    assert_eq!(signatures(&got[0]), 2);
    assert_eq!(signed_by(&got[0], third.as_str().unwrap()), Some(0));
    assert_eq!(signed_by(&got[0], second.as_str().unwrap()), Some(1));
    assert_eq!(signed_by(&got[0], &first), None);
    let records = hooks.app.events("webhook.secret_rotated").await;
    assert_eq!(records.len(), 2);
}

#[tokio::test]
async fn a_delivery_ends_after_eight_attempts() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("500", "eight")).await;
    hooks.test(id).await;
    let mut at = hooks.now().await;
    for attempt in 1..=8 {
        let before = hooks.delivery(id).await;
        assert_eq!(before["state"], "pending", "before attempt {attempt}");
        hooks.send_at(at).await;
        let after = hooks.delivery(id).await;
        assert_eq!(after["attempts"], attempt);
        if attempt < 8 {
            at = time_in(&after, "next_attempt_at");
        }
    }
    let ended = hooks.delivery(id).await;
    assert_eq!(ended["state"], "failed");
    assert_eq!(ended["next_attempt_at"], Value::Null);
    assert!(ended["finished_at"].is_string());
    assert_eq!(ended["log"].as_array().unwrap().len(), 8);
    hooks.send_at(at + time::Duration::days(1)).await;
    assert_eq!(hooks.got("eight").await.len(), 8);
    assert_eq!(hooks.get(id).await["disabled_at"], Value::Null);
}

#[tokio::test]
async fn a_retry_after_is_waited_for() {
    let hooks = hooks().await;
    let url = hooks.url("429", "busy") + "?retry_after=3600";
    let (id, _) = hooks.endpoint(&url).await;
    hooks.test(id).await;
    let now = hooks.now().await;
    hooks.send_at(now).await;
    let next = time_in(&hooks.delivery(id).await, "next_attempt_at");
    let wait = next - now;
    assert!(
        wait >= time::Duration::HOUR && wait < time::Duration::minutes(61),
        "{wait}"
    );
}

#[tokio::test]
async fn a_receiver_that_hangs_delays_no_other() {
    let hooks = hooks().await;
    let slow = Holding::answering(200).await;
    let (hanging, _) = hooks.endpoint(&slow.url).await;
    let (quick, _) = hooks.endpoint(&hooks.url("200", "quick")).await;
    hooks.test(hanging).await;
    hooks.test(quick).await;
    let deliverer = hooks.deliverer();
    deliverer.run_due(hooks.now().await).await.unwrap();
    slow.arrived().await;
    let began = Instant::now();
    while hooks.delivery(quick).await["state"] != "delivered" {
        assert!(began.elapsed() < Duration::from_secs(5), "it was delayed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(hooks.delivery(hanging).await["log"], json!([]));
    slow.release.notify_one();
    deliverer.idle().await;
    assert_eq!(hooks.delivery(hanging).await["state"], "delivered");
}

#[tokio::test]
async fn a_receiver_that_hangs_is_cut_off() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("hangs", "hangs")).await;
    hooks.test(id).await;
    let deliverer = hooks.deliverer_on((*hooks.app.store).clone(), Duration::from_millis(200));
    deliverer.run_due(hooks.now().await).await.unwrap();
    deliverer.idle().await;
    let cut = hooks.delivery(id).await;
    assert_eq!(cut["state"], "pending");
    assert_eq!(cut["log"][0]["status"], Value::Null);
    assert_eq!(cut["log"][0]["error"], "no answer within 200ms");
}

/// One replica sends eight at once, and the ninth when one of them ends.
#[tokio::test]
async fn at_most_eight_are_sent_at_once() {
    let hooks = hooks().await;
    let receiver = Holding::answering(200).await;
    for _ in 0..9 {
        let (id, _) = hooks.endpoint(&receiver.url).await;
        hooks.test(id).await;
    }
    let deliverer = hooks.deliverer();
    let now = hooks.now().await;
    let claimed = async || -> i64 {
        sqlx::query_scalar("select count(*) from webhook_endpoints where claimed_until is not null")
            .fetch_one(hooks.app.store.pool())
            .await
            .unwrap()
    };
    deliverer.run_due(now).await.unwrap();
    assert_eq!(claimed().await, 8);
    let began = Instant::now();
    while receiver.got.load(Ordering::SeqCst) < 8 {
        assert!(began.elapsed() < Duration::from_secs(10), "not all came");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    receiver.release.notify_waiters();
    deliverer.idle().await;
    assert_eq!(claimed().await, 0);
    deliverer.run_due(now).await.unwrap();
    assert_eq!(claimed().await, 1);
    receiver.release.notify_one();
    deliverer.idle().await;
    assert_eq!(receiver.got.load(Ordering::SeqCst), 9);
}

#[tokio::test]
async fn no_connection_is_held_while_sending() {
    let hooks = hooks().await;
    let receiver = Holding::answering(200).await;
    let (id, _) = hooks.endpoint(&receiver.url).await;
    hooks.test(id).await;
    let options = StoreOptions { max_connections: 1 };
    let store = Store::connect(hooks.app.store.database_url(), options)
        .await
        .unwrap();
    let deliverer = hooks.deliverer_on(store.clone(), Duration::from_secs(10));
    deliverer.run_due(hooks.now().await).await.unwrap();
    receiver.arrived().await;
    let only = tokio::time::timeout(Duration::from_secs(2), store.database_time()).await;
    only.expect("the only connection is held").unwrap();
    receiver.release.notify_one();
    deliverer.idle().await;
    assert_eq!(hooks.delivery(id).await["state"], "delivered");
}

#[tokio::test]
async fn two_replicas_deliver_once() {
    let hooks = hooks().await;
    let receiver = Holding::answering(200).await;
    let (id, _) = hooks.endpoint(&receiver.url).await;
    hooks.test(id).await;
    let (first, second) = (hooks.deliverer(), hooks.deliverer());
    let now = hooks.now().await;
    first.run_due(now).await.unwrap();
    receiver.arrived().await;
    for later in [0, 30, 59] {
        let later = now + time::Duration::seconds(later);
        second.run_due(later).await.unwrap();
        // It would be waiting for the receiver.
        let nothing = tokio::time::timeout(Duration::from_secs(2), second.idle()).await;
        nothing.expect("the second replica sends it too");
    }
    receiver.release.notify_one();
    first.idle().await;
    assert_eq!(receiver.got.load(Ordering::SeqCst), 1);
    let sent = hooks.delivery(id).await;
    assert_eq!(sent["state"], "delivered");
    assert_eq!(sent["attempts"], 1);
}

#[tokio::test]
async fn a_restart_loses_nothing() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("200", "restarted")).await;
    hooks.test(id).await;
    // It was claimed, and its replica stopped before it said how it went.
    let now = hooks.now().await;
    let lost = hooks.app.store.claim_delivery(now).await.unwrap().unwrap();
    hooks.send_at(now + time::Duration::seconds(59)).await;
    assert!(hooks.got("restarted").await.is_empty());
    hooks.send_at(now + time::Duration::seconds(61)).await;
    let got = hooks.got("restarted").await;
    assert_eq!(got.len(), 1);
    assert_eq!(header(&got[0], "webhook-id"), lost.webhook_id.to_string());
    let sent = hooks.delivery(id).await;
    assert_eq!(sent["state"], "delivered");
    assert_eq!(sent["attempts"], 2);
}

#[tokio::test]
async fn a_test_goes_to_its_endpoint_alone() {
    let hooks = hooks().await;
    let (asked, _) = hooks.endpoint(&hooks.url("200", "asked")).await;
    // Its own types don't matter.
    let r = hooks
        .patch(asked, json!({ "events": ["budget.exhausted"] }))
        .await;
    assert_eq!(r.body["events"], json!(["budget.exhausted"]), "{}", r.text);
    let (other, _) = hooks.endpoint(&hooks.url("200", "other")).await;
    hooks.test(asked).await;
    hooks.send_now().await;
    assert!(hooks.got("other").await.is_empty());
    assert!(hooks.deliveries(other).await.is_empty());
    let got = hooks.got("asked").await;
    assert_eq!(got.len(), 1);
    assert_eq!(header(&got[0], "content-type"), "application/json");
    let sent = hooks.delivery(asked).await;
    assert_eq!(header(&got[0], "webhook-id"), sent["webhook_id"]);
    let body: Value = serde_json::from_slice(&raw(&got[0])).unwrap();
    assert_eq!(body["type"], "webhook.test");
    assert_eq!(body["timestamp"], sent["occurred_at"]);
    assert!(body["data"].is_object());
}

/// The format and the names come from the endpoint as it is stored.
#[tokio::test]
async fn a_chat_and_a_card_reach_their_receivers() {
    let hooks = hooks().await;
    for format in ["chat", "teams"] {
        let mut endpoint = new(&hooks.url("200", format));
        endpoint["format"] = json!(format);
        endpoint["include_person_names"] = json!(true);
        let r = hooks
            .app
            .admin("POST", "/api/v1/webhooks", Some(endpoint))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
    let mut conn = hooks.app.store.pool().acquire().await.unwrap();
    let alert = Alert {
        event_type: EventType::BudgetExhausted,
        data: json!({}),
        person_name: Some("Ada Lovelace".to_owned()),
        environments: &[],
        occurred_at: hooks.now().await,
    };
    enqueue(&mut conn, &alert).await.unwrap();
    drop(conn);
    hooks.send_now().await;
    let sent = async |test: &str| -> Value {
        let got = hooks.got(test).await;
        assert_eq!(got.len(), 1, "{test}");
        serde_json::from_slice(&raw(&got[0])).unwrap()
    };
    let line = "Sekisho alert: budget.exhausted (Ada Lovelace)";
    assert_eq!(sent("chat").await, json!({ "text": line }));
    let card = &sent("teams").await["attachments"][0];
    assert_eq!(
        card["contentType"],
        "application/vnd.microsoft.card.adaptive"
    );
    assert_eq!(card["content"]["body"][0]["inlines"][0]["text"], line);
}

#[tokio::test]
async fn a_redelivery_keeps_the_webhook_id() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("200", "again")).await;
    let (other, _) = hooks.endpoint(&hooks.url("200", "other")).await;
    let delivery = hooks.test(id).await;
    hooks.send_now().await;
    let path = format!("/api/v1/webhooks/{id}/deliveries/{delivery}/redeliver");
    let r = hooks.app.admin("POST", &path, None).await;
    assert_eq!(r.status, 202, "{}", r.text);
    assert_eq!(id_in(&r.body), delivery);
    let asked = hooks.delivery(id).await;
    assert_eq!(asked["state"], "pending");
    assert_eq!(asked["attempts"], 0);
    hooks.send_now().await;
    let got = hooks.got("again").await;
    assert_eq!(got.len(), 2);
    assert_eq!(header(&got[0], "webhook-id"), header(&got[1], "webhook-id"));
    let sent = hooks.delivery(id).await;
    assert_eq!(sent["state"], "delivered");
    assert_eq!(sent["attempts"], 1);
    assert_eq!(sent["log"].as_array().unwrap().len(), 2);
    let theirs = format!("/api/v1/webhooks/{other}/deliveries/{delivery}/redeliver");
    assert_eq!(hooks.app.admin("POST", &theirs, None).await.status, 404);
}

#[tokio::test]
async fn a_disabled_endpoint_is_quiet() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("200", "quiet")).await;
    let delivery = hooks.test(id).await;
    let r = hooks.patch(id, json!({ "disabled": true })).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["disabled_reason"], "admin");
    assert_eq!(hooks.delivery(id).await["state"], "cancelled");
    let test = format!("/api/v1/webhooks/{id}/test");
    let redeliver = format!("/api/v1/webhooks/{id}/deliveries/{delivery}/redeliver");
    for path in [&test, &redeliver] {
        let r = hooks.app.admin("POST", path, None).await;
        assert_eq!(r.status, 409, "{path}: {}", r.text);
    }
    hooks.send_now().await;
    let r = hooks.patch(id, json!({ "disabled": false })).await;
    assert_eq!(r.body["disabled_at"], Value::Null, "{}", r.text);
    let later = hooks.now().await + time::Duration::days(1);
    hooks.send_at(later).await;
    assert!(hooks.got("quiet").await.is_empty(), "an old one was sent");
    hooks.test(id).await;
    hooks.send_now().await;
    assert_eq!(hooks.got("quiet").await.len(), 1);
}

#[tokio::test]
async fn private_hosts_need_the_switch_and_metadata_never_passes() {
    let hooks = hooks().await;
    let url = hooks.url("200", "private");
    let mut closed = new(&url);
    closed["allow_private_network"] = json!(false);
    let r = hooks
        .app
        .admin("POST", "/api/v1/webhooks", Some(closed))
        .await;
    let why = refused(&r, "url");
    assert!(why.contains("127.0.0.1"), "{why}");
    let metadata = "http://169.254.169.254/latest/";
    let r = hooks
        .app
        .admin("POST", "/api/v1/webhooks", Some(new(metadata)))
        .await;
    refused(&r, "url");

    let (id, _) = hooks.endpoint(&url).await;
    refused(&hooks.patch(id, json!({ "url": metadata })).await, "url");
    let r = hooks
        .patch(id, json!({ "allow_private_network": false }))
        .await;
    refused(&r, "allow_private_network");
    assert_eq!(hooks.get(id).await["allow_private_network"], true);

    // Each send looks again: what passed when it was saved may have moved.
    let pool = hooks.app.store.pool();
    sqlx::query("update webhook_endpoints set allow_private_network = false")
        .execute(pool)
        .await
        .unwrap();
    hooks.test(id).await;
    hooks.send_now().await;
    let failed = hooks.delivery(id).await;
    assert_eq!(failed["state"], "pending");
    assert_eq!(failed["log"][0]["status"], Value::Null);
    let why = failed["log"][0]["error"].as_str().unwrap();
    assert!(why.contains("127.0.0.1"), "{why}");
    assert!(hooks.got("private").await.is_empty());

    sqlx::query("update webhook_endpoints set allow_private_network = true, url_sealed = $1")
        .bind(hooks.app.sb.seal(metadata.as_bytes()))
        .execute(pool)
        .await
        .unwrap();
    hooks.send_at(time_in(&failed, "next_attempt_at")).await;
    let failed = hooks.delivery(id).await;
    let why = failed["log"][1]["error"].as_str().unwrap();
    assert!(why.contains("169.254.169.254"), "{why}");
    assert!(!why.contains("latest"), "{why}");
}

#[tokio::test]
async fn plain_http_is_refused() {
    let mut settings = at_addresses();
    settings.catalog.allow_plain_http = false;
    let app = app_from(settings).await;
    let plain = "http://127.0.0.1:1/x";
    let r = app
        .admin("POST", "/api/v1/webhooks", Some(new(plain)))
        .await;
    let why = refused(&r, "url");
    assert!(why.contains("https://"), "{why}");
    let r = app
        .admin(
            "POST",
            "/api/v1/webhooks",
            Some(new("https://127.0.0.1:1/x")),
        )
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    let path = format!("/api/v1/webhooks/{}", id_in(&r.body));
    let r = app
        .admin("PATCH", &path, Some(json!({ "url": plain })))
        .await;
    refused(&r, "url");
}

#[tokio::test]
async fn a_url_that_cant_be_used_is_refused() {
    let hooks = hooks().await;
    for url in [
        "",
        "not a url",
        "/only/a/path",
        "ftp://127.0.0.1/marker",
        "https://user@127.0.0.1/marker",
        "https://user:marker@127.0.0.1/",
        "https://127.0.0.1/marker#part",
        "https://nowhere.invalid/marker",
    ] {
        let r = hooks
            .app
            .admin("POST", "/api/v1/webhooks", Some(new(url)))
            .await;
        refused(&r, "url");
        assert!(!r.text.contains("marker"), "{}", r.text);
    }
    let with_query = hooks.url("200", "query") + "?sig=x";
    hooks.endpoint(&with_query).await;
}

#[tokio::test]
async fn sekishos_own_addresses_are_refused() {
    let hooks = hooks().await;
    for url in [
        "https://sekisho.test/x",
        "http://127.0.0.1:9081/x",
        "http://localhost:9082/x",
    ] {
        let r = hooks
            .app
            .admin("POST", "/api/v1/webhooks", Some(new(url)))
            .await;
        let why = refused(&r, "url");
        assert!(why.contains("Sekisho's own"), "{url}: {why}");
    }
    // And at a send, with the names resolved then.
    let (id, _) = hooks.endpoint(&hooks.url("200", "own")).await;
    hooks.test(id).await;
    let port = hooks.receiver.rsplit_once(':').unwrap().1.parse().unwrap();
    let own = OwnAddresses {
        urls: Vec::new(),
        internal: vec![("localhost".to_owned(), port)],
    };
    let deliverer = Deliverer::new(
        (*hooks.app.store).clone(),
        hooks.app.sb.clone(),
        Outbound::new(true),
        Arc::new(own),
        Duration::from_secs(10),
    );
    deliverer.run_due(hooks.now().await).await.unwrap();
    deliverer.idle().await;
    assert!(hooks.got("own").await.is_empty());
    let failed = hooks.delivery(id).await;
    let why = failed["log"][0]["error"].as_str().unwrap();
    assert!(why.contains("Sekisho's own"), "{why}");
}

/// What this process logged so far, with the filter a server has at `debug`.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn logged() -> Lines {
    static LINES: OnceLock<Lines> = OnceLock::new();
    let install = || {
        let lines = Lines::default();
        let writer = lines.clone();
        let (subscriber, _) =
            sekisho_server::log::subscriber(LogLevel::Debug, move || writer.clone());
        subscriber.init();
        lines
    };
    LINES.get_or_init(install).clone()
}

impl Lines {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Every row of the tables that know of webhooks, bytes as hexadecimal.
async fn stored(app: &TestApp) -> String {
    let mut all = String::new();
    for table in [
        "webhook_endpoints",
        "webhook_outbox",
        "webhook_deliveries",
        "webhook_attempts",
        "audit_events",
    ] {
        let rows = format!("select coalesce(string_agg(t::text, '\n'), '') from {table} t");
        let rows: String = sqlx::query_scalar(sqlx::AssertSqlSafe(rows))
            .fetch_one(app.store.pool())
            .await
            .unwrap();
        assert!(!rows.is_empty(), "{table} is empty");
        all.push_str(&rows);
    }
    all
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

#[tokio::test]
async fn the_url_and_the_secret_are_never_answered_back() {
    let lines = logged();
    let hooks = hooks().await;
    let url = hooks.url("410", "path-marker") + "?sig=query-marker";
    let r = hooks
        .app
        .admin("POST", "/api/v1/webhooks", Some(new(&url)))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    let (id, first) = (id_in(&r.body), r.body["secret"].as_str().unwrap());
    let mut answers = vec![r.text.replace(first, "")];
    let rotated = hooks.rotate(id).await;
    let second = rotated["secret"].as_str().unwrap();
    answers.push(rotated.to_string().replace(second, ""));
    assert!(first.starts_with("whsec_") && second.starts_with("whsec_"));
    // One that can't be reached, one that can and one from before a change.
    let closed = "http://127.0.0.1:1/path-marker?sig=query-marker";
    answers.push(hooks.patch(id, json!({ "url": closed })).await.text);
    let delivery = hooks.test(id).await;
    hooks.send_now().await;
    let failed = hooks.delivery(id).await;
    assert_eq!(failed["log"][0]["status"], Value::Null, "{failed}");
    let bad = "http://169.254.169.254/path-marker?sig=query-marker";
    answers.push(hooks.patch(id, json!({ "url": bad })).await.text);
    answers.push(hooks.patch(id, json!({ "url": url })).await.text);
    hooks.send_at(time_in(&failed, "next_attempt_at")).await;
    assert_eq!(hooks.get(id).await["disabled_reason"], "gone");
    for (method, path) in [
        ("GET", String::new()),
        ("GET", format!("/{id}")),
        ("GET", format!("/{id}/deliveries")),
        ("POST", format!("/{id}/test")),
        ("POST", format!("/{id}/deliveries/{delivery}/redeliver")),
        ("DELETE", format!("/{id}/x")),
    ] {
        let path = format!("/api/v1/webhooks{path}");
        answers.push(hooks.app.admin(method, &path, None).await.text);
    }
    hooks.app.audit.flush().await;
    let (stored, logged) = (stored(&hooks.app).await, lines.text());
    assert!(logged.contains(&id.to_string()), "the log is read");
    for marker in ["path-marker", "query-marker", &first[6..], &second[6..]] {
        for answer in &answers {
            assert!(!answer.contains(marker), "{answer}");
        }
        assert!(!stored.contains(marker) && !stored.contains(&hex(marker)));
        assert!(!logged.contains(marker));
    }
    let host = hooks.receiver.strip_prefix("http://").unwrap();
    assert_eq!(hooks.get(id).await["url_host"], host);
}

#[tokio::test]
async fn no_body_in_the_delivery_log() {
    let lines = logged();
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("500", "body")).await;
    let mut conn = hooks.app.store.pool().acquire().await.unwrap();
    let alert = Alert {
        event_type: EventType::BudgetExhausted,
        data: json!({ "budget": "event-marker" }),
        person_name: Some("person-marker".to_owned()),
        environments: &[],
        occurred_at: hooks.now().await,
    };
    enqueue(&mut conn, &alert).await.unwrap();
    drop(conn);
    hooks.send_now().await;
    let got = raw(&hooks.got("body").await[0]);
    let got = String::from_utf8(got).unwrap();
    assert!(got.contains("event-marker") && !got.contains("person-marker"));
    let answer = hooks.delivery(id).await.to_string();
    assert!(answer.contains("500"), "{answer}");
    let rows: String = sqlx::query_scalar(
        "select string_agg(d::text || a::text, '') from webhook_deliveries d \
         join webhook_attempts a on a.delivery_id = d.id",
    )
    .fetch_one(hooks.app.store.pool())
    .await
    .unwrap();
    let logged = lines.text();
    for marker in ["event-marker", "person-marker", receivers::ANSWER] {
        assert!(!answer.contains(marker), "{answer}");
        assert!(!rows.contains(marker), "{rows}");
        assert!(!logged.contains(marker));
    }
}

#[tokio::test]
async fn an_unreadable_secret_sends_nothing() {
    let hooks = hooks().await;
    for (column, what, fix) in [
        ("secret_sealed", "secret", "rotate it"),
        ("url_sealed", "URL", "give it again"),
    ] {
        let (id, _) = hooks.endpoint(&hooks.url("200", column)).await;
        hooks.test(id).await;
        // As after a change of SEKISHO_ENCRYPTION_KEY.
        let change = format!("update webhook_endpoints set {column} = $1 where id = $2");
        sqlx::query(sqlx::AssertSqlSafe(change))
            .bind(vec![7u8; 60])
            .bind(id)
            .execute(hooks.app.store.pool())
            .await
            .unwrap();
        hooks.send_now().await;
        assert!(hooks.got(column).await.is_empty());
        let failed = hooks.delivery(id).await;
        assert_eq!(failed["state"], "pending");
        let why = failed["log"][0]["error"].as_str().unwrap();
        assert!(why.contains(what) && why.contains(fix), "{why}");
        assert!(why.contains("SEKISHO_ENCRYPTION_KEY"), "{why}");
        // What the error asks for is enough.
        if column == "secret_sealed" {
            hooks.rotate(id).await;
        } else {
            // The switch alone needs the URL that is stored.
            let switch = json!({ "allow_private_network": true });
            let why = refused(&hooks.patch(id, switch).await, "allow_private_network");
            assert!(why.contains("SEKISHO_ENCRYPTION_KEY"), "{why}");
            let url = hooks.url("200", column);
            hooks.patch(id, json!({ "url": url })).await;
        }
        hooks.send_at(time_in(&failed, "next_attempt_at")).await;
        let sent = hooks.delivery(id).await;
        assert_eq!(sent["state"], "delivered", "{sent}");
    }
}

#[tokio::test]
async fn an_unknown_event_type_is_refused() {
    let hooks = hooks().await;
    let url = hooks.url("200", "types");
    let (id, _) = hooks.endpoint(&url).await;
    // The test event isn't one to choose.
    for (field, value) in [
        ("events", json!(["budget.exhausted", "budget.gone"])),
        ("events", json!(["webhook.test"])),
        ("format", json!("xml")),
    ] {
        let mut body = new(&url);
        body[field] = value.clone();
        let r = hooks
            .app
            .admin("POST", "/api/v1/webhooks", Some(body))
            .await;
        refused(&r, field);
        refused(&hooks.patch(id, json!({ field: value })).await, field);
    }
    let mut every = new(&url);
    every["events"] = json!([
        "budget.threshold_crossed",
        "budget.exhausted",
        "catalog.entry_quarantined",
        "catalog.entry_quarantine_lifted",
        "audit.write_failed",
        "budget.exhausted",
    ]);
    let r = hooks
        .app
        .admin("POST", "/api/v1/webhooks", Some(every))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    assert_eq!(r.body["events"].as_array().unwrap().len(), 5, "{}", r.text);
}

#[tokio::test]
async fn an_endpoint_is_made_read_changed_and_deleted() {
    let hooks = hooks().await;
    hooks.app.put_env("eng", &[]).await;
    let url = hooks.url("200", "life");
    let mut body = new(&url);
    body["environment"] = json!("nowhere");
    let r = hooks
        .app
        .admin("POST", "/api/v1/webhooks", Some(body.clone()))
        .await;
    refused(&r, "environment");
    body["environment"] = json!("eng");
    // Left out, the format is `standard`.
    body.as_object_mut().unwrap().remove("format");
    let r = hooks
        .app
        .admin("POST", "/api/v1/webhooks", Some(body))
        .await;
    assert_eq!(r.status, 201, "{}", r.text);
    let id = id_in(&r.body);
    let endpoint = hooks.get(id).await;
    let mut created = r.body.clone();
    created.as_object_mut().unwrap().remove("secret");
    assert_eq!(created, endpoint);
    assert_eq!(
        endpoint,
        json!({
            "id": id,
            "name": "Ops",
            "url_host": hooks.receiver.strip_prefix("http://").unwrap(),
            "format": "standard",
            "events": [],
            "environment": "eng",
            "include_person_names": false,
            "allow_private_network": true,
            "disabled_at": null,
            "disabled_reason": null,
            "previous_secret_until": null,
            "created_at": endpoint["created_at"],
            "created_by": "admin@example.com",
        })
    );
    let r = hooks.app.admin("GET", "/api/v1/webhooks", None).await;
    assert_eq!(r.body, json!([endpoint]));
    let r = hooks
        .patch(
            id,
            json!({ "name": "Chat", "format": "chat", "include_person_names": true }),
        )
        .await;
    assert_eq!(r.body["name"], "Chat", "{}", r.text);
    assert_eq!(r.body["format"], "chat");
    assert_eq!(r.body["include_person_names"], true);
    // An endpoint stays in its environment.
    let r = hooks.patch(id, json!({ "environment": null })).await;
    assert_eq!(r.status, 400, "{}", r.text);

    let path = format!("/api/v1/webhooks/{id}");
    assert_eq!(hooks.app.admin("DELETE", &path, None).await.status, 204);
    for (method, path) in [
        ("GET", path.clone()),
        ("DELETE", path.clone()),
        ("POST", format!("{path}/test")),
        ("POST", format!("{path}/rotate-secret")),
        ("GET", format!("{path}/deliveries")),
        ("GET", "/api/v1/webhooks/not-an-id".to_owned()),
    ] {
        let r = hooks.app.admin(method, &path, None).await;
        assert_eq!(r.status, 404, "{method} {path}: {}", r.text);
        assert_eq!(r.body["error"], "not_found", "{method} {path}");
    }
}

#[tokio::test]
async fn the_delivery_log_is_read_in_pages() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("200", "pages")).await;
    let mut made = Vec::new();
    for _ in 0..3 {
        made.insert(0, hooks.test(id).await);
    }
    let read = async |query: String| {
        let path = format!("/api/v1/webhooks/{id}/deliveries{query}");
        hooks.app.admin("GET", &path, None).await
    };
    let ids = |r: &common::Reply| -> Vec<Uuid> {
        assert_eq!(r.status, 200, "{}", r.text);
        r.body.as_array().unwrap().iter().map(id_in).collect()
    };
    assert_eq!(ids(&read(String::new()).await), made);
    assert_eq!(ids(&read("?limit=2".to_owned()).await), made[..2]);
    let rest = read(format!("?limit=2&before={}", made[1])).await;
    assert_eq!(ids(&rest), made[2..]);
    assert_eq!(ids(&read("?limit=200".to_owned()).await).len(), 3);
    for limit in ["0", "201", "-1"] {
        refused(&read(format!("?limit={limit}")).await, "limit");
    }
    for query in ["?limit=x", "?before=x", "?after=1"] {
        let r = read(query.to_owned()).await;
        assert_eq!((r.status, &r.body["error"]), (400, &json!("bad_request")));
    }
}

#[tokio::test]
async fn webhooks_are_an_admins() {
    let hooks = hooks().await;
    let (_, person) = hooks.app.sign_in("dev@example.com", &["eng"]).await;
    let (_, auditor) = hooks
        .app
        .sign_in("auditor@example.com", &[common::AUDITOR_GROUP])
        .await;
    let (_, admin) = hooks.app.sign_in("ops@example.com", &[ADMIN_GROUP]).await;
    let path = "/api/v1/webhooks";
    for (token, status) in [(&person, 403), (&auditor, 403), (&admin, 200)] {
        assert_eq!(hooks.app.by(token, "GET", path, None).await.status, status);
    }
}

#[tokio::test]
async fn delivery_runs_by_itself_until_the_stop() {
    let hooks = hooks().await;
    let (id, _) = hooks.endpoint(&hooks.url("200", "task")).await;
    let task = start_webhook_delivery(&hooks.app.state, Duration::from_millis(20));
    hooks.test(id).await;
    let began = Instant::now();
    while hooks.delivery(id).await["state"] != "delivered" {
        assert!(began.elapsed() < Duration::from_secs(10), "it isn't sent");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    hooks.app.state.stop();
    let ended = tokio::time::timeout(Duration::from_secs(5), task).await;
    ended.expect("it goes on after the stop").unwrap();
    assert_eq!(hooks.got("task").await.len(), 1);
}
