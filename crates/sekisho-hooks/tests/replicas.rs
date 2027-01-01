//! Two Sekishos behind one gateway: a request's stream hook runs in one, and
//! agentgateway's rate-limit calls may reach the other. Whatever goes where,
//! the request is one row with one charge, and no smaller than with a single
//! Sekisho.

use std::sync::Arc;
use std::time::Duration;

use prost_types::value::Kind;
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::keys::hash_secret;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{EnvName, ModelName, ProviderName};
use sekisho_core::subject_token::SubjectKey;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::drain::Drain;
use sekisho_hooks::extproc::StreamGuard;
use sekisho_hooks::mcp_guard::{Caller, McpGuard, ToolMessage, UpstreamRefusals};
use sekisho_hooks::ratelimit::{Charger, Fallbacks, Unpriced};
use sekisho_hooks::tally::Tallies;
use sekisho_proto::common::HeaderValue;
use sekisho_proto::ext_proc::external_processor_client::ExternalProcessorClient;
use sekisho_proto::ext_proc::external_processor_server::ExternalProcessorServer;
use sekisho_proto::ext_proc::processing_request::Request;
use sekisho_proto::ext_proc::{
    HeaderMap, HttpBody, HttpHeaders, ProcessingRequest, ProcessingResponse,
};
use sekisho_proto::ratelimit::rate_limit_descriptor::Entry;
use sekisho_proto::ratelimit::rate_limit_service_client::RateLimitServiceClient;
use sekisho_proto::ratelimit::rate_limit_service_server::RateLimitServiceServer;
use sekisho_proto::ratelimit::{RateLimitDescriptor, RateLimitRequest};
use sekisho_store::{
    Budget, BudgetScope, EnvironmentSpec, NewBudget, NewModel, NewProvider, Store,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::keys::in_a_month;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep, timeout};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::Streaming;
use tonic::transport::Channel;

const CHARGE_SECRET: &str = "test-charge-secret";
const MESSAGES: &str = "/env/data-team/anthropic/v1/messages";
const CHAT: &str = "/env/data-team/openai/v1/chat/completions";
/// How often a kept report is looked at. Charged at the second look that
/// finds its replica gone.
const LOOK: Duration = Duration::from_millis(300);
/// Long enough for anything that is still to be charged.
const SETTLED: Duration = Duration::from_millis(1_500);
/// How long the Sekisho that relayed an answer waits for its report. Short,
/// since most tests have none coming.
const TALLY_WAIT: Duration = Duration::from_millis(300);

struct NoRefusals;

#[tonic::async_trait]
impl UpstreamRefusals for NoRefusals {
    async fn refused(
        &self,
        _: &Caller,
        _: &EnvName,
        _: &str,
        _: u16,
        _: Option<&str>,
    ) -> ToolMessage {
        unreachable!("no MCP server here")
    }

    async fn url_elicitation(&self, _: &Caller, _: &EnvName, _: &str) -> ToolMessage {
        unreachable!("no MCP server here")
    }
}

/// One Sekisho, as agentgateway sees it.
struct Replica {
    rls: RateLimitServiceClient<Channel>,
    ext: ExternalProcessorClient<Channel>,
    tallies: Tallies,
    drain: Drain,
}

struct Rig {
    store: TestStore,
    budget: Budget,
    token: String,
    key: String,
    person: String,
    a: Replica,
    b: Replica,
}

async fn replica(store: &Store, cache: &Arc<AuthCache>, tally_wait: Duration) -> Replica {
    let (tallies, drain) = (Tallies::new(), Drain::new());
    store.renew_replica(tallies.replica()).await.unwrap();
    let clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync> = Arc::new(OffsetDateTime::now_utc);
    let charger = Charger {
        cache: Arc::clone(cache),
        store: store.clone(),
        clock: Arc::clone(&clock),
        charge_secret_sha256: hash_secret(CHARGE_SECRET),
        tallies: tallies.clone(),
        tally_wait,
        fallbacks: Fallbacks::new(LOOK, 100),
        unpriced: Unpriced::default(),
        drain: drain.clone(),
    };
    let guard = StreamGuard {
        cache: Arc::clone(cache),
        store: store.clone(),
        audit: sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0,
        clock,
        charger: charger.clone(),
        drain: drain.clone(),
        mcp: McpGuard {
            subject_key: SubjectKey::new([9; 32]),
            refusals: Arc::new(NoRefusals),
        },
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(ExternalProcessorServer::new(guard))
            .add_service(RateLimitServiceServer::new(charger))
            .serve_with_incoming(TcpListenerStream::new(listener)),
    );
    Replica {
        rls: RateLimitServiceClient::connect(addr.clone()).await.unwrap(),
        ext: ExternalProcessorClient::connect(addr).await.unwrap(),
        tallies,
        drain,
    }
}

/// Two Sekishos on one database, with `claude-priced` and `gpt-priced` at
/// $3 / $15 a million tokens and `claude-fable-5` at the catalog's $10 / $50.
async fn rig() -> Rig {
    rig_waiting(TALLY_WAIT).await
}

/// A rig whose replicas wait `tally_wait` for a report.
async fn rig_waiting(tally_wait: Duration) -> Rig {
    let (store, secret_box) = sekisho_testkit::store().await;
    for (provider, kind) in [
        ("anthropic", ProviderKind::Anthropic),
        ("openai", ProviderKind::OpenAi),
    ] {
        let name = ProviderName::parse(provider).unwrap();
        let new = NewProvider::keyed(name, kind, None, "k");
        store
            .create_provider(&secret_box, new, &AuditContext::system())
            .await
            .unwrap();
    }
    let usd = |n: i64| Some(MicroUsd(n * 1_000_000));
    for (model, provider, input_price, output_price) in [
        ("claude-priced", "anthropic", usd(3), usd(15)),
        ("gpt-priced", "openai", usd(3), usd(15)),
        ("claude-fable-5", "anthropic", None, None),
    ] {
        store
            .create_model(
                NewModel {
                    name: ModelName::parse(model).unwrap(),
                    provider: ProviderName::parse(provider).unwrap(),
                    input_price,
                    output_price,
                    cache_read_price: None,
                    cache_write_price: None,
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    let env = EnvName::parse("data-team").unwrap();
    let spec = EnvironmentSpec {
        access_groups: vec!["github/eng".into()],
        ..EnvironmentSpec::new(env.clone())
    };
    let admin = sekisho_testkit::people::person(&store, "admin@example.com", &["eng"]).await;
    store
        .upsert_environment(spec, admin, &AuditContext::system())
        .await
        .unwrap();
    let alice = sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await;
    let (key, token) = store
        .create_key(&env, alice, "ci", in_a_month(), &AuditContext::system())
        .await
        .unwrap();
    let budget = store
        .create_budget(
            NewBudget {
                name: "team".into(),
                scope: BudgetScope::Environment(env),
                limit: MicroUsd::from_usd_str("1").unwrap(),
                window: BudgetWindow {
                    kind: WindowKind::Month,
                    calendar: true,
                },
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let url = || "https://sekisho.test".to_owned();
    let cache = AuthCache::load(&store, url(), url()).await.unwrap();
    cache.spawn_refresh(store.clone());
    Rig {
        a: replica(&store, &cache, tally_wait).await,
        b: replica(&store, &cache, tally_wait).await,
        budget,
        token,
        key: key.id.as_str().to_owned(),
        person: alice.to_string(),
        store,
    }
}

impl Rig {
    /// What the rendered config tells the stream hook of a request for
    /// `model`, and its descriptors tell the rate-limit service.
    fn entries(&self, model: &str) -> Vec<Entry> {
        [
            ("env", "data-team"),
            ("key", &self.key),
            ("person", &self.person),
            ("secret", CHARGE_SECRET),
            ("model", model),
            ("tool", "claude-code"),
            ("tool_version", "2.1.300"),
            ("session", "s-1"),
            ("user_agent", "claude-cli/2.1.300"),
            ("trace_id", ""),
            ("on_behalf_of", ""),
        ]
        .map(|(key, value)| entry(key, value))
        .to_vec()
    }

    /// One of agentgateway's rate-limit calls for `request`.
    fn call(&self, model: &str, request: &str, measures: &[(&str, u64)]) -> RateLimitRequest {
        let descriptors = measures.iter().map(|(measure, count)| {
            let mut entries = self.entries(model);
            entries.extend([entry("request", request), entry("measure", measure)]);
            RateLimitDescriptor {
                entries,
                hits_addend: Some(*count),
                ..Default::default()
            }
        });
        RateLimitRequest {
            domain: "sekisho".into(),
            descriptors: descriptors.collect(),
            hits_addend: 0,
        }
    }

    /// The request-side call: every cost 0, and the prompt count.
    fn start(&self, model: &str, request: &str, prompt: u64) -> RateLimitRequest {
        let costs = ["input", "output", "catalog", "finished"].map(|m| (m, 0));
        self.call(
            model,
            request,
            &[&costs[..], &[("prompt", prompt)]].concat(),
        )
    }

    /// The rows of `model_calls` once there are `count`, and nothing else has
    /// come for a while.
    async fn rows(&self, count: usize) -> Vec<Value> {
        let read = async || -> Vec<Value> {
            sqlx::query_scalar("select to_jsonb(c) from model_calls c order by recorded_at, id")
                .fetch_all(self.store.pool())
                .await
                .unwrap()
        };
        let start = Instant::now();
        while read().await.len() < count {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{:#?}, expected {count}",
                read().await
            );
            sleep(Duration::from_millis(20)).await;
        }
        sleep(SETTLED).await;
        let rows = read().await;
        assert_eq!(rows.len(), count, "{rows:#?}");
        // The budget has what the rows say, no more and no less.
        let total: i64 = rows.iter().filter_map(|r| r["cost_total"].as_i64()).sum();
        let budget = std::slice::from_ref(&self.budget);
        let spent = self.store.status(budget, OffsetDateTime::now_utc()).await;
        assert_eq!(spent.unwrap()[0].spent, MicroUsd(total));
        rows
    }
}

fn entry(key: &str, value: &str) -> Entry {
    Entry {
        key: key.into(),
        value: value.into(),
    }
}

/// `fields` as the attributes of a message, where agentgateway puts them.
fn attributes(
    fields: impl IntoIterator<Item = (String, Kind)>,
) -> std::collections::HashMap<String, prost_types::Struct> {
    let fields = fields
        .into_iter()
        .map(|(key, kind)| (key, prost_types::Value { kind: Some(kind) }))
        .collect();
    let fields = prost_types::Struct { fields };
    [("envoy.filters.http.ext_proc".to_owned(), fields)].into()
}

/// A request as its stream hook sees it.
struct Relay {
    id: String,
    tx: mpsc::Sender<ProcessingRequest>,
    out: Streaming<ProcessingResponse>,
}

impl Relay {
    /// Opens a request at `replica` with the attributes `entries`.
    async fn open(replica: &Replica, path: &str, token: &str, entries: &[Entry]) -> Relay {
        let (tx, rx) = mpsc::channel(8);
        let header = |key: &str, value: String| HeaderValue {
            key: key.into(),
            raw_value: value.into_bytes(),
            ..Default::default()
        };
        let headers = vec![
            header(":path", path.into()),
            header("authorization", format!("Bearer {token}")),
        ];
        let text = |e: &Entry| (e.key.clone(), Kind::StringValue(e.value.clone()));
        tx.send(ProcessingRequest {
            request: Some(Request::RequestHeaders(HttpHeaders {
                headers: Some(HeaderMap { headers }),
                end_of_stream: true,
            })),
            attributes: attributes(entries.iter().map(text)),
            ..Default::default()
        })
        .await
        .unwrap();
        let out = replica.ext.clone().process(ReceiverStream::new(rx)).await;
        let mut relay = Relay {
            id: String::new(),
            tx,
            out: out.unwrap().into_inner(),
        };
        let answer = relay.next().await;
        let metadata = answer.dynamic_metadata.expect("the request's ID");
        let Some(Kind::StringValue(id)) = &metadata.fields["sekisho_request"].kind else {
            panic!("no ID: {metadata:?}")
        };
        relay.id = id.clone();
        relay
    }

    async fn next(&mut self) -> ProcessingResponse {
        timeout(Duration::from_secs(2), self.out.next())
            .await
            .expect("an answer within 2 s")
            .expect("an answer")
            .unwrap()
    }

    /// The answer's headers, with what agentgateway knows of it by then.
    async fn answered(&mut self, status: u16, known: &[(&str, f64)]) {
        let status = HeaderValue {
            key: ":status".into(),
            raw_value: status.to_string().into_bytes(),
            ..Default::default()
        };
        // agentgateway says -1 for what it doesn't know.
        let unknown = ["prompt", "cache_read", "cache_write", "output"].map(|k| (k, -1.0));
        let number = |&(k, v): &(&str, f64)| (k.to_owned(), Kind::NumberValue(v));
        self.tx
            .send(ProcessingRequest {
                request: Some(Request::ResponseHeaders(HttpHeaders {
                    headers: Some(HeaderMap {
                        headers: vec![status],
                    }),
                    end_of_stream: false,
                })),
                attributes: attributes(unknown.iter().chain(known).map(number)),
                ..Default::default()
            })
            .await
            .unwrap();
        self.next().await;
    }

    async fn body(&mut self, chunk: impl Into<Vec<u8>>) {
        self.tx
            .send(ProcessingRequest {
                request: Some(Request::ResponseBody(HttpBody {
                    body: chunk.into(),
                    end_of_stream: false,
                })),
                ..Default::default()
            })
            .await
            .unwrap();
        self.next().await;
    }

    /// `n` chunks of a Claude answer, each a token to agentgateway's counting.
    async fn claude(&mut self, n: usize) {
        for _ in 0..n {
            let delta = json!({ "type": "content_block_delta", "index": 0,
                "delta": { "type": "text_delta", "text": "hello" } });
            self.body(format!("data: {delta}\n\n")).await;
        }
    }
}

fn pick(row: &Value, columns: &[&str]) -> Vec<Value> {
    columns.iter().map(|c| row[*c].clone()).collect()
}

const FIGURES: [&str; 5] = [
    "input_tokens",
    "output_tokens",
    "cost_total",
    "estimated",
    "status",
];

fn message_start() -> String {
    let start = json!({ "type": "message_start",
        "message": { "usage": { "input_tokens": 1_000, "output_tokens": 1 } } });
    format!("data: {start}\n\n")
}

/// A stream that broke off without usage, and none of agentgateway's calls
/// where its stream hook ran: that Sekisho charges it all the same, and says
/// who made it as if the calls had come.
#[tokio::test]
async fn a_broken_stream_is_charged_by_the_replica_that_relayed_it() {
    let mut rig = rig().await;
    let entries = rig.entries("claude-priced");
    let mut relay = Relay::open(&rig.a, MESSAGES, &rig.token, &entries).await;
    let start = rig.start("claude-priced", &relay.id, 1_000);
    rig.b.rls.should_rate_limit(start).await.unwrap();
    relay.answered(200, &[("prompt", 1_000.0)]).await;
    relay.claude(10).await;
    drop(relay);
    let rows = rig.rows(1).await;
    // 10 tokens, 13 as Claude counts them.
    assert_eq!(
        pick(&rows[0], &FIGURES),
        [
            json!(1_000),
            json!(13),
            json!(3_195),
            json!(true),
            json!(200)
        ]
    );
    let who = [
        "actor_id",
        "actor_name",
        "key_id",
        "environment_name",
        "model",
        "provider",
        "tool_name",
        "tool_version",
        "tool_session",
        "user_agent",
        "trace_id",
    ];
    assert_eq!(
        pick(&rows[0], &who),
        [
            json!(rig.person),
            json!("alice@example.com"),
            json!(rig.key),
            json!("data-team"),
            json!("claude-priced"),
            json!("anthropic"),
            json!("claude-code"),
            json!("2.1.300"),
            json!("s-1"),
            json!("claude-cli/2.1.300"),
            Value::Null,
        ]
    );
}

/// A Claude stream that broke off after `message_start` is reported with that
/// event's output count. The report says the answer didn't finish, so the
/// Sekisho that relayed it charges what the client got, wherever the report
/// went and whichever came first.
#[tokio::test]
async fn a_broken_claude_stream_is_charged_what_was_relayed() {
    for (report_at_b, before_the_end) in
        [(true, true), (true, false), (false, true), (false, false)]
    {
        let mut rig = rig().await;
        let entries = rig.entries("claude-priced");
        let mut relay = Relay::open(&rig.a, MESSAGES, &rig.token, &entries).await;
        let id = relay.id.clone();
        let start = rig.start("claude-priced", &id, 1_000);
        let report = rig.call(
            "claude-priced",
            &id,
            &[("input", 1_000), ("output", 1), ("finished", 0)],
        );
        let to = if report_at_b { &mut rig.b } else { &mut rig.a };
        to.rls.should_rate_limit(start).await.unwrap();
        relay.answered(200, &[("prompt", 1_000.0)]).await;
        relay.body(message_start()).await;
        relay.claude(100).await;
        if before_the_end {
            to.rls.should_rate_limit(report).await.unwrap();
            // A client slow to take what is left.
            sleep(LOOK * 4).await;
            drop(relay);
        } else {
            drop(relay);
            to.rls.should_rate_limit(report).await.unwrap();
        }
        let rows = rig.rows(1).await;
        assert_eq!(
            pick(&rows[0], &FIGURES),
            [
                json!(1_000),
                json!(130),
                json!(4_950),
                json!(true),
                json!(200)
            ],
            "at the other: {report_at_b}, before the end: {before_the_end}"
        );
    }
}

/// A buffered answer without usage is reported before the client has any of
/// it. However long the client takes, and though the Sekisho with the report
/// stops meanwhile, the one that relays it charges it, for more than the
/// report says.
#[tokio::test]
async fn a_slow_buffered_answer_is_charged_by_the_replica_that_relays_it() {
    for stops in [false, true] {
        let mut rig = rig().await;
        let entries = rig.entries("gpt-priced");
        let mut relay = Relay::open(&rig.a, CHAT, &rig.token, &entries).await;
        let id = relay.id.clone();
        let start = rig.start("gpt-priced", &id, 1_000);
        rig.b.rls.should_rate_limit(start).await.unwrap();
        let report = [("prompt", 0), ("finished", 1), ("status", 200)];
        let report = rig.call("gpt-priced", &id, &report);
        rig.b.rls.should_rate_limit(report).await.unwrap();
        relay.answered(200, &[("prompt", 1_000.0)]).await;
        if stops {
            sleep(Duration::from_millis(100)).await;
            let drained = rig
                .b
                .drain
                .run(Duration::ZERO, Duration::from_secs(5))
                .await;
            assert_eq!(drained.charges_left, 0);
            rig.store
                .remove_replica(rig.b.tallies.replica())
                .await
                .unwrap();
        }
        sleep(LOOK * 5).await;
        relay.body("{\"choices\":[]}").await;
        drop(relay);
        let rows = rig.rows(1).await;
        assert_eq!(
            pick(&rows[0], &FIGURES),
            [
                json!(1_000),
                json!(0),
                json!(3_000),
                json!(true),
                json!(200)
            ],
            "the other stops: {stops}"
        );
    }
}

/// Once the Sekisho that relayed an answer is gone, the one that keeps its
/// report charges it: whether that one said it stopped or was killed.
#[tokio::test]
async fn a_kept_report_is_charged_once_its_replica_is_gone() {
    for killed in [false, true] {
        let mut rig = rig().await;
        // As if its hook ran in a Sekisho that never charges it.
        let id = format!("{}{}", rig.a.tallies.replica(), "0".repeat(24));
        let measures = [("input", 1_000), ("output", 40), ("finished", 0)];
        let report = rig.call("gpt-priced", &id, &measures);
        rig.b.rls.should_rate_limit(report).await.unwrap();
        sleep(LOOK * 4).await;
        rig.rows(0).await;
        if killed {
            sqlx::query("update replicas set seen_at = seen_at - interval '2 minutes'")
                .execute(rig.store.pool())
                .await
                .unwrap();
        } else {
            let gone = rig.a.tallies.replica();
            rig.store.remove_replica(gone).await.unwrap();
        }
        let rows = rig.rows(1).await;
        // The answer had at least the tokens the report counts.
        assert_eq!(
            pick(&rows[0], &FIGURES),
            [
                json!(1_000),
                json!(40),
                json!(3_600),
                json!(true),
                Value::Null
            ],
            "killed: {killed}"
        );
    }
}

/// A complete report is charged where it comes, at its own figures, and the
/// Sekisho that relayed the answer adds nothing.
#[tokio::test]
async fn a_complete_report_at_the_other_replica_is_the_only_charge() {
    // The other Sekisho's charge must be in the database before this is over,
    // on a busy machine too.
    let tally_wait = Duration::from_secs(2);
    let mut rig = rig_waiting(tally_wait).await;
    let entries = rig.entries("claude-fable-5");
    let mut relay = Relay::open(&rig.a, MESSAGES, &rig.token, &entries).await;
    let id = relay.id.clone();
    let start = rig.start("claude-fable-5", &id, 1_000);
    rig.b.rls.should_rate_limit(start).await.unwrap();
    relay.answered(200, &[("prompt", 1_000.0)]).await;
    relay.body(message_start()).await;
    relay.claude(3).await;
    let measures = [
        ("input", 1_000),
        ("output", 57),
        ("catalog", 12_345),
        ("finished", 1),
    ];
    let report = rig.call("claude-fable-5", &id, &measures);
    rig.b.rls.should_rate_limit(report).await.unwrap();
    drop(relay);
    // Only then could the one that relayed the answer charge it as well.
    sleep(tally_wait).await;
    let rows = rig.rows(1).await;
    assert_eq!(
        pick(
            &rows[0],
            &["output_tokens", "cost_total", "priced_by", "estimated"]
        ),
        [json!(57), json!(12_345), json!("catalog"), json!(false)]
    );
}

/// The report of a complete answer is lost with the Sekisho it went to: the
/// one that relayed the answer has the provider's counts, of a buffered
/// answer from its headers and of a stream from its events.
#[tokio::test]
async fn an_answer_whose_report_is_lost_is_charged_the_providers_counts() {
    let rig = rig().await;
    let entries = rig.entries("gpt-priced");
    let mut relay = Relay::open(&rig.a, CHAT, &rig.token, &entries).await;
    let known = [("prompt", 1_000.0), ("cache_read", 600.0), ("output", 20.0)];
    relay.answered(200, &known).await;
    relay.body("{\"choices\":[]}").await;
    drop(relay);
    let mut relay = Relay::open(&rig.a, CHAT, &rig.token, &entries).await;
    relay.answered(200, &[("prompt", 900.0)]).await;
    for chunk in [
        json!({ "choices": [{ "delta": { "content": "hello" } }] }),
        json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] }),
        json!({ "choices": [], "usage": { "prompt_tokens": 1_000, "completion_tokens": 20,
            "prompt_tokens_details": { "cached_tokens": 600 } } }),
    ] {
        relay.body(format!("data: {chunk}\n\n")).await;
    }
    drop(relay);
    for row in rig.rows(2).await {
        // 400 at $3, 600 at half of it, and 20 at $15.
        assert_eq!(
            pick(
                &row,
                &["input_tokens", "cache_read_tokens", "output_tokens"]
            ),
            [json!(400), json!(600), json!(20)]
        );
        assert_eq!(
            pick(&row, &["cost_total", "estimated"]),
            [json!(2_400), json!(false)]
        );
    }
}

/// With one Sekisho, a request is still one row, whether its report comes or
/// not, and one that no provider answered is a row without a cost.
#[tokio::test]
async fn one_replica_records_each_request_once() {
    let mut rig = rig().await;
    let entries = rig.entries("claude-priced");
    for (n, reported) in [true, false].into_iter().enumerate() {
        let mut relay = Relay::open(&rig.a, MESSAGES, &rig.token, &entries).await;
        let id = relay.id.clone();
        let start = rig.start("claude-priced", &id, 1_000);
        rig.a.rls.should_rate_limit(start).await.unwrap();
        relay.answered(200, &[("prompt", 1_000.0)]).await;
        relay.claude(10).await;
        if reported {
            let measures = [("input", 1_000), ("output", 20), ("finished", 1)];
            let report = rig.call("claude-priced", &id, &measures);
            rig.a.rls.should_rate_limit(report).await.unwrap();
        }
        drop(relay);
        let row = rig.rows(n + 1).await.remove(n);
        let (output, total) = if reported { (20, 3_300) } else { (13, 3_195) };
        assert_eq!(
            pick(&row, &["output_tokens", "cost_total", "estimated"]),
            [json!(output), json!(total), json!(!reported)]
        );
    }
    let relay = Relay::open(&rig.a, MESSAGES, &rig.token, &entries).await;
    let start = rig.start("claude-priced", &relay.id, 1_000);
    rig.b.rls.should_rate_limit(start).await.unwrap();
    drop(relay);
    let row = rig.rows(3).await.remove(2);
    assert_eq!(
        pick(&row, &["priced_by", "cost_total", "status", "estimated"]),
        [json!("unpriced"), Value::Null, Value::Null, json!(false)]
    );
}

/// The attributes charge someone, so they count only with this install's
/// secret, and only for a model call: counting tokens isn't one.
#[tokio::test]
async fn attributes_without_the_secret_or_for_a_token_count_charge_nothing() {
    let rig = rig().await;
    let entries = rig.entries("claude-priced");
    let but = |key: &str, value: &str| {
        let mut entries = entries.clone();
        entries.retain(|e| e.key != key);
        entries.push(entry(key, value));
        entries
    };
    let gemini = "/env/data-team/gemini/v1beta/models/claude-priced:countTokens";
    let count = format!("{MESSAGES}/count_tokens");
    for (path, entries) in [
        (MESSAGES, but("secret", "a guess")),
        (MESSAGES, but("person", "")),
        (MESSAGES, but("key", "")),
        (MESSAGES, Vec::new()),
        (gemini, entries.clone()),
        (count.as_str(), entries.clone()),
    ] {
        let mut relay = Relay::open(&rig.a, path, &rig.token, &entries).await;
        relay
            .answered(200, &[("prompt", 1_000.0), ("output", 20.0)])
            .await;
        relay.claude(10).await;
    }
    rig.rows(0).await;
}
