use std::sync::{Arc, Mutex, Once};
use std::thread::ThreadId;
use std::time::Duration;

use sekisho_catalog::labels::Labels;
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::pricing::PromptTokens;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_hooks::cache::AuthCache;
use sekisho_hooks::drain::Drain;
use sekisho_hooks::ratelimit::{Charger, Fallbacks, Unpriced};
use sekisho_hooks::tally::{AnswerText, ProviderUsage, Tallies};
use sekisho_proto::ratelimit::RateLimitDescriptor;
use sekisho_proto::ratelimit::RateLimitRequest;
use sekisho_proto::ratelimit::rate_limit_descriptor::Entry;
use sekisho_proto::ratelimit::rate_limit_response::Code;
use sekisho_proto::ratelimit::rate_limit_service_client::RateLimitServiceClient;
use sekisho_proto::ratelimit::rate_limit_service_server::RateLimitServiceServer;
use sekisho_store::{
    Budget, BudgetScope, EnvironmentSpec, NewBudget, NewModel, NewProvider, Store,
};
use sekisho_testkit::TestStore;
use sekisho_testkit::keys::in_a_month;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use tonic::transport::Channel;

const NOW: OffsetDateTime = datetime!(2026-11-20 12:00 UTC);

struct Rig {
    rls: RateLimitServiceClient<Channel>,
    store: TestStore,
    token: String,
    key: EnvKeyId,
    /// The key's owner (a user ID), the person charged.
    person: String,
    /// Environment, key and person budgets, all applicable to `token`.
    budgets: Vec<Budget>,
    /// The stream hook's tallies, shared with the charger.
    tallies: Tallies,
    /// The charger's charges, for a shutdown.
    drain: Drain,
    /// The charger's clock: [`NOW`] until a test moves it.
    clock: Arc<Mutex<OffsetDateTime>>,
    cache: Arc<AuthCache>,
}

/// Another Sekisho on the rig's database, with tallies of its own.
struct Replica {
    rls: RateLimitServiceClient<Channel>,
    tallies: Tallies,
    drain: Drain,
}

/// How often a rig's charger looks at an incomplete report it keeps: past the
/// end of [`settled`], so a test sees whether one is kept. The second look
/// that finds no one to charge it does so.
const FALLBACK: Duration = Duration::from_millis(1_500);

/// Starts a rate-limit service on `store` with tallies of its own.
async fn charger(
    store: &Store,
    cache: &Arc<AuthCache>,
    clock: &Arc<Mutex<OffsetDateTime>>,
    tally_wait: Duration,
    fallbacks: Fallbacks,
) -> Replica {
    let (tallies, drain) = (Tallies::new(), Drain::new());
    store.renew_replica(tallies.replica()).await.unwrap();
    let read = Arc::clone(clock);
    let charger = Charger {
        cache: Arc::clone(cache),
        store: store.clone(),
        clock: Arc::new(move || *read.lock().unwrap()),
        charge_secret_sha256: sekisho_core::keys::hash_secret(CHARGE_SECRET),
        tallies: tallies.clone(),
        tally_wait,
        fallbacks,
        unpriced: Unpriced::default(),
        drain: drain.clone(),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(RateLimitServiceServer::new(charger))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)),
    );
    let rls = RateLimitServiceClient::connect(format!("http://{addr}"))
        .await
        .unwrap();
    Replica {
        rls,
        tallies,
        drain,
    }
}

impl Rig {
    /// Another Sekisho on this rig's database.
    async fn replica(&self, fallbacks: Fallbacks) -> Replica {
        let tally_wait = Duration::from_millis(300);
        charger(&self.store, &self.cache, &self.clock, tally_wait, fallbacks).await
    }
}

async fn rig() -> Rig {
    rig_waiting(Duration::from_millis(300)).await
}

/// A rig whose charger waits `tally_wait`, after a stream ends, for
/// agentgateway's report before it estimates. Its models:
/// `claude-priced` (Anthropic, 3 / 15 USD per million tokens), `gpt-priced`
/// (OpenAI, 3 / 15), `claude-fable-5` (Anthropic, no admin price; 10 /
/// 50 in the catalog), `claude-newest` (Anthropic, no price that Sekisho
/// knows) and `qwen3` (an OpenAI-compatible host, 1 / 2).
async fn rig_waiting(tally_wait: Duration) -> Rig {
    let (store, secret_box) = sekisho_testkit::store().await;
    for (provider, kind, base_url) in [
        ("anthropic", ProviderKind::Anthropic, None),
        ("openai", ProviderKind::OpenAi, None),
        (
            "qwen-host",
            ProviderKind::OpenAiCompatible,
            Some("http://mock:8000/v1"),
        ),
    ] {
        let name = ProviderName::parse(provider).unwrap();
        let new = NewProvider {
            // `mock` doesn't resolve.
            allow_private_network: base_url.is_some(),
            ..NewProvider::keyed(name, kind, base_url.map(Into::into), "k")
        };
        store
            .create_provider(&secret_box, new, &AuditContext::system())
            .await
            .unwrap();
    }
    for (model, provider, prices) in [
        ("claude-priced", "anthropic", Some((3, 15))),
        ("gpt-priced", "openai", Some((3, 15))),
        ("claude-fable-5", "anthropic", None),
        ("claude-newest", "anthropic", None),
        ("qwen3", "qwen-host", Some((1, 2))),
    ] {
        let usd = |n: i64| MicroUsd(n * 1_000_000);
        store
            .create_model(
                NewModel {
                    name: ModelName::parse(model).unwrap(),
                    provider: ProviderName::parse(provider).unwrap(),
                    input_price: prices.map(|(input, _)| usd(input)),
                    output_price: prices.map(|(_, output)| usd(output)),
                    cache_read_price: None,
                    cache_write_price: None,
                },
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    let spec = EnvironmentSpec {
        description: String::new(),
        notice: String::new(),
        access_groups: vec!["github/eng".into(), "bots".into()],
        models: Vec::new(),
        owner: None,
        ..EnvironmentSpec::new(EnvName::parse("data-team").unwrap())
    };
    let env = store
        .upsert_environment(
            spec,
            sekisho_testkit::people::person(&store, "admin@example.com", &["eng"]).await,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .spec
        .name;
    let (key, token) = store
        .create_key(
            &env,
            sekisho_testkit::people::person(&store, "alice@example.com", &["eng"]).await,
            "ci",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let mut budgets = Vec::new();
    for (name, scope) in [
        ("team", BudgetScope::Environment(env.clone())),
        ("ci-key", BudgetScope::Key(key.id.clone())),
        (
            "alice",
            BudgetScope::Person {
                person: key.owner,
                environment: None,
            },
        ),
    ] {
        let budget = NewBudget {
            name: name.into(),
            scope,
            limit: MicroUsd::from_usd_str("1").unwrap(),
            window: BudgetWindow {
                kind: WindowKind::Month,
                calendar: true,
            },
        };
        budgets.push(
            store
                .create_budget(budget, &AuditContext::system())
                .await
                .unwrap(),
        );
    }

    let cache = AuthCache::load(
        &store,
        "https://sekisho.test".into(),
        "https://sekisho.test".into(),
    )
    .await
    .unwrap();
    cache.spawn_refresh(store.clone());
    let clock = Arc::new(Mutex::new(NOW));
    let Replica {
        rls,
        tallies,
        drain,
    } = charger(
        &store,
        &cache,
        &clock,
        tally_wait,
        Fallbacks::new(FALLBACK, 100),
    )
    .await;
    Rig {
        rls,
        store,
        token,
        person: key.owner.to_string(),
        key: key.id,
        budgets,
        tallies,
        drain,
        clock,
        cache,
    }
}

/// Whom a call charges: the `key` entry (`none` for a session) and the
/// `person` entry, from Sekisho's extAuthz answer.
type Who<'a> = (&'a str, &'a str);

/// The install's charge secret, as the rendered descriptors carry it.
const CHARGE_SECRET: &str = "test-charge-secret";

/// One call as agentgateway sends it when a request on a Sekisho route
/// ends: a descriptor per measure it could evaluate, each with the route's
/// environment, the key id Sekisho's extAuthz hook verified
/// (`extauthz.key`), the charge secret, the requested model and the stream
/// hook's request ID.
fn req(payer: Who, model: &str, request: &str, measures: &[(&str, u64)]) -> RateLimitRequest {
    let descriptor = |measure: &str, count: u64| RateLimitDescriptor {
        entries: [
            ("env", "data-team"),
            ("key", payer.0),
            ("secret", CHARGE_SECRET),
            ("model", model),
            ("request", request),
            ("measure", measure),
            ("person", payer.1),
        ]
        .into_iter()
        .map(|(key, value)| Entry {
            key: key.into(),
            value: value.into(),
        })
        .collect(),
        hits_addend: Some(count),
        ..Default::default()
    };
    RateLimitRequest {
        domain: "sekisho".into(),
        descriptors: measures
            .iter()
            .map(|&(measure, count)| descriptor(measure, count))
            .collect(),
        hits_addend: 0,
    }
}

/// A finished request on a model without an admin price, which is charged
/// agentgateway's catalog cost.
fn catalog(payer: Who, cost: u64) -> RateLimitRequest {
    req(
        payer,
        "claude-fable-5",
        "",
        &[("input", 1_000), ("output", 10), ("catalog", cost)],
    )
}

/// Changes every descriptor of `request`.
fn each(
    mut request: RateLimitRequest,
    change: impl Fn(&mut RateLimitDescriptor),
) -> RateLimitRequest {
    request.descriptors.iter_mut().for_each(change);
    request
}

/// agentgateway's request-side call: every costed measure 0, and the prompt
/// count on the descriptor without a cost.
fn start(payer: Who, model: &str, request: &str, prompt: u64) -> RateLimitRequest {
    req(
        payer,
        model,
        request,
        &[
            ("input", 0),
            ("cache_read", 0),
            ("cache_write", 0),
            ("output", 0),
            ("catalog", 0),
            ("prompt", prompt),
        ],
    )
}

/// A tally as the stream hook leaves it: status and answer tokens, not yet
/// finished.
fn tally(rig: &Rig, status: u16, answer_o200k: u64) -> String {
    let id = rig.tallies.open();
    rig.tallies.set_status(&id, status);
    rig.tallies.add(&id, answer_o200k);
    id
}

async fn spent(rig: &Rig) -> Vec<MicroUsd> {
    let now = NOW;
    let statuses = rig.store.status(&rig.budgets, now).await.unwrap();
    statuses.into_iter().map(|s| s.spent).collect()
}

/// Spend is recorded on its own task, after the answer: waits until the
/// three budgets read `want` each.
async fn spent_becomes(rig: &Rig, want: MicroUsd) {
    let start = tokio::time::Instant::now();
    loop {
        let now = spent(rig).await;
        if now == [want; 3] {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "spent {now:?}, expected {want:?} each"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The spend once a charge that should change nothing has had time to run:
/// well past the rig's 300 ms grace after a stream ends, so an estimate the
/// code wrongly charges is seen.
async fn settled(rig: &Rig) -> Vec<MicroUsd> {
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    spent(rig).await
}

/// A finished request without an admin price: agentgateway's catalog cost.
#[tokio::test]
async fn charge_records_exact_cost() {
    let mut rig = rig().await;
    let (store, budgets, now) = (&rig.store, rig.budgets.clone(), NOW);
    let resp = rig
        .rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4500))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.overall_code, Code::Ok as i32);
    // Every applicable budget is charged: environment, key and person.
    spent_becomes(&rig, MicroUsd(4500)).await;
    assert_eq!(
        store.status(&budgets, now).await.unwrap()[0].spent,
        MicroUsd(4500)
    );
    rig.rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 500))
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(5000)).await;
}

#[tokio::test]
async fn precheck_with_zero_cost_charges_nothing() {
    let mut rig = rig().await;
    let resp = rig
        .rls
        .should_rate_limit(req(
            (rig.key.as_str(), rig.person.as_str()),
            "gpt-priced",
            "",
            &[
                ("input", 0),
                ("cache_read", 0),
                ("cache_write", 0),
                ("output", 0),
                ("catalog", 0),
            ],
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.overall_code, Code::Ok as i32);
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

#[tokio::test]
async fn request_level_hits_addend_is_the_fallback() {
    let mut rig = rig().await;
    let mut request = each(catalog((rig.key.as_str(), rig.person.as_str()), 0), |d| {
        d.hits_addend = None
    });
    request.hits_addend = 1234;
    rig.rls.should_rate_limit(request).await.unwrap();
    spent_becomes(&rig, MicroUsd(1234)).await;
}

#[tokio::test]
async fn always_ok_but_charges_only_known_keys() {
    let mut rig = rig().await;
    let key = (rig.key.as_str(), rig.person.as_str());
    let mut odd = vec![
        catalog(("garbage", key.1), 4500),
        each(catalog(key, 4500), |d| d.entries.retain(|e| e.key != "key")),
        // Without the charge secret, or with a wrong one: not from our agentgateway.
        each(catalog(key, 4500), |d| {
            d.entries.retain(|e| e.key != "secret")
        }),
        each(catalog(key, 4500), |d| {
            d.entries[2].value = "guessed-secret".into()
        }),
        // One descriptor without it voids the whole call.
        {
            let mut request = catalog(key, 4500);
            request.descriptors[2].entries[2].value = "guessed-secret".into();
            request
        },
        // Plan 1's descriptor shape: a bearer token is not accepted as a key id.
        each(catalog(key, 4500), |d| {
            d.entries[1] = Entry {
                key: "credential".into(),
                value: format!("Bearer {}", rig.token),
            }
        }),
    ];
    odd.push(RateLimitRequest {
        domain: "sekisho".into(),
        descriptors: vec![],
        hits_addend: 4500,
    });
    for request in odd {
        let resp = rig
            .rls
            .should_rate_limit(request)
            .await
            .unwrap()
            .into_inner();
        assert_eq!(resp.overall_code, Code::Ok as i32);
    }
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

#[tokio::test]
async fn a_revoked_key_is_still_charged_for_its_last_request() {
    let mut rig = rig().await;
    rig.store
        .revoke_key(&rig.key, &AuditContext::system())
        .await
        .unwrap();
    rig.rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4500))
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(4500)).await;
}

/// A brief database failure while charging must not lose the spend: the
/// charge is tried again. Here the spend table is missing for 50 ms.
#[tokio::test]
async fn a_brief_database_failure_does_not_lose_spend() {
    let mut rig = rig().await;
    sqlx::query("alter table spend rename to spend_away")
        .execute(rig.store.pool())
        .await
        .unwrap();
    let pool = rig.store.pool().clone();
    let restore = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        sqlx::query("alter table spend_away rename to spend")
            .execute(&pool)
            .await
            .unwrap();
    });
    let resp = rig
        .rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4500))
        .await
        .unwrap()
        .into_inner();
    restore.await.unwrap();
    assert_eq!(resp.overall_code, Code::Ok as i32);
    spent_becomes(&rig, MicroUsd(4500)).await;
    assert_eq!(recorded(&rig, 1).await.len(), 1);
}

/// The record and every budget commit together, so a retry after one budget
/// fails must not charge the others again. A trigger fails the first write to
/// the budget with the highest id, which the store charges last.
#[tokio::test]
async fn a_retry_never_charges_a_budget_twice() {
    let mut rig = rig().await;
    let last = rig.budgets.iter().map(|b| b.id).max().unwrap();
    for sql in [
        "create sequence spend_failures".to_owned(),
        format!(
            "create function fail_once() returns trigger language plpgsql as $$ begin              if new.budget_id = '{last}' and nextval('spend_failures') = 1 then              raise exception 'injected failure'; end if; return new; end $$"
        ),
        "create trigger fail_once before insert or update on spend          for each row execute function fail_once()"
            .to_owned(),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(rig.store.pool())
            .await
            .unwrap();
    }
    rig.rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4500))
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(4500)).await;
    // The retries are over within a second; none charged a budget twice.
    assert_eq!(
        {
            tokio::time::sleep(Duration::from_secs(1)).await;
            spent(&rig).await
        },
        [MicroUsd(4500); 3]
    );
}

/// agentgateway gives this call 10 s, then drops it (and the work it was
/// waiting for), so the answer must not wait for the database: spend is
/// recorded on its own task, after the answer. Here a lock on `spend` holds
/// every charge until the test releases it.
#[tokio::test]
async fn the_answer_never_waits_for_the_database() {
    let mut rig = rig().await;
    let mut held = rig.store.pool().begin().await.unwrap();
    sqlx::query("lock table spend in access exclusive mode")
        .execute(&mut *held)
        .await
        .unwrap();
    let answer = tokio::time::timeout(
        Duration::from_secs(2),
        rig.rls
            .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4500)),
    )
    .await
    .expect("an answer while the database is held")
    .unwrap()
    .into_inner();
    assert_eq!(answer.overall_code, Code::Ok as i32);
    held.rollback().await.unwrap();
    spent_becomes(&rig, MicroUsd(4500)).await;
}

#[tokio::test]
async fn store_failure_still_answers_ok() {
    let mut rig = rig().await;
    rig.store.pool().close().await;
    let resp = rig
        .rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4500))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(resp.overall_code, Code::Ok as i32);
}

#[tokio::test]
async fn a_complete_request_with_an_admin_price_is_priced_by_sekisho() {
    let mut rig = rig().await;
    let measures = [
        ("input", 10_000),
        ("cache_read", 8_000),
        ("cache_write", 1_000),
        ("output", 500),
        ("catalog", 999_999), // agentgateway's own price is ignored
    ];
    rig.rls
        .should_rate_limit(req(
            (rig.key.as_str(), rig.person.as_str()),
            "claude-priced",
            "",
            &measures,
        ))
        .await
        .unwrap();
    // 1,000 uncached × 3 + 8,000 × 0.3 + 1,000 × 3.75 + 500 × 15 USD per
    // million (Anthropic's cache ratios).
    spent_becomes(&rig, MicroUsd(16_650)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(16_650); 3]);
}

/// An open-weight host's cache reads cost its input price unless the admin
/// sets one: hosts rarely discount them, and a budget must not undercount.
#[tokio::test]
async fn an_open_weight_models_cache_reads_cost_its_input_price() {
    let mut rig = rig().await;
    rig.rls
        .should_rate_limit(req(
            (rig.key.as_str(), rig.person.as_str()),
            "qwen3",
            "",
            &[("input", 1_000), ("cache_read", 600), ("output", 10)],
        ))
        .await
        .unwrap();
    // (400 uncached + 600 cached) × 1 + 10 × 2 USD per million.
    spent_becomes(&rig, MicroUsd(1_020)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(1_020); 3]);
}

#[tokio::test]
async fn a_complete_request_without_an_admin_price_is_charged_the_catalog_cost() {
    let mut rig = rig().await;
    rig.rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4_500))
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(4_500)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(4_500); 3]);
}

#[tokio::test]
async fn an_unpriced_request_is_not_charged() {
    let mut rig = rig().await;
    let key = (rig.key.as_str(), rig.person.as_str());
    // Finished, with neither an admin price nor a catalog cost.
    for model in ["claude-fable-5", "not-a-sekisho-model"] {
        rig.rls
            .should_rate_limit(req(key, model, "", &[("input", 1_000), ("output", 10)]))
            .await
            .unwrap();
    }
    // Ended early on a model with no price anywhere.
    let id = tally(&rig, 200, 10);
    rig.rls
        .should_rate_limit(start(key, "not-a-sekisho-model", &id, 1_000))
        .await
        .unwrap();
    rig.tallies.finish(&id);
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

/// agentgateway reports only the start of a stream that ends early: Sekisho
/// estimates it once the stream hook's tally ends and no report followed.
#[tokio::test]
async fn a_stream_that_ends_early_is_charged_an_estimate() {
    let mut rig = rig().await;
    let id = tally(&rig, 200, 40);
    rig.rls
        .should_rate_limit(start(
            (rig.key.as_str(), rig.person.as_str()),
            "gpt-priced",
            &id,
            1_000,
        ))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        spent(&rig).await,
        [MicroUsd(0); 3],
        "waits for the stream's end"
    );
    rig.tallies.finish(&id);
    // 1,000 × 3 + 40 × 15 USD per million.
    spent_becomes(&rig, MicroUsd(3_600)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(3_600); 3]);
}

/// When `sekisho serve` stops (D189), it waits for the spend still being
/// recorded: a stream ended at shutdown is charged its estimate before the
/// drain returns, not lost with the process.
#[tokio::test]
async fn the_drain_waits_for_an_estimate() {
    let mut rig = rig().await;
    let id = tally(&rig, 200, 40);
    rig.rls
        .should_rate_limit(start(
            (rig.key.as_str(), rig.person.as_str()),
            "gpt-priced",
            &id,
            1_000,
        ))
        .await
        .unwrap();
    rig.tallies.finish(&id); // the stream was ended
    let drained = rig.drain.run(Duration::ZERO, Duration::from_secs(5)).await;
    assert_eq!(drained.charges_left, 0);
    assert_eq!(
        spent(&rig).await,
        [MicroUsd(3_600); 3],
        "charged before the drain returned"
    );
}

/// The wait for charges is bounded too: a watch for a stream this Sekisho
/// never sees end doesn't hold the shutdown.
#[tokio::test]
async fn the_drain_stops_waiting_for_charges_after_its_bound() {
    let mut rig = rig().await;
    let id = tally(&rig, 200, 40); // never finished
    rig.rls
        .should_rate_limit(start(
            (rig.key.as_str(), rig.person.as_str()),
            "gpt-priced",
            &id,
            1_000,
        ))
        .await
        .unwrap();
    let started = tokio::time::Instant::now();
    let drained = rig
        .drain
        .run(Duration::ZERO, Duration::from_millis(300))
        .await;
    assert_eq!(drained.charges_left, 1);
    assert!(started.elapsed() < Duration::from_secs(1));
}

/// A stream that ends early on `model`, with a 1,000-token prompt and
/// `answer_o200k` tokens tallied. Returns its request ID.
async fn ended_early(rig: &mut Rig, model: &str, status: u16, answer_o200k: u64) -> String {
    let id = tally(rig, status, answer_o200k);
    rig.rls
        .should_rate_limit(start(
            (rig.key.as_str(), rig.person.as_str()),
            model,
            &id,
            1_000,
        ))
        .await
        .unwrap();
    rig.tallies.finish(&id);
    id
}

#[tokio::test]
async fn a_claude_estimate_scales_the_answer() {
    let mut rig = rig().await;
    ended_early(&mut rig, "claude-priced", 200, 100).await;
    // 1,000 × 3 + 130 × 15: a Claude model without a version counts 1.3
    // times o200k.
    spent_becomes(&rig, MicroUsd(4_950)).await;
}

#[tokio::test]
async fn an_estimate_without_an_admin_price_uses_the_catalog_copy() {
    let mut rig = rig().await;
    ended_early(&mut rig, "claude-fable-5", 200, 10).await;
    // 1,000 × 10 + 16 × 50 at the catalog's prices: Claude 5 counts 1.6
    // times o200k.
    spent_becomes(&rig, MicroUsd(10_800)).await;
}

#[tokio::test]
async fn a_stream_cut_before_any_text_is_charged_its_prompt() {
    let mut rig = rig().await;
    ended_early(&mut rig, "gpt-priced", 200, 0).await;
    spent_becomes(&rig, MicroUsd(3_000)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(3_000); 3]);
}

#[tokio::test]
async fn an_error_answer_is_not_charged() {
    let mut rig = rig().await;
    for status in [429, 500] {
        ended_early(&mut rig, "gpt-priced", status, 5).await;
    }
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

/// A response-side call without the output count and without a request ID
/// charges the prompt at once: no other Sekisho can know the request.
#[tokio::test]
async fn a_report_without_a_request_id_charges_the_prompt_at_once() {
    let mut rig = rig().await;
    let key = (rig.key.as_str(), rig.person.as_str());
    rig.rls
        .should_rate_limit(req(key, "gpt-priced", "", &[("input", 1_000)]))
        .await
        .unwrap();
    // Before a kept report would be.
    assert_eq!(settled(&rig).await, [MicroUsd(3_000); 3]);
}

/// The ID of a request whose stream hook ran in no Sekisho the tests know.
const NOWHERE: &str = "0123456789abcdef0123456789abcdef";

/// One replica has the request's tally and start, the other gets its report,
/// which has no usage or not all of it. The one with the tally charges its
/// estimate; the other's report neither takes the request's ID first nor is
/// charged on top later.
#[tokio::test]
async fn an_incomplete_report_leaves_the_charge_to_the_replica_with_the_tally() {
    // What agentgateway sends of a buffered answer without usage, of a
    // stream that ended with the prompt's counts alone, and of a buffered
    // answer with those.
    for measures in [
        &[("prompt", 0), ("status", 200)][..],
        &[("input", 1_000), ("cache_read", 0)],
        &[("input", 1_000), ("status", 200)],
    ] {
        let mut rig = rig().await;
        let payer = (rig.key.clone(), rig.person.clone());
        let payer = (payer.0.as_str(), payer.1.as_str());
        let mut other = rig.replica(Fallbacks::new(FALLBACK, 100)).await;
        let id = tally(&rig, 200, 40);
        rig.rls
            .should_rate_limit(start(payer, "gpt-priced", &id, 1_000))
            .await
            .unwrap();
        // Before the client has the whole answer, as for a buffered one.
        other
            .rls
            .should_rate_limit(req(payer, "gpt-priced", &id, measures))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        rig.tallies.finish(&id);
        // 1,000 x 3 + 40 x 15.
        spent_becomes(&rig, MicroUsd(3_600)).await;
        // Past the time the other keeps its report.
        tokio::time::sleep(FALLBACK).await;
        assert_eq!(settled(&rig).await, [MicroUsd(3_600); 3], "{measures:?}");
        let rows = recorded(&rig, 1).await;
        assert_eq!(rows.len(), 1, "{rows:#?}");
        assert_eq!(
            pick(&rows[0], &["input_tokens", "output_tokens", "estimated"]),
            [json!(1_000), json!(40), json!(true)]
        );
    }
}

/// When no replica has the tally (it stopped, or never had it), the kept
/// report is charged, once, however often it came.
#[tokio::test]
async fn a_kept_report_is_charged_when_no_one_has_the_tally() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let mut other = rig.replica(Fallbacks::new(FALLBACK, 100)).await;
    let report = req(
        payer,
        "gpt-priced",
        NOWHERE,
        &[("input", 1_000), ("status", 200)],
    );
    for rls in [&mut rig.rls, &mut other.rls] {
        rls.should_rate_limit(report.clone()).await.unwrap();
    }
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3], "kept at first");
    spent_becomes(&rig, MicroUsd(3_000)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(3_000); 3]);
    let rows = recorded(&rig, 1).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        pick(&rows[0], &["priced_by", "estimated", "status"]),
        [json!("admin"), json!(true), json!(200)]
    );

    // agentgateway's request-side call for such a request charges nothing.
    rig.rls
        .should_rate_limit(start(payer, "gpt-priced", NOWHERE, 1_000))
        .await
        .unwrap();
    assert_eq!(settled(&rig).await, [MicroUsd(3_000); 3]);
}

/// An answered request nobody knows a count of is a row without a cost: it
/// isn't known to have cost 0.
#[tokio::test]
async fn an_answer_without_any_count_has_no_cost() {
    let mut rig = rig().await;
    let payer = (rig.key.as_str(), rig.person.as_str());
    let measures = [("prompt", 0), ("status", 200)];
    rig.rls
        .should_rate_limit(req(payer, "gpt-priced", NOWHERE, &measures))
        .await
        .unwrap();
    let rows = recorded(&rig, 1).await;
    assert_eq!(
        pick(
            &rows[0],
            &["priced_by", "cost_total", "estimated", "status"]
        ),
        [json!("unpriced"), Value::Null, json!(true), json!(200)]
    );
}

/// An error isn't kept: whichever replica records it says the same.
#[tokio::test]
async fn an_error_report_is_recorded_at_once() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let error = [("input", 1_000), ("status", 503)];
    rig.rls
        .should_rate_limit(req(payer, "gpt-priced", NOWHERE, &error))
        .await
        .unwrap();
    tokio::time::sleep(FALLBACK / 2).await;
    let rows = recorded(&rig, 0).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["status"], 503);
}

/// A stop charges the reports still kept that no one else will, at once, and
/// the drain waits for them. The others are left to the replicas that have
/// their tallies.
#[tokio::test]
async fn a_stop_charges_the_reports_still_kept() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let hour = Duration::from_secs(60 * 60);
    let mut stopping = rig.replica(Fallbacks::new(hour, 100)).await;
    let id = tally(&rig, 200, 40);
    rig.rls
        .should_rate_limit(start(payer, "gpt-priced", &id, 1_000))
        .await
        .unwrap();
    for request in [id.as_str(), NOWHERE] {
        stopping
            .rls
            .should_rate_limit(req(payer, "gpt-priced", request, &[("input", 1_000)]))
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.tallies.finish(&id);
    let begun = tokio::time::Instant::now();
    let limit = Duration::from_secs(5);
    let drained = stopping.drain.run(Duration::ZERO, limit).await;
    assert_eq!(drained.charges_left, 0);
    assert!(begun.elapsed() < Duration::from_secs(1), "{begun:?}");
    // The kept report's prompt, and the other replica's estimate of 3,600.
    spent_becomes(&rig, MicroUsd(6_600)).await;
    assert_eq!(recorded(&rig, 2).await.len(), 2);

    // What still comes once that time is over is charged at once.
    let late = "abcdef0123456789abcdef0123456789";
    stopping
        .rls
        .should_rate_limit(req(payer, "gpt-priced", late, &[("input", 1_000)]))
        .await
        .unwrap();
    let drained = stopping
        .drain
        .run(Duration::ZERO, Duration::from_millis(250))
        .await;
    assert_eq!(drained.charges_left, 0);
    assert_eq!(spent(&rig).await, [MicroUsd(9_600); 3]);
}

/// A last look that fails is taken again: the database being away for a
/// moment doesn't mean the other replica is gone.
#[tokio::test]
async fn a_failed_last_look_is_taken_again() {
    let rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let hour = Duration::from_secs(60 * 60);
    let mut stopping = rig.replica(Fallbacks::new(hour, 100)).await;
    let id = rig.tallies.open();
    stopping
        .rls
        .should_rate_limit(req(payer, "gpt-priced", &id, &[("input", 1_000)]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let rename = async |from: &str, to: &str| {
        let sql = format!("alter table {from} rename to {to}");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(rig.store.pool())
            .await
            .unwrap();
    };
    rename("replicas", "replicas_away").await;
    let (drained, ()) = tokio::join!(
        stopping.drain.run(Duration::ZERO, Duration::from_secs(5)),
        async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            rename("replicas_away", "replicas").await;
        }
    );
    assert_eq!(drained.charges_left, 0);
    // Left to the replica that relays the answer, which still runs.
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
    assert!(recorded(&rig, 0).await.is_empty());
}

/// An answer can stream for hours, with a host's first running count reported
/// long before: while its replica runs, the report is kept. Only a gateway
/// with an older config, which doesn't have the stream hook told whom to
/// charge, leaves a replica that runs with nothing to record.
#[tokio::test]
async fn a_report_is_kept_as_long_as_its_replica_may_charge_it() {
    let rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let mut other = rig.replica(Fallbacks::new(FALLBACK, 100)).await;
    let (streaming, older) = (rig.tallies.open(), rig.tallies.open());
    let running = [("input", 1_000), ("output", 1), ("finished", 0)];
    let no_usage = [("prompt", 0), ("status", 200)];
    let pass = async |time| {
        tokio::time::pause();
        tokio::time::advance(time).await;
        tokio::time::resume();
        // Two looks.
        tokio::time::sleep(FALLBACK * 2 + Duration::from_millis(500)).await;
    };
    for (request, measures) in [(&streaming, &running[..]), (&older, &no_usage[..])] {
        other
            .rls
            .should_rate_limit(req(payer, "gpt-priced", request, measures))
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let hour = Duration::from_secs(60 * 60);
    pass(hour + hour / 6).await;
    let rows = recorded(&rig, 1).await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0]["request_id"], json!(older));
    // Not for ever: that replica may have failed to write it.
    pass(24 * hour).await;
    let rows = recorded(&rig, 2).await;
    assert_eq!(rows[1]["request_id"], json!(streaming));
    assert_eq!(
        pick(&rows[1], &["output_tokens", "cost_total", "estimated"]),
        [json!(1), json!(3_015), json!(true)]
    );
}

/// Only so many reports are kept: one more is charged at once, unless its
/// replica is there to do it.
#[tokio::test]
async fn a_report_there_is_no_room_for_is_charged_at_once() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let hour = Duration::from_secs(60 * 60);
    let mut full = rig.replica(Fallbacks::new(hour, 1)).await;
    let expected = rig.tallies.open();
    for (request, input) in [
        (NOWHERE, 1_000),
        ("abcdef0123456789abcdef0123456789", 2_000),
        (expected.as_str(), 4_000),
    ] {
        full.rls
            .should_rate_limit(req(payer, "gpt-priced", request, &[("input", input)]))
            .await
            .unwrap();
        // Each call is handled on its own task: keep them in order.
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        settled(&rig).await,
        [MicroUsd(6_000); 3],
        "the second alone"
    );
    rig.rls = full.rls;
}

#[tokio::test]
async fn a_complete_request_drops_its_tally() {
    let mut rig = rig().await;
    let key = (rig.key.as_str(), rig.person.as_str());
    let id = tally(&rig, 200, 999);
    rig.rls
        .should_rate_limit(start(key, "gpt-priced", &id, 1_000))
        .await
        .unwrap();
    rig.rls
        .should_rate_limit(req(
            key,
            "gpt-priced",
            &id,
            &[("input", 1_000), ("output", 10)],
        ))
        .await
        .unwrap();
    // The provider's counts, not the tally: 1,000 × 3 + 10 × 15.
    spent_becomes(&rig, MicroUsd(3_150)).await;
    rig.tallies.finish(&id); // the stream ends after its report
    assert_eq!(rig.tallies.wait(&id, Duration::ZERO).await, None);
    assert_eq!(settled(&rig).await, [MicroUsd(3_150); 3]);
}

#[tokio::test]
async fn a_late_report_is_not_charged_twice() {
    let mut rig = rig().await;
    let id = ended_early(&mut rig, "gpt-priced", 200, 40).await;
    spent_becomes(&rig, MicroUsd(3_600)).await;
    // agentgateway's report arrives after Sekisho estimated the request.
    rig.rls
        .should_rate_limit(req(
            (rig.key.as_str(), rig.person.as_str()),
            "gpt-priced",
            &id,
            &[("input", 1_000), ("output", 40)],
        ))
        .await
        .unwrap();
    assert_eq!(settled(&rig).await, [MicroUsd(3_600); 3]);
}

#[tokio::test]
async fn a_report_without_output_is_estimated_once_the_stream_ends() {
    let mut rig = rig().await;
    let key = (rig.key.as_str(), rig.person.as_str());
    let id = tally(&rig, 200, 40);
    rig.rls
        .should_rate_limit(start(key, "gpt-priced", &id, 900))
        .await
        .unwrap();
    // A response-side call without the output count: agentgateway's input
    // count replaces the prompt count.
    rig.rls
        .should_rate_limit(req(key, "gpt-priced", &id, &[("input", 1_000)]))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        spent(&rig).await,
        [MicroUsd(0); 3],
        "waits for the stream's end"
    );
    rig.tallies.finish(&id);
    // 1,000 × 3 + 40 × 15, once.
    spent_becomes(&rig, MicroUsd(3_600)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(3_600); 3]);
}

/// agentgateway answers with its own error when it can't reach the provider,
/// and ext_proc never sees that answer: no status, nothing reached the
/// client, and the provider billed nothing.
#[tokio::test]
async fn an_answer_that_never_started_is_not_charged() {
    let mut rig = rig().await;
    let id = rig.tallies.open(); // no answer headers
    rig.rls
        .should_rate_limit(start(
            (rig.key.as_str(), rig.person.as_str()),
            "gpt-priced",
            &id,
            1_000,
        ))
        .await
        .unwrap();
    rig.tallies.finish(&id);
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

/// The provider's own usage events in the stream win over agentgateway's
/// prompt count: cached prompts are priced as cached.
#[tokio::test]
async fn an_estimate_uses_the_counts_the_provider_streamed() {
    let mut rig = rig().await;
    let key = (rig.key.as_str(), rig.person.as_str());
    let prompt = Some(PromptTokens {
        input: 100_000,
        cache_read: Some(95_000),
        cache_write: None,
    });
    // Cut before the end: the prompt's counts, and the tallied answer.
    let id = tally(&rig, 200, 40);
    rig.tallies.set_usage(
        &id,
        ProviderUsage {
            prompt,
            ..ProviderUsage::default()
        },
    );
    rig.rls
        .should_rate_limit(start(key, "claude-priced", &id, 100_000))
        .await
        .unwrap();
    rig.tallies.finish(&id);
    // 5,000 × 3 + 95,000 × 0.3 + 52 × 15 (40 tallied, ×1.3 for Claude).
    spent_becomes(&rig, MicroUsd(44_280)).await;
    // The provider's final count got through: it replaces the tally.
    let id = tally(&rig, 200, 40);
    rig.tallies.set_usage(
        &id,
        ProviderUsage {
            prompt,
            output: Some(60),
            ..ProviderUsage::default()
        },
    );
    rig.rls
        .should_rate_limit(start(key, "claude-priced", &id, 100_000))
        .await
        .unwrap();
    rig.tallies.finish(&id);
    // + 5,000 × 3 + 95,000 × 0.3 + 60 × 15.
    spent_becomes(&rig, MicroUsd(44_280 + 44_400)).await;
}

/// A host that sends the usage so far in every chunk: agentgateway reports
/// the first it sees, before the answer has ended. The stream's own last
/// count is the one charged, without waiting for another report.
#[tokio::test]
async fn a_running_count_gives_way_to_the_streams_last() {
    let mut rig = rig_waiting(Duration::from_secs(60)).await;
    let key = (rig.key.clone(), rig.person.clone());
    let key = (key.0.as_str(), key.1.as_str());
    let first = [("input", 1_000), ("output", 1), ("finished", 0)];
    let mut answer = AnswerText::default();
    let chunk = |output: u64, choices: Value| {
        let usage = json!({ "prompt_tokens": 1_000, "completion_tokens": output });
        format!(
            "data: {}\n\n",
            json!({ "choices": choices, "usage": usage })
        )
    };
    let id = tally(&rig, 200, 0);
    for request in [
        start(key, "gpt-priced", &id, 1_000),
        req(key, "gpt-priced", &id, &first),
    ] {
        rig.rls.should_rate_limit(request).await.unwrap();
    }
    for output in 1..=20 {
        let text = json!([{ "delta": { "content": "hello" } }]);
        answer.push(chunk(output, text).as_bytes());
        rig.tallies.set_usage(&id, answer.usage());
    }
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3], "still running");

    // Cut off here, it would be an estimate; it ends as it should.
    assert!(!answer.usage().finished);
    let stop = json!([{ "delta": {}, "finish_reason": "stop" }]);
    answer.push(chunk(20, stop).as_bytes());
    answer.push(chunk(20, json!([])).as_bytes());
    rig.tallies.set_usage(&id, answer.usage());
    rig.tallies.finish(&id);
    spent_becomes(&rig, MicroUsd(3_300)).await;
    let rows = recorded(&rig, 1).await;
    assert_eq!(
        pick(&rows[0], &["output_tokens", "cost_total", "estimated"]),
        [json!(20), json!(3_300), json!(false)]
    );
}

/// agentgateway prices the model that answered, which can be a name of its
/// own: Sekisho's copy of the catalog may not have the one asked for. What
/// agentgateway's report came to is then charged, and never in place of a
/// fuller figure. The record says when it is only part of the cost.
#[tokio::test]
async fn a_report_agentgateway_priced_is_never_free() {
    // What each part of a request with these many answer tokens costs at
    // agentgateway's $10 / $50.
    let report = |output: u64, finished| {
        [
            ("input", 1_000),
            ("output", output),
            ("catalog", 10_000 + 50 * output),
            ("cost_input", 10_000),
            ("cost_output", 50 * output),
            ("finished", finished),
        ]
    };
    for (model, reported, total, output_cost, estimated) in [
        // In our copy of the catalog: the last counts, at its prices.
        ("claude-fable-5", 1, 11_000, 1_000, false),
        // Not in it: what the first chunk came to, a part of the whole.
        ("claude-newest", 1, 10_050, 50, true),
        // Not in it either, but the first count was the last too.
        ("claude-newest", 20, 11_000, 1_000, false),
    ] {
        let mut rig = rig().await;
        let key = (rig.key.clone(), rig.person.clone());
        let key = (key.0.as_str(), key.1.as_str());
        let id = tally(&rig, 200, 20);
        for request in [
            start(key, model, &id, 1_000),
            req(key, model, &id, &report(reported, 0)),
        ] {
            rig.rls.should_rate_limit(request).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let usage = ProviderUsage {
            prompt: Some(PromptTokens {
                input: 1_000,
                ..PromptTokens::default()
            }),
            output: Some(20),
            start_output: None,
            finished: true,
        };
        rig.tallies.set_usage(&id, usage);
        rig.tallies.finish(&id);
        spent_becomes(&rig, MicroUsd(total)).await;
        let rows = recorded(&rig, 1).await;
        assert_eq!(
            pick(
                &rows[0],
                &[
                    "output_tokens",
                    "cost_input",
                    "cost_output",
                    "cost_total",
                    "priced_by",
                    "estimated"
                ]
            ),
            [
                json!(20),
                json!(10_000),
                json!(output_cost),
                json!(total),
                json!("catalog"),
                json!(estimated)
            ],
            "{model}, first reported at {reported}"
        );
    }

    // Kept for a Sekisho that is gone, it costs what it says.
    let mut rig = rig().await;
    let key = (rig.key.clone(), rig.person.clone());
    let key = (key.0.as_str(), key.1.as_str());
    rig.rls
        .should_rate_limit(req(key, "claude-newest", NOWHERE, &report(1, 0)))
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(10_050)).await;
    let rows = recorded(&rig, 1).await;
    assert_eq!(
        pick(&rows[0], &["output_tokens", "priced_by", "estimated"]),
        [json!(1), json!("catalog"), json!(true)]
    );
}

/// A provider that counts 0 output tokens is right only of an answer without
/// text. Of any other the text the tool received is charged, whether or not
/// agentgateway reported the 0 as the answer's last count.
#[tokio::test]
async fn a_final_count_of_0_is_exact_only_without_text() {
    for (relayed, reported, total) in [
        (40, false, 3_600),
        (40, true, 3_600),
        (0, false, 3_000),
        (0, true, 3_000),
    ] {
        let mut rig = rig().await;
        let key = (rig.key.clone(), rig.person.clone());
        let key = (key.0.as_str(), key.1.as_str());
        let id = tally(&rig, 200, relayed);
        rig.rls
            .should_rate_limit(start(key, "gpt-priced", &id, 1_000))
            .await
            .unwrap();
        rig.tallies.set_usage(
            &id,
            ProviderUsage {
                prompt: Some(PromptTokens {
                    input: 1_000,
                    ..PromptTokens::default()
                }),
                output: Some(0),
                start_output: None,
                finished: true,
            },
        );
        if reported {
            let report = [("input", 1_000), ("output", 0), ("finished", 1)];
            rig.rls
                .should_rate_limit(req(key, "gpt-priced", &id, &report))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        rig.tallies.finish(&id);
        spent_becomes(&rig, MicroUsd(total)).await;
        let rows = recorded(&rig, 1).await;
        assert_eq!(
            pick(&rows[0], &["output_tokens", "cost_total", "estimated"]),
            [json!(relayed), json!(total), json!(relayed > 0)],
            "{relayed} relayed, reported: {reported}"
        );
        assert_eq!(settled(&rig).await, [MicroUsd(total); 3]);
    }
}

/// A report that says the answer ended is charged at once, as is one from a
/// gateway whose config doesn't say, and one of a buffered answer, which is
/// always whole.
#[tokio::test]
async fn a_report_of_an_answer_that_ended_is_charged_at_once() {
    let mut rig = rig().await;
    let key = (rig.key.clone(), rig.person.clone());
    let key = (key.0.as_str(), key.1.as_str());
    for (n, last) in [
        &[("finished", 1)][..],
        &[],
        &[("finished", 0), ("status", 200)],
    ]
    .into_iter()
    .enumerate()
    {
        let measures = [&[("input", 1_000), ("output", 20)], last].concat();
        rig.rls
            .should_rate_limit(req(key, "gpt-priced", NOWHERE, &measures))
            .await
            .unwrap();
        if n == 0 {
            spent_becomes(&rig, MicroUsd(3_300)).await;
        }
        let id = tally(&rig, 200, 0); // never finishes
        rig.rls
            .should_rate_limit(req(key, "gpt-priced", &id, &measures))
            .await
            .unwrap();
        spent_becomes(&rig, MicroUsd(3_300 * (n as i64 + 2))).await;
    }
}

/// A Claude stream the provider ends with an error before `message_delta`:
/// agentgateway reports `message_start`'s output count (1) as the output.
/// That report is estimated instead, from the answer the client got.
#[tokio::test]
async fn a_report_of_the_streams_start_count_is_estimated() {
    let mut rig = rig().await;
    let key = (rig.key.as_str(), rig.person.as_str());
    let id = tally(&rig, 200, 15);
    rig.tallies.set_usage(
        &id,
        ProviderUsage {
            prompt: Some(PromptTokens {
                input: 1_000,
                ..PromptTokens::default()
            }),
            start_output: Some(1),
            ..ProviderUsage::default()
        },
    );
    rig.rls
        .should_rate_limit(start(key, "claude-priced", &id, 8))
        .await
        .unwrap();
    rig.rls
        .should_rate_limit(req(
            key,
            "claude-priced",
            &id,
            &[("input", 1_000), ("output", 1)],
        ))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        spent(&rig).await,
        [MicroUsd(0); 3],
        "waits for the stream's end"
    );
    rig.tallies.finish(&id);
    // 1,000 × 3 + 20 × 15 (15 tallied, ×1.3 for Claude), once.
    spent_becomes(&rig, MicroUsd(3_300)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(3_300); 3]);
}

#[tokio::test]
async fn a_session_is_charged_to_its_person() {
    let mut rig = rig().await;
    rig.rls
        .should_rate_limit(catalog(("none", rig.person.as_str()), 4500))
        .await
        .unwrap();
    // The environment's and the person's budgets; no key's.
    let want = [MicroUsd(4500), MicroUsd(0), MicroUsd(4500)];
    let start = tokio::time::Instant::now();
    while spent(&rig).await != want {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            spent(&rig).await
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(settled(&rig).await, want);
}

#[tokio::test]
async fn a_key_is_charged_to_its_key_and_owner() {
    let mut rig = rig().await;
    rig.rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4500))
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(4500)).await;
    assert_eq!(settled(&rig).await, [MicroUsd(4500); 3]);
}

#[tokio::test]
async fn a_call_without_a_person_charges_nothing() {
    let mut rig = rig().await;
    let key = rig.key.as_str();
    for request in [
        catalog((key, "not-a-user-id"), 4500),
        catalog((key, ""), 4500),
        each(catalog((key, rig.person.as_str()), 4500), |d| {
            d.entries.retain(|e| e.key != "person")
        }),
        catalog(("none", "not-a-user-id"), 4500),
    ] {
        let resp = rig
            .rls
            .should_rate_limit(request)
            .await
            .unwrap()
            .into_inner();
        assert_eq!(resp.overall_code, Code::Ok as i32);
    }
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

/// The rows of `model_calls` once there are `count` or more, oldest first.
async fn recorded(rig: &Rig, count: usize) -> Vec<Value> {
    let start = tokio::time::Instant::now();
    loop {
        let rows: Vec<Value> =
            sqlx::query_scalar("select to_jsonb(c) from model_calls c order by recorded_at, id")
                .fetch_all(rig.store.pool())
                .await
                .unwrap();
        if rows.len() >= count {
            return rows;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{} rows, expected {count}",
            rows.len()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The values of `row` under `columns`, to compare in one go.
fn pick(row: &Value, columns: &[&str]) -> Vec<Value> {
    columns.iter().map(|c| row[*c].clone()).collect()
}

const TOKENS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
];

const COSTS: [&str; 5] = [
    "cost_input",
    "cost_output",
    "cost_cache_read",
    "cost_cache_write",
    "cost_total",
];

/// `request` with entries only the record of the call reads, as the rendered
/// descriptors carry them.
fn with(request: RateLimitRequest, entries: &[(&str, &str)]) -> RateLimitRequest {
    each(request, |d| {
        d.entries.extend(entries.iter().map(|&(key, value)| Entry {
            key: key.into(),
            value: value.into(),
        }))
    })
}

/// A complete streamed answer: status 200 seen by the stream hook, the
/// request's start, and its report with `measures`.
async fn complete(rig: &mut Rig, payer: Who<'_>, model: &str, measures: &[(&str, u64)]) -> String {
    let id = tally(rig, 200, 0);
    for request in [
        start(payer, model, &id, 1_000),
        req(payer, model, &id, measures),
    ] {
        rig.rls.should_rate_limit(request).await.unwrap();
        // Each call is handled on its own task: keep them in order.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    id
}

/// A call is one row with who made it, from where, what it used and what
/// each part cost (D364).
#[tokio::test]
async fn a_call_is_recorded_with_what_the_hook_read() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let id = tally(&rig, 200, 0);
    let entries = [
        ("tool", "claude-code"),
        ("tool_version", "2.1.341"),
        ("session", "s-1"),
        ("user_agent", "claude-cli/2.1.341 (external, cli)"),
        ("trace_id", "0af7651916cd43dd8448eb211c80319c"),
        ("on_behalf_of", ""),
    ];
    let measures = [
        ("input", 10_000),
        ("cache_read", 8_000),
        ("cache_write", 1_000),
        ("output", 500),
    ];
    rig.rls
        .should_rate_limit(with(req(payer, "claude-priced", &id, &measures), &entries))
        .await
        .unwrap();
    let rows = recorded(&rig, 1).await;
    let env = EnvName::parse("data-team").unwrap();
    let env = rig.store.get_environment(&env).await.unwrap();
    assert_eq!(
        pick(
            &rows[0],
            &[
                "request_id",
                "actor_kind",
                "actor_id",
                "actor_name",
                "on_behalf_of_id",
                "key_id",
                "environment_id",
                "environment_name",
                "provider",
                "model",
                "priced_by",
                "estimated",
                "status",
                "tool_name",
                "tool_version",
                "tool_session",
                "user_agent",
                "trace_id",
            ]
        ),
        [
            json!(id),
            json!("person"),
            json!(rig.person),
            json!("alice@example.com"),
            Value::Null,
            json!(rig.key.as_str()),
            json!(env.id),
            json!("data-team"),
            json!("anthropic"),
            json!("claude-priced"),
            json!("admin"),
            json!(false),
            json!(200),
            json!("claude-code"),
            json!("2.1.341"),
            json!("s-1"),
            json!("claude-cli/2.1.341 (external, cli)"),
            json!("0af7651916cd43dd8448eb211c80319c"),
        ]
    );
    // The prompt without its cache reads and writes; Claude's cache prices
    // are 0.1 and 1.25 times its input price.
    assert_eq!(pick(&rows[0], &TOKENS), [1_000, 500, 8_000, 1_000]);
    assert_eq!(pick(&rows[0], &COSTS), [3_000, 7_500, 2_400, 3_750, 16_650]);
    spent_becomes(&rig, MicroUsd(16_650)).await;
}

/// What only the record needs can't lose a charge: entries that are missing
/// (a gateway that still runs an older config), empty or not what the hook
/// writes are left out.
#[tokio::test]
async fn a_call_without_attribution_is_still_charged() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let report = req(payer, "gpt-priced", "", &[("input", 1_000), ("output", 0)]);
    let long = "x".repeat(5_000);
    let odd = [
        ("tool", "Not A Tool"),
        ("tool_version", "\n"),
        ("session", long.as_str()),
        ("user_agent", "tab\there"),
        ("trace_id", "é"),
        ("on_behalf_of", "nobody"),
    ];
    let empty = odd.map(|(key, _)| (key, ""));
    for request in [
        report.clone(),
        with(report.clone(), &empty),
        with(report, &odd),
    ] {
        rig.rls.should_rate_limit(request).await.unwrap();
    }
    spent_becomes(&rig, MicroUsd(9_000)).await;
    let rows = recorded(&rig, 3).await;
    for row in &rows {
        assert_eq!(
            pick(
                row,
                &[
                    "tool_name",
                    "tool_version",
                    "tool_session",
                    "user_agent",
                    "trace_id",
                    "on_behalf_of_id"
                ]
            ),
            [
                json!("unknown"),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null
            ]
        );
    }
    // Without the stream hook's ID each request gets one of its own.
    let ids: std::collections::HashSet<&str> = rows
        .iter()
        .map(|row| row["request_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().all(|id| id.len() == 32), "{ids:?}");
}

/// agentgateway repeats a report (a retry of its own): the request is
/// charged once, whatever figures the second carries.
#[tokio::test]
async fn a_repeated_report_is_charged_once() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let measures = [("input", 1_000), ("output", 10)];
    let id = complete(&mut rig, payer, "gpt-priced", &measures).await;
    spent_becomes(&rig, MicroUsd(3_150)).await;
    for output in [10, 5_000] {
        rig.rls
            .should_rate_limit(req(
                payer,
                "gpt-priced",
                &id,
                &[("input", 1_000), ("output", output)],
            ))
            .await
            .unwrap();
    }
    assert_eq!(settled(&rig).await, [MicroUsd(3_150); 3]);
    assert_eq!(recorded(&rig, 1).await.len(), 1);
}

#[tokio::test]
async fn an_estimate_then_a_late_report_is_one_charge() {
    let mut rig = rig().await;
    let id = ended_early(&mut rig, "gpt-priced", 200, 40).await;
    spent_becomes(&rig, MicroUsd(3_600)).await;
    rig.rls
        .should_rate_limit(req(
            (rig.key.as_str(), rig.person.as_str()),
            "gpt-priced",
            &id,
            &[("input", 1_000), ("output", 45)],
        ))
        .await
        .unwrap();
    assert_eq!(settled(&rig).await, [MicroUsd(3_600); 3]);
    let rows = recorded(&rig, 1).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        pick(
            &rows[0],
            &["request_id", "estimated", "priced_by", "status"]
        ),
        [json!(id), json!(true), json!("admin"), json!(200)]
    );
    // Sekisho counted the prompt itself, so nothing is known of its cache.
    assert_eq!(
        pick(&rows[0], &TOKENS),
        [json!(1_000), json!(40), Value::Null, Value::Null]
    );
    assert_eq!(
        pick(&rows[0], &COSTS),
        [
            json!(3_000),
            json!(600),
            Value::Null,
            Value::Null,
            json!(3_600)
        ]
    );
}

/// A cache count the provider doesn't give is no figure; one of 0 is 0.
#[tokio::test]
async fn cache_counts_are_null_when_the_provider_gives_none() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let measures = [("input", 1_000), ("cache_read", 0), ("output", 10)];
    complete(&mut rig, payer, "gpt-priced", &measures).await;
    let rows = recorded(&rig, 1).await;
    assert_eq!(
        pick(&rows[0], &TOKENS),
        [json!(1_000), json!(10), json!(0), Value::Null]
    );
    assert_eq!(
        pick(&rows[0], &COSTS),
        [
            json!(3_000),
            json!(150),
            json!(0),
            Value::Null,
            json!(3_150)
        ]
    );
}

/// The same for an estimate from the provider's own usage events, read by
/// the stream hook: OpenAI has no count of cache writes.
#[tokio::test]
async fn an_estimates_cache_counts_are_the_streams() {
    let mut rig = rig().await;
    let mut answer = AnswerText::default();
    answer.push(
        concat!(
            r#"data: {"choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":10,"#,
            r#""prompt_tokens_details":{"cached_tokens":400}}}"#,
            "\n\n"
        )
        .as_bytes(),
    );
    let id = tally(&rig, 200, 40);
    rig.tallies.set_usage(&id, answer.usage());
    let payer = (rig.key.as_str(), rig.person.as_str());
    rig.rls
        .should_rate_limit(start(payer, "gpt-priced", &id, 900))
        .await
        .unwrap();
    rig.tallies.finish(&id);
    let rows = recorded(&rig, 1).await;
    assert_eq!(
        pick(&rows[0], &TOKENS),
        [json!(600), json!(10), json!(400), Value::Null]
    );
}

/// A model without an admin price: the total is agentgateway's figure, and
/// the parts are its own too.
#[tokio::test]
async fn a_catalog_price_has_agentgateways_parts() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let counts = [
        ("input", 1_000),
        ("cache_read", 600),
        ("cache_write", 0),
        ("output", 10),
        ("catalog", 5_101),
    ];
    let mut measures = counts.to_vec();
    measures.extend([
        ("cost_input", 4_001),
        ("cost_output", 501),
        ("cost_cache_read", 600),
    ]);
    complete(&mut rig, payer, "claude-fable-5", &measures).await;
    let rows = recorded(&rig, 1).await;
    assert_eq!(rows[0]["priced_by"], "catalog");
    // No price of its own for cache writes, but there were none.
    assert_eq!(pick(&rows[0], &COSTS), [4_001, 501, 600, 0, 5_101]);

    // The catalog prices these cache reads as input: their own cost can't be
    // known.
    let measures = [
        ("input", 1_000),
        ("cache_read", 600),
        ("output", 10),
        ("catalog", 10_500),
        ("cost_input", 10_000),
        ("cost_output", 500),
    ];
    complete(&mut rig, payer, "claude-fable-5", &measures).await;
    let rows = recorded(&rig, 2).await;
    assert_eq!(
        pick(&rows[1], &COSTS),
        [
            json!(10_000),
            json!(500),
            Value::Null,
            Value::Null,
            json!(10_500)
        ]
    );

    // A gateway that still runs a config without the parts: Sekisho's copy
    // of the catalog gives them (10 and 50 USD, cache reads 1), and the total
    // stays agentgateway's.
    complete(&mut rig, payer, "claude-fable-5", &counts).await;
    let rows = recorded(&rig, 3).await;
    assert_eq!(pick(&rows[2], &COSTS), [4_000, 500, 600, 0, 5_101]);
    spent_becomes(&rig, MicroUsd(5_101 + 10_500 + 5_101)).await;
}

/// A call without a price is a row that says so, not a missing one and not
/// one that cost 0.
#[tokio::test]
async fn a_call_without_a_price_is_recorded_as_unpriced() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let measures = [("input", 1_000), ("output", 10)];
    // One reported without the catalog's cost, one estimated: neither the
    // admin nor the catalog has this model.
    complete(&mut rig, payer, "no-such-model", &measures).await;
    ended_early(&mut rig, "no-such-model", 200, 10).await;
    let mut rows = recorded(&rig, 2).await;
    // Written side by side, so in either order.
    rows.sort_by_key(|row| row["estimated"].as_bool());
    for (row, estimated) in rows.iter().zip([false, true]) {
        assert_eq!(
            pick(row, &["provider", "model", "priced_by", "estimated"]),
            [
                json!("unknown"),
                json!("no-such-model"),
                json!("unpriced"),
                json!(estimated)
            ]
        );
        assert!(pick(row, &COSTS).iter().all(Value::is_null), "{row}");
        assert_eq!(row["input_tokens"], 1_000);
        assert_eq!(row["output_tokens"], 10);
    }
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

/// The warnings about models without a price, by the thread they were logged
/// on. Each test here runs on a thread of its own, its charger's tasks too.
static WARNED: Mutex<Vec<(ThreadId, String)>> = Mutex::new(Vec::new());

/// Keeps what [`warned`] reads, and nothing else.
struct Warnings;

struct Fields {
    message: String,
    model: String,
}

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.message = format!("{value:?}"),
            "model" => self.model = format!("{value:?}").trim_matches('"').to_owned(),
            _ => {}
        }
    }
}

impl tracing::Subscriber for Warnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields {
            message: String::new(),
            model: String::new(),
        };
        event.record(&mut fields);
        if fields.message.contains("no price") {
            let mut warned = WARNED.lock().unwrap();
            warned.push((std::thread::current().id(), fields.model));
        }
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// The models this test's charger warned about, in order.
fn warned() -> Vec<String> {
    let me = std::thread::current().id();
    let warned = WARNED.lock().unwrap();
    let mine = warned.iter().filter(|(thread, _)| *thread == me);
    mine.map(|(_, model)| model.clone()).collect()
}

/// An operator is told of a model without a price, once: not again on every
/// call, and not for an answer that is never charged.
#[tokio::test]
async fn a_model_without_a_price_is_warned_about_once() {
    static SET: Once = Once::new();
    SET.call_once(|| tracing::subscriber::set_global_default(Warnings).unwrap());
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let measures = [("input", 1_000), ("output", 10)];
    // An error, on a model with no price and on one with.
    for model in ["no-such-model", "gpt-priced"] {
        ended_early(&mut rig, model, 429, 0).await;
    }
    recorded(&rig, 2).await;
    assert_eq!(warned(), Vec::<String>::new());
    // Estimated and reported, each more than once.
    ended_early(&mut rig, "no-such-model", 200, 10).await;
    recorded(&rig, 3).await;
    for model in ["no-such-model", "other-model", "other-model", "gpt-priced"] {
        complete(&mut rig, payer, model, &measures).await;
    }
    recorded(&rig, 7).await;
    assert_eq!(warned(), ["no-such-model", "other-model"]);
}

/// An error answer is a row with its status, and one that never reached the
/// client is a row without one. Neither costs anything.
#[tokio::test]
async fn an_error_answer_is_recorded_and_not_charged() {
    let mut rig = rig().await;
    ended_early(&mut rig, "gpt-priced", 429, 5).await;
    recorded(&rig, 1).await;
    let id = rig.tallies.open(); // no answer headers
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    rig.rls
        .should_rate_limit(start(payer, "gpt-priced", &id, 1_000))
        .await
        .unwrap();
    rig.tallies.finish(&id);
    recorded(&rig, 2).await;
    // Without a tally here, agentgateway's own word on the status.
    for (n, measures) in [
        &[("input", 0), ("status", 503)][..],
        &[("input", 1_000), ("status", 503)],
    ]
    .into_iter()
    .enumerate()
    {
        rig.rls
            .should_rate_limit(req(payer, "gpt-priced", "", measures))
            .await
            .unwrap();
        recorded(&rig, 3 + n).await;
    }
    let rows = recorded(&rig, 4).await;
    let statuses = [json!(429), Value::Null, json!(503), json!(503)];
    for (row, status) in rows.iter().zip(statuses) {
        assert_eq!(
            pick(row, &["status", "provider", "priced_by", "estimated"]),
            [status, json!("openai"), json!("unpriced"), json!(false)]
        );
        assert_eq!(
            pick(row, &TOKENS),
            [json!(0), json!(0), Value::Null, Value::Null]
        );
        assert!(pick(row, &COSTS).iter().all(Value::is_null), "{row}");
    }
    assert_eq!(settled(&rig).await, [MicroUsd(0); 3]);
}

/// A buffered answer is reported before the stream hook sees its status:
/// agentgateway gives it.
#[tokio::test]
async fn a_report_gives_the_status_the_stream_hook_has_not_seen() {
    let mut rig = rig().await;
    let id = rig.tallies.open();
    let payer = (rig.key.as_str(), rig.person.as_str());
    let measures = [("input", 1_000), ("output", 10), ("status", 201)];
    rig.rls
        .should_rate_limit(req(payer, "gpt-priced", &id, &measures))
        .await
        .unwrap();
    assert_eq!(recorded(&rig, 1).await[0]["status"], 201);
}

/// Saves the environment with a `cost-center` label.
async fn relabel(rig: &Rig, value: &str) {
    let name = EnvName::parse("data-team").unwrap();
    let labels = [("cost-center".to_owned(), value.to_owned())].into();
    let spec = EnvironmentSpec {
        access_groups: vec!["github/eng".into()],
        labels: Labels::new(labels).unwrap(),
        ..EnvironmentSpec::new(name)
    };
    let admin = sekisho_testkit::people::person(&rig.store, "admin@example.com", &["eng"]).await;
    rig.store
        .upsert_environment(spec, admin, &AuditContext::system())
        .await
        .unwrap();
}

/// A call keeps the labels its environment had when it started, whatever
/// the environment's are later.
#[tokio::test]
async fn labels_are_kept_as_they_were() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let measures = [("input", 1_000), ("output", 10)];
    relabel(&rig, "42").await;
    let old = json!({ "cost-center": "42" });
    let new = json!({ "cost-center": "7" });
    // The cache hears of a change a moment later.
    let mut count = 0;
    let mut until = async |rig: &mut Rig, labels: &Value| {
        loop {
            complete(rig, payer, "gpt-priced", &measures).await;
            count += 1;
            if recorded(rig, count).await[count - 1]["labels"] == *labels {
                return count;
            }
            assert!(count < 200, "the labels never changed");
        }
    };
    let first = until(&mut rig, &old).await;
    let running = tally(&rig, 200, 0);
    rig.rls
        .should_rate_limit(start(payer, "gpt-priced", &running, 1_000))
        .await
        .unwrap();
    relabel(&rig, "7").await;
    let last = until(&mut rig, &new).await;
    rig.rls
        .should_rate_limit(req(payer, "gpt-priced", &running, &measures))
        .await
        .unwrap();
    let rows = recorded(&rig, last + 1).await;
    assert_eq!(rows[first - 1]["labels"], old, "before the change");
    assert_eq!(rows[last - 1]["labels"], new, "after it");
    assert_eq!(rows[last]["request_id"], running);
    assert_eq!(rows[last]["labels"], old, "started before the change");
}

/// An agent `reviewer` that Bob may run, and Bob.
async fn agent(rig: &Rig) -> (uuid::Uuid, uuid::Uuid) {
    let bob = sekisho_testkit::people::person(&rig.store, "bob@example.com", &["eng"]).await;
    let name = AgentName::parse("reviewer").unwrap();
    let agent = rig
        .store
        .create_agent(&name, "", bob, &AuditContext::system())
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    rig.store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    rig.store
        .add_member(&bots, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    (agent.id, bob)
}

/// Waits until the charger's cache names the caller: calls until a row does.
async fn named(rig: &mut Rig, request: RateLimitRequest) -> Value {
    for count in 1..200 {
        rig.rls.should_rate_limit(request.clone()).await.unwrap();
        let row = recorded(rig, count).await.pop().unwrap();
        if !row["actor_name"].is_null() && !row["on_behalf_of_name"].is_null() {
            return row;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the caller was never named");
}

const CALLER: [&str; 6] = [
    "actor_kind",
    "actor_id",
    "actor_name",
    "on_behalf_of_id",
    "on_behalf_of_name",
    "key_id",
];

#[tokio::test]
async fn an_agent_key_call_names_the_agent_and_its_creator() {
    let mut rig = rig().await;
    let (agent, bob) = agent(&rig).await;
    let (key, _) = rig
        .store
        .create_agent_key(
            &AgentName::parse("reviewer").unwrap(),
            &EnvName::parse("data-team").unwrap(),
            bob,
            "reviewer-ci",
            OffsetDateTime::now_utc() + time::Duration::days(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let agent = agent.to_string();
    let report = catalog((key.id.as_str(), &agent), 4_500);
    let want = [
        json!("agent"),
        json!(agent),
        json!("reviewer"),
        json!(bob),
        json!("bob@example.com"),
        json!(key.id.as_str()),
    ];
    // As the hook names the creator, and from the key alone.
    let creator = bob.to_string();
    let told = with(report.clone(), &[("on_behalf_of", &creator)]);
    assert_eq!(pick(&named(&mut rig, told).await, &CALLER), want);
    let rows = recorded(&rig, 1).await.len();
    rig.rls.should_rate_limit(report).await.unwrap();
    assert_eq!(
        pick(&recorded(&rig, rows + 1).await[rows], &CALLER),
        want,
        "from the key"
    );
}

/// Someone acting as an agent (D342): the call is the agent's, for them.
#[tokio::test]
async fn a_delegated_call_names_the_person() {
    let mut rig = rig().await;
    let (agent, bob) = agent(&rig).await;
    let (agent, person) = (agent.to_string(), bob.to_string());
    let report = with(
        catalog(("none", &agent), 4_500),
        &[("on_behalf_of", &person)],
    );
    let row = named(&mut rig, report).await;
    assert_eq!(
        pick(&row, &CALLER),
        [
            json!("agent"),
            json!(agent),
            json!("reviewer"),
            json!(bob),
            json!("bob@example.com"),
            Value::Null
        ]
    );
}

/// A request that starts in one month and ends in the next is recorded at
/// its start, and charged to the window it ends in.
#[tokio::test]
async fn a_call_belongs_to_the_month_it_started_in() {
    let mut rig = rig().await;
    let payer = (rig.key.clone(), rig.person.clone());
    let payer = (payer.0.as_str(), payer.1.as_str());
    let id = tally(&rig, 200, 0);
    *rig.clock.lock().unwrap() = datetime!(2026-10-31 23:59:58 UTC);
    rig.rls
        .should_rate_limit(start(payer, "gpt-priced", &id, 1_000))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    *rig.clock.lock().unwrap() = NOW;
    rig.rls
        .should_rate_limit(req(
            payer,
            "gpt-priced",
            &id,
            &[("input", 1_000), ("output", 20)],
        ))
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(3_300)).await;
    let rows = recorded(&rig, 1).await;
    assert_eq!(rows[0]["occurred_at"], "2026-10-31T23:59:58+00:00");
    let day: String = sqlx::query_scalar("select day::text from spend_daily")
        .fetch_one(rig.store.pool())
        .await
        .unwrap();
    assert_eq!(day, "2026-10-31");
}

/// A database that fails as long as the retries last loses the charge, as
/// before; one that fails twice loses neither the charge nor the record.
#[tokio::test]
async fn the_retries_cover_the_record_and_the_budgets() {
    let mut rig = rig().await;
    sqlx::query("alter table model_calls rename to model_calls_away")
        .execute(rig.store.pool())
        .await
        .unwrap();
    rig.rls
        .should_rate_limit(catalog((rig.key.as_str(), rig.person.as_str()), 4_500))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(spent(&rig).await, [MicroUsd(0); 3], "not without the row");
    sqlx::query("alter table model_calls_away rename to model_calls")
        .execute(rig.store.pool())
        .await
        .unwrap();
    spent_becomes(&rig, MicroUsd(4_500)).await;
    assert_eq!(recorded(&rig, 1).await.len(), 1);
}
