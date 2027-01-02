//! The Envoy rate-limit service, used only to record model calls and charge
//! them.
//!
//! agentgateway calls it twice per request: when the request starts and
//! when the provider's usage arrives. Each call carries one descriptor per
//! [`Measure`]: input, cache read, cache write and output tokens and
//! agentgateway's catalog cost in micro-USD, each costed when the request
//! ends (all 0 on the first call), the prompt count, sent on the first call,
//! and, for the record alone, the parts of the catalog cost, the answer's
//! status and whether it finished. Every descriptor has the same entries: the
//! route's `env`, the `key` id that `extAuthz` verified (`none` for a session)
//! and the `person` it named, the install's charge `secret`, the requested
//! `model`, the `request` ID Sekisho's stream hook gave the request, and what
//! `extAuthz` read of the client. The stream hook is told the same of each
//! request, but for the ID.
//!
//! agentgateway (v1.7.0 and v1.8.1) never reports the full usage of a stream
//! that ends before the provider's usage (the client hung up, or a revoked
//! key cut it): its second call, if one comes, is incomplete, and is the only
//! one there will be. From v1.8 a client that hangs up stops the provider's
//! stream too, so its usage never comes at all (#4174, #4285). A host's
//! running usage is reported at the first chunk that has any. So each request
//! starts a watch on the stream hook's tally: if the stream ends and no
//! complete report has come within [`TALLY_WAIT`], the request is charged
//! here, from what the hook saw of it, and a later report is refused.
//!
//! With several replicas, the stream hook's tally and agentgateway's calls
//! can be in different ones. A complete report is charged wherever it comes.
//! Anything else is for the replica that relayed the answer to charge: the
//! hook was told whom, and knows what the client got. Another that gets an
//! incomplete report keeps it, and looks from time to time
//! ([`FALLBACK_LOOK`]) whether the request is recorded. It charges what the
//! report says only once the replica the request's ID names is gone.
//!
//! What a request costs (design 9.6):
//! 1. completely reported, the model has admin prices: Sekisho prices the
//!    provider's counts;
//! 2. completely reported, no admin prices: agentgateway's catalog cost;
//! 3. not so, and the answer's status not 2xx: nothing;
//! 4. not so otherwise: the provider's last counts if the stream hook saw
//!    them, else an estimate, the prompt plus the answer text the hook
//!    tallied, at the admin's prices or else at Sekisho's copy of
//!    agentgateway's catalog. What agentgateway's catalog made of the very
//!    same counts comes before the copy, which knows fewer prices.
//!
//! Each request becomes one row in `model_calls`, written together with what
//! it adds to the budgets (D364). The request's ID makes it count once: a
//! report that comes again, or a commit whose answer was lost and is tried
//! again, changes nothing. A request that isn't charged, because it has no
//! price or got an error for an answer, is a row that says so.
//!
//! This is the only place that charges. It always answers OK; refusals
//! happen in `extAuthz`, whose answers reach the client with a message.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use prost_types::value::Kind;
use sekisho_core::audit::{Actor, ActorKind, EnvRef, ID_MAX, USER_AGENT_MAX};
use sekisho_core::catalog;
use sekisho_core::coding_tool::{ToolInfo, ToolName};
use sekisho_core::keys::{EnvKeyId, verify_secret};
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{EnvName, ModelName};
use sekisho_core::pricing::{Measure, PartSpend, PromptTokens, Rates};
use sekisho_proto::ratelimit::rate_limit_response::Code;
use sekisho_proto::ratelimit::rate_limit_service_server::RateLimitService;
use sekisho_proto::ratelimit::{RateLimitDescriptor, RateLimitRequest, RateLimitResponse};
use sekisho_store::model_calls::{ModelCall, PricedBy, Tokens};
use sekisho_store::replicas::CallState;
use sekisho_store::{ModelPricing, Store, StoreError};
use time::OffsetDateTime;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tonic::{Request, Response, Status};
use uuid::Uuid;

use crate::authz;
use crate::cache::AuthCache;
use crate::calls::is_request_id;
use crate::drain::Drain;
use crate::tally::{
    CallContext, REPLICA_DIGITS, Recorded, STALLED, Start, Tallies, Tally, request_id,
};
use crate::tokens::answer_tokens;

/// The pauses before each new attempt at recording spend after a database
/// error, so a brief outage doesn't lose spend. A charge that committed but
/// whose answer was lost is tried again and changes nothing.
const CHARGE_RETRIES: [Duration; 2] = [Duration::from_millis(100), Duration::from_millis(400)];

/// How long `sekisho serve` waits, after a stream ends, for agentgateway to
/// report its usage before charging an estimate.
pub const TALLY_WAIT: Duration = Duration::from_secs(5);

/// How often `sekisho serve` looks what became of a request whose incomplete
/// report it keeps, because another Sekisho relayed the answer. Two looks in
/// a row that find that one gone charge the request here: the first may only
/// have come before its last charge.
pub const FALLBACK_LOOK: Duration = Duration::from_secs(30);

/// The most reports `sekisho serve` keeps so at once, each a few KB. One more
/// is looked at once, there and then.
pub const FALLBACKS_MAX: usize = 4_096;

/// How long after it last said so a Sekisho counts as running. `sekisho serve`
/// says so every few seconds, so this allows for a database that is slow or
/// away for a while.
pub const REPLICA_GONE: Duration = Duration::from_secs(60);

/// The longest a report is kept that says it comes from an older config, for
/// a Sekisho that runs and yet never records the request: such a config may
/// not tell it whom to charge. By then a stream that stalled has been charged
/// too.
const FALLBACK_MAX_OLDER: Duration = STALLED.saturating_add(Duration::from_secs(5 * 60));

/// The longest any other report is kept so. That Sekisho charges the request
/// when the answer ends, however long it streams, unless its database failed
/// it then: this only keeps a report from staying for good.
const FALLBACK_MAX: Duration = Duration::from_secs(24 * 60 * 60);

/// Where agentgateway puts what the rendered config tells the stream hook of
/// a request.
const ATTRIBUTES: &str = "envoy.filters.http.ext_proc";

/// What agentgateway tells the stream hook besides the message itself, by the
/// name of the filter it is for.
pub(crate) type Attributes = HashMap<String, prost_types::Struct>;

/// The measures a charge is made from when a request ends. All of them are 0
/// on the request-side call.
const COSTED: [Measure; 5] = [
    Measure::Input,
    Measure::CacheRead,
    Measure::CacheWrite,
    Measure::Output,
    Measure::Catalog,
];

/// Whom a request is charged to: the person `extAuthz` named, and the key
/// for a request made with one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payer {
    pub person: Uuid,
    pub key: Option<EnvKeyId>,
}

impl fmt::Display for Payer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.key {
            Some(key) => write!(f, "key {key}"),
            None => write!(f, "person {}", self.person),
        }
    }
}

/// How incomplete reports are kept while another Sekisho may still charge
/// their requests ([`FALLBACK_LOOK`] and [`FALLBACKS_MAX`] in
/// `sekisho serve`). Cloning shares the room for them.
#[derive(Clone)]
pub struct Fallbacks {
    look: Duration,
    room: Arc<Semaphore>,
}

impl Fallbacks {
    /// Looks at each kept report every `look`, and keeps at most `max`.
    pub fn new(look: Duration, max: usize) -> Self {
        Self {
            look,
            room: Arc::new(Semaphore::new(max)),
        }
    }
}

/// The most models [`Unpriced`] remembers. Past that it starts over, so some
/// are warned about again rather than new ones never.
const UNPRICED_MAX: usize = 1_000;

/// The models a call without a price was seen for, so each is warned about
/// once and not on every call. Cloning shares them.
#[derive(Clone, Default)]
pub struct Unpriced(Arc<Mutex<HashSet<String>>>);

impl Unpriced {
    /// Whether `model` is seen for the first time.
    fn first(&self, model: &str) -> bool {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.contains(model) {
            return false;
        }
        if seen.len() >= UNPRICED_MAX {
            seen.clear();
        }
        seen.insert(model.to_owned())
    }
}

#[derive(Clone)]
pub struct Charger {
    pub cache: Arc<AuthCache>,
    pub store: Store,
    pub clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    /// SHA-256 of the charge secret the rendered descriptors carry. Calls
    /// without it are not from this install's agentgateway.
    pub charge_secret_sha256: [u8; 32],
    /// What the stream hook relayed of each request, shared with it.
    pub tallies: Tallies,
    /// How long to wait after a stream ends for agentgateway's report
    /// ([`TALLY_WAIT`] in `sekisho serve`).
    pub tally_wait: Duration,
    /// The incomplete reports of requests whose tallies aren't here.
    pub fallbacks: Fallbacks,
    /// The models already warned about for having no price.
    pub unpriced: Unpriced,
    /// Charges still running, for a shutdown.
    pub drain: Drain,
}

impl Charger {
    /// A charger as `sekisho serve` runs it.
    pub fn new(
        cache: Arc<AuthCache>,
        store: Store,
        clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
        charge_secret_sha256: [u8; 32],
        tallies: Tallies,
        drain: Drain,
    ) -> Self {
        Self {
            cache,
            store,
            clock,
            charge_secret_sha256,
            tallies,
            tally_wait: TALLY_WAIT,
            fallbacks: Fallbacks::new(FALLBACK_LOOK, FALLBACKS_MAX),
            unpriced: Unpriced::default(),
            drain,
        }
    }
}

#[tonic::async_trait]
impl RateLimitService for Charger {
    async fn should_rate_limit(
        &self,
        request: Request<RateLimitRequest>,
    ) -> Result<Response<RateLimitResponse>, Status> {
        let request = request.into_inner();
        // agentgateway gives this call 10 s and then drops it, with whatever
        // it was waiting for. So the answer never waits for the database or
        // a stream: each call is handled on its own task, where a slow
        // database, the retries or a watch can't cut a charge short and its
        // errors are always logged.
        let charger = self.clone();
        self.drain
            .spawn_charge(async move { charger.handle(&request).await });
        Ok(Response::new(RateLimitResponse {
            overall_code: Code::Ok as i32,
            ..Default::default()
        }))
    }
}

/// Who made a request and for what, as agentgateway was told by `extAuthz`.
struct Caller {
    payer: Payer,
    env: EnvName,
    /// The model the client asked for (`llm.requestModel`).
    model: String,
    /// What `extAuthz` read of the client.
    tool: ToolInfo,
    user_agent: Option<String>,
    trace_id: Option<String>,
    /// The person an agent's request is made for.
    behind: Option<Uuid>,
}

/// One call's report of a request.
struct Report {
    caller: Caller,
    /// The stream hook's ID for the request; empty without one.
    request: String,
    /// Each measure agentgateway could evaluate.
    counts: HashMap<Measure, u64>,
}

impl Report {
    fn count(&self, measure: Measure) -> u64 {
        self.counts.get(&measure).copied().unwrap_or(0)
    }

    /// The prompt's counts. A cache count agentgateway couldn't evaluate is
    /// one the provider didn't give.
    fn prompt(&self) -> PromptTokens {
        PromptTokens {
            input: self.count(Measure::Input),
            cache_read: self.counts.get(&Measure::CacheRead).copied(),
            cache_write: self.counts.get(&Measure::CacheWrite).copied(),
        }
    }

    /// The answer's status, which agentgateway knows when the request ends:
    /// it is 0 on the request-side call.
    fn status(&self) -> Option<u16> {
        u16::try_from(self.count(Measure::Status))
            .ok()
            .filter(|status| *status > 0)
    }

    /// What agentgateway says the counts cost by its catalog, and each part of
    /// it. `None` without a price for the model.
    fn catalog_cost(&self) -> Option<(MicroUsd, PartSpend)> {
        let total = i64::try_from(self.count(Measure::Catalog)).ok()?;
        let parts = self.catalog_parts(&self.prompt()).unwrap_or_default();
        (total > 0).then_some((MicroUsd(total), parts))
    }

    /// What agentgateway says each part of the catalog cost came to. `None`
    /// when it says nothing of them. A cache part has a cost of its own only
    /// where the provider gave a count and the catalog a price; without any
    /// tokens it cost nothing either way.
    fn catalog_parts(&self, prompt: &PromptTokens) -> Option<PartSpend> {
        let part = |measure| {
            let cost = i64::try_from(*self.counts.get(&measure)?).ok()?;
            Some(MicroUsd(cost))
        };
        let cache = |tokens, measure| match tokens {
            None => None,
            Some(0) => Some(MicroUsd(0)),
            Some(_) => part(measure),
        };
        let (input, output) = (part(Measure::CostInput), part(Measure::CostOutput));
        (input.is_some() || output.is_some()).then(|| PartSpend {
            input,
            output,
            cache_read: cache(prompt.cache_read, Measure::CostCacheRead),
            cache_write: cache(prompt.cache_write, Measure::CostCacheWrite),
        })
    }
}

/// What a request used and what that costs.
struct Priced {
    tokens: Tokens,
    spend: PartSpend,
    total: MicroUsd,
    priced_by: PricedBy,
    /// Sekisho counted the answer, not the provider.
    estimated: bool,
}

impl Priced {
    /// Nothing to charge: no price for the model, or an answer that isn't
    /// billed. Its row has no cost, which isn't a cost of 0.
    fn unpriced(tokens: Tokens, estimated: bool) -> Self {
        Self {
            tokens,
            spend: PartSpend::default(),
            total: MicroUsd(0),
            priced_by: PricedBy::Unpriced,
            estimated,
        }
    }

    /// An error answer, or none at all: no provider bills it.
    fn unbilled() -> Self {
        Self::unpriced(Tokens::default(), false)
    }

    /// `prompt` and an answer of `output` tokens at `rates`.
    fn at(
        rates: &Rates,
        prompt: &PromptTokens,
        output: u64,
        priced_by: PricedBy,
        estimated: bool,
    ) -> Self {
        Self {
            tokens: tokens(prompt, output),
            spend: rates.parts(prompt, output),
            total: rates.cost(&prompt.usage(output)),
            priced_by,
            estimated,
        }
    }
}

/// The counts as the record keeps them, each apart from the others.
fn tokens(prompt: &PromptTokens, output: u64) -> Tokens {
    Tokens {
        input: prompt.usage(output).uncached(),
        output,
        cache_read: prompt.cache_read,
        cache_write: prompt.cache_write,
    }
}

pub(crate) fn is_error(status: u16) -> bool {
    !(200..300).contains(&status)
}

impl Charger {
    /// Handles one call. Problems are logged, never answered: the request
    /// has been served or is under way.
    async fn handle(&self, request: &RateLimitRequest) {
        let Some(report) = self.report(request) else {
            return;
        };
        let status = report.status();
        if COSTED.iter().all(|&m| report.count(m) == 0) {
            // The request-side call: only the prompt count. Or the request
            // ended without any usage: then its start is known already.
            let prompt = PromptTokens {
                input: match status {
                    None => report.count(Measure::Prompt),
                    Some(_) => 0,
                },
                ..PromptTokens::default()
            };
            if self.watch(&report.request, self.start(&report.caller, prompt, false)) {
                return;
            }
            if status.is_some() {
                let start = self.start(&report.caller, prompt, true);
                self.record_incomplete(&report, start).await;
            } else if !report.request.is_empty() {
                // Another Sekisho's stream hook has it, or it is gone: a
                // stream that ends early can't be estimated here.
                tracing::debug!(
                    payer = %report.caller.payer, model = report.caller.model,
                    "no tally here for a request's start"
                );
            }
        } else if let Some(output) = self.complete(&report) {
            let Some((started, tally)) = self.tallies.reported(&report.request) else {
                tracing::warn!(
                    payer = %report.caller.payer, model = report.caller.model,
                    "agentgateway reported a request already charged an estimate: not charged again"
                );
                return;
            };
            let start =
                started.unwrap_or_else(|| self.start(&report.caller, report.prompt(), true));
            let Ok(pricing) = self.pricing(&start).await else {
                return;
            };
            let priced = reported_cost(&report, pricing.as_ref(), output);
            // The stream hook hasn't seen a buffered answer's status yet when
            // its report comes.
            let status = tally.status.or(status);
            if priced.priced_by == PricedBy::Unpriced
                && !report.counts.contains_key(&Measure::Catalog)
                && !status.is_some_and(is_error)
            {
                self.warn_unpriced(&start);
            }
            self.record(&report.request, &start, pricing.as_ref(), status, priced)
                .await;
        } else {
            // A response-side call without the last output count: its counts
            // replace the prompt count, and the stream's end decides.
            let mut start = self.start(&report.caller, report.prompt(), true);
            start.output = report.counts.get(&Measure::Output).copied();
            start.catalog = report.catalog_cost();
            start.status = status;
            if self.watch(&report.request, start.clone()) {
                return;
            }
            self.record_incomplete(&report, start).await;
        }
    }

    /// The answer's output count, if `report` has the last there is. A Claude
    /// stream that ended without `message_delta` is reported with
    /// `message_start`'s, and a host's running usage at its first.
    fn complete(&self, report: &Report) -> Option<u64> {
        let output = *report.counts.get(&Measure::Output)?;
        let last = match report.counts.get(&Measure::Finished) {
            // No tokens: right only if the answer had no text, which its end
            // tells.
            _ if output == 0 => false,
            // Only a buffered answer is reported with its status, and whole.
            _ if report.status().is_some() => true,
            Some(finished) => *finished > 0,
            // The gateway still runs a config that doesn't say.
            None => !self.tallies.stale(&report.request, output),
        };
        last.then_some(output)
    }

    /// Records a request that ended without all of its usage, as agentgateway
    /// reported it in `start`, when its tally isn't here. An error is nobody's
    /// to charge, and a request without an ID is known to no one else: both
    /// are recorded at once. Any other is kept, since the Sekisho that relayed
    /// the answer knows more and the first to record a request is the one that
    /// counts.
    async fn record_incomplete(&self, report: &Report, start: Start) {
        let (id, status) = (report.request.as_str(), report.status());
        if status.is_some_and(is_error) {
            self.record_unbilled(id, &start, status).await;
            return;
        }
        let relayed_by = id.get(..REPLICA_DIGITS).unwrap_or_default();
        // Its own tally may have been dropped; there is no one to wait for.
        if relayed_by.is_empty() || relayed_by == self.tallies.replica() {
            self.record_estimate(id, &start, status, None).await;
            return;
        }
        let room = Arc::clone(&self.fallbacks.room).try_acquire_owned().ok();
        // Only an older config doesn't say whether the answer finished.
        let longest = match report.counts.get(&Measure::Finished) {
            Some(_) => FALLBACK_MAX,
            None => FALLBACK_MAX_OLDER,
        };
        // On a task of its own, which holds only what it needs of the call.
        let (charger, id) = (self.clone(), id.to_owned());
        self.drain.spawn_charge(async move {
            if charger.left_to_us(&id, room, longest).await {
                charger.record_estimate(&id, &start, status, None).await;
            }
        });
    }

    /// Waits until the request `id` is recorded, or the Sekisho that relayed
    /// it is gone: whether it is this one's to charge. While this one stops,
    /// or without `room` to wait in, it looks once: what another that runs
    /// will charge is left to it. After `longest` it waits no more.
    async fn left_to_us(
        &self,
        id: &str,
        room: Option<OwnedSemaphorePermit>,
        longest: Duration,
    ) -> bool {
        let relayed_by = id.get(..REPLICA_DIGITS).unwrap_or_default();
        let since = Instant::now();
        let stopping = self.drain.streams_ending();
        tokio::pin!(stopping);
        let mut missed = false;
        loop {
            let last_look = room.is_none()
                || tokio::select! {
                    biased;
                    _ = &mut stopping => true,
                    () = tokio::time::sleep(self.fallbacks.look) => false,
                };
            let look = || self.store.call_state(id, relayed_by, REPLICA_GONE);
            // Nothing puts right what the last look gets wrong, so a database
            // error doesn't decide it: the other may yet charge more.
            let state = if last_look {
                retried(look).await
            } else {
                look().await
            };
            let overdue = since.elapsed() >= longest;
            match state {
                Ok(CallState::Recorded) => return false,
                Ok(CallState::Expected) if last_look => return false,
                Ok(CallState::Expected) if !overdue => missed = false,
                Ok(CallState::Lost) if !last_look && !missed => missed = true,
                // Charging tries again, and changes nothing if it is recorded.
                Err(error) if !last_look && !overdue => {
                    tracing::warn!(request = id, %error, "looking for a request's record failed");
                }
                _ => return true,
            }
        }
    }

    /// Starts the tally `id` from what agentgateway told the stream hook of
    /// the request (`attributes`), and watches it. So the Sekisho that relays
    /// an answer can charge it, wherever agentgateway's own calls go. Not for
    /// a config that tells it nothing, or without this install's charge
    /// secret: the tally is then agentgateway's request-side call's to start.
    pub(crate) fn begin(&self, id: &str, attributes: &Attributes) {
        let Some(fields) = attributes.get(ATTRIBUTES).map(|a| &a.fields) else {
            return;
        };
        let text = |key: &str| match fields.get(key)?.kind.as_ref()? {
            Kind::StringValue(value) => Some(value.as_str()),
            _ => None,
        };
        if !text("secret").is_some_and(|s| verify_secret(s, &self.charge_secret_sha256)) {
            tracing::warn!("a request's attributes lack this install's charge secret");
            return;
        }
        match self.caller(text) {
            Ok(caller) => {
                // The prompt count comes later, with the request-side call or
                // the answer's headers.
                self.watch(id, self.start(&caller, PromptTokens::default(), false));
            }
            Err(missing) => {
                tracing::warn!("the stream hook can't tell whom to charge: {missing}");
            }
        }
    }

    /// The ID `extAuthz` gave an agent call (D372), from what agentgateway
    /// told the stream hook of the request. `None`, with a warning, where it
    /// is told none, as by a config from before there was one, where it isn't
    /// an ID of Sekisho's, or without this install's charge secret: the
    /// call's end can then not be recorded under the ID its record has.
    pub(crate) fn call_id(&self, attributes: &Attributes) -> Option<String> {
        let fields = attributes.get(ATTRIBUTES).map(|a| &a.fields);
        let text = |key: &str| match fields?.get(key)?.kind.as_ref()? {
            Kind::StringValue(value) => Some(value.as_str()),
            _ => None,
        };
        let Some(id) = text("request").filter(|id| is_request_id(id)) else {
            tracing::warn!("an agent call came with no request ID; its end isn't recorded");
            return None;
        };
        if !text("secret").is_some_and(|s| verify_secret(s, &self.charge_secret_sha256)) {
            tracing::warn!(
                "an agent call's attributes lack this install's charge secret; its end isn't \
                 recorded"
            );
            return None;
        }
        Some(id.to_owned())
    }

    /// Records on the tally `id` what agentgateway had counted when the
    /// answer's headers came. -1 is a count it doesn't have.
    pub(crate) fn answered(&self, id: &str, attributes: &Attributes) {
        let Some(fields) = attributes.get(ATTRIBUTES).map(|a| &a.fields) else {
            return;
        };
        let count = |key: &str| match fields.get(key)?.kind.as_ref()? {
            // Counts are far below 2^53, where an f64 is exact.
            Kind::NumberValue(n) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        };
        let prompt = PromptTokens {
            input: count("prompt").unwrap_or(0),
            cache_read: count("cache_read"),
            cache_write: count("cache_write"),
        };
        self.tallies.counted(id, prompt, count("output"));
    }

    /// Tells the operator, once for each model, that its calls cost nothing.
    fn warn_unpriced(&self, start: &Start) {
        if self.unpriced.first(&start.model) {
            tracing::warn!(
                model = start.model,
                environment = %start.env,
                "no price for this model: its calls are recorded but charged nothing until it is given prices"
            );
        }
    }

    /// A request of `caller`'s, with the names as they are now.
    fn start(&self, caller: &Caller, prompt: PromptTokens, from_response: bool) -> Start {
        Start {
            payer: caller.payer.clone(),
            env: caller.env.clone(),
            model: caller.model.clone(),
            prompt,
            output: None,
            catalog: None,
            status: None,
            from_response,
            context: self.context(caller),
        }
    }

    /// Whom and what the record of the request names, as the cache has them.
    /// A name it doesn't have is left out, never the charge.
    fn context(&self, caller: &Caller) -> CallContext {
        let person = caller.payer.person;
        // An agent key's creator, should the gateway still run a config that
        // doesn't pass the hook's word on.
        let creator = || self.cache.key(caller.payer.key.as_ref()?)?.creator;
        let behind = caller.behind.or_else(creator);
        let actor = match self.cache.user(&person) {
            Some(user) => authz::actor(&self.cache, &user, behind),
            None => Actor {
                // Only an agent acts for someone else.
                kind: match behind {
                    Some(_) => ActorKind::Agent,
                    None => ActorKind::Person,
                },
                id: Some(person),
                name: None,
                on_behalf_of: None,
            },
        };
        let (environment, labels) =
            self.cache
                .environment_labels(&caller.env)
                .unwrap_or_else(|| {
                    let environment = EnvRef {
                        id: Uuid::nil(),
                        name: caller.env.to_string(),
                    };
                    (environment, serde_json::json!({}))
                });
        CallContext {
            occurred_at: (self.clock)(),
            actor,
            environment,
            labels,
            tool: caller.tool.clone(),
            user_agent: caller.user_agent.clone(),
            trace_id: caller.trace_id.clone(),
        }
    }

    /// Records a request's start on its tally, and on the first record
    /// watches the stream. `false` when there is no tally for it.
    fn watch(&self, id: &str, start: Start) -> bool {
        match self.tallies.start(id, start) {
            Recorded::First => {
                let (charger, id) = (self.clone(), id.to_owned());
                self.drain
                    .spawn_charge(async move { charger.charge_unreported(&id).await });
                true
            }
            Recorded::Again | Recorded::Estimated => true,
            Recorded::Unknown => false,
        }
    }

    /// Records a request whose stream ended with no complete report from
    /// agentgateway, and charges it if it was answered.
    async fn charge_unreported(&self, id: &str) {
        let Some((start, tally)) = self.tallies.unreported(id, self.tally_wait, STALLED).await
        else {
            return; // reported
        };
        // Reported to another Sekisho, as likely as not. Recording it again
        // would change nothing, so an error here can be ignored.
        if self.store.is_recorded(id).await.unwrap_or(false) {
            tracing::debug!(request = id, "another Sekisho recorded this request");
            return;
        }
        match tally.status.or(start.status) {
            Some(status) if !is_error(status) => {
                self.record_estimate(id, &start, Some(status), Some(tally))
                    .await;
            }
            // A provider's error isn't billed. Without a status it is
            // agentgateway's own error (an unreachable provider): ext_proc
            // never sees it, and nothing was billed.
            status => self.record_unbilled(id, &start, status).await,
        }
    }

    /// Reads one call. `None` (logged) when it isn't from this install's
    /// agentgateway or names no person.
    fn report(&self, request: &RateLimitRequest) -> Option<Report> {
        let mut counts = HashMap::new();
        for descriptor in &request.descriptors {
            // Anyone who can reach this port could otherwise drain any budget.
            if !entry(descriptor, "secret")
                .is_some_and(|s| verify_secret(s, &self.charge_secret_sha256))
            {
                tracing::warn!(
                    "spend not recorded: a descriptor lacks this install's charge secret"
                );
                return None;
            }
            let count = descriptor
                .hits_addend
                .unwrap_or(u64::from(request.hits_addend));
            match entry(descriptor, "measure").and_then(Measure::parse) {
                Some(measure) => {
                    counts.insert(measure, count);
                }
                None => tracing::warn!(
                    measure = entry(descriptor, "measure"),
                    "a spend descriptor without a known measure is ignored"
                ),
            }
        }
        // Every descriptor of a call carries the same request entries.
        let first = request.descriptors.first()?;
        match self.caller(|key| entry(first, key)) {
            Ok(caller) => Some(Report {
                caller,
                request: entry(first, "request").unwrap_or_default().to_owned(),
                counts,
            }),
            Err(missing) => {
                tracing::warn!("spend not recorded: {missing}");
                None
            }
        }
    }

    /// Who made a request, from `value`, which has each part under the name
    /// the rendered config gives it. `Err` says what it can't do without.
    fn caller<'a>(&self, value: impl Fn(&str) -> Option<&'a str>) -> Result<Caller, &'static str> {
        // The person and key come from Sekisho's own extAuthz answer
        // (`extauthz.person`, `extauthz.key`), never from the client. Revoked
        // or suspended keys are still charged for what they used.
        let person = value("person")
            .and_then(|p| Uuid::parse_str(p).ok())
            .ok_or("agentgateway names no person")?;
        let key = match value("key").ok_or("agentgateway names no key")? {
            "none" => None,
            key => Some(EnvKeyId::parse(key).ok_or("the key agentgateway names is not a key id")?),
        };
        let env = value("env")
            .and_then(|e| EnvName::parse(e).ok())
            .or_else(|| Some(self.cache.key(key.as_ref()?)?.environment))
            .ok_or("agentgateway names no environment")?;
        let shown = |key, max| shown(value(key)?, max);
        Ok(Caller {
            payer: Payer { person, key },
            env,
            model: value("model").unwrap_or_default().to_owned(),
            tool: ToolInfo {
                name: value("tool")
                    .and_then(ToolName::parse)
                    .unwrap_or(ToolName::Unknown),
                version: shown("tool_version", ID_MAX),
                session: shown("session", ID_MAX),
            },
            user_agent: shown("user_agent", USER_AGENT_MAX),
            trace_id: shown("trace_id", ID_MAX),
            behind: value("on_behalf_of").and_then(|p| Uuid::parse_str(p).ok()),
        })
    }

    /// The model's admin prices and provider. `Err` (logged) when the
    /// database kept failing; `Ok(None)` for a model Sekisho doesn't have.
    async fn pricing(&self, start: &Start) -> Result<Option<ModelPricing>, ()> {
        let Ok(name) = ModelName::parse(&start.model) else {
            return Ok(None); // not a name Sekisho could have
        };
        retried(|| self.store.model_pricing(&name))
            .await
            .map_err(|error| {
                tracing::error!(
                    payer = %start.payer, model = start.model, %error,
                    "spend not recorded: reading the model's prices failed"
                );
            })
    }

    /// Records a request agentgateway didn't completely report and charges its
    /// estimate: the prompt plus the tallied answer, scaled for Claude, at the
    /// admin's prices or else Sekisho's copy of agentgateway's catalog. The
    /// provider's own counts win where the hook saw them. Of an answer that
    /// broke off, the largest count anyone gave is the nearest. Without an
    /// admin's price, the charge is what agentgateway's report came to if it
    /// was of these counts, or if the catalog here has no price for the model.
    async fn record_estimate(
        &self,
        request: &str,
        start: &Start,
        status: Option<u16>,
        tally: Option<Tally>,
    ) {
        let (payer, model) = (&start.payer, start.model.as_str());
        let Ok(pricing) = self.pricing(start).await else {
            return;
        };
        let (mut prompt, mut output) = (start.prompt, start.output.unwrap_or(0));
        let (tallied, mut estimated) = (tally.is_some(), true);
        if let Some(Tally {
            usage,
            answer_o200k,
            ..
        }) = tally
        {
            prompt = usage.prompt.unwrap_or(prompt);
            output = match usage.output {
                // No tokens, of an answer with text, is no count.
                Some(last) if usage.finished && (last > 0 || answer_o200k == 0) => {
                    estimated = usage.prompt.is_none();
                    last
                }
                so_far => output
                    .max(so_far.unwrap_or(0))
                    .max(answer_tokens(answer_o200k, model)),
            };
        }
        let rates = pricing.as_ref().and_then(|p| match p.prices {
            Some(prices) => Some((prices.rates(p.cache), PricedBy::Admin)),
            None => {
                let rates = catalog::rates(p.catalog_key.as_deref()?, p.cache, model)?;
                Some((rates, PricedBy::Catalog))
            }
        });
        let priced = match (rates, start.catalog) {
            // Answered, but nobody gave a count: what it cost isn't known,
            // which isn't a cost of 0.
            (Some(_), _) if prompt == PromptTokens::default() && output == 0 => {
                Priced::unpriced(Tokens::default(), true)
            }
            // Exactly these counts: agentgateway knows prices that the copy of
            // its catalog doesn't, such as that of writes to a 1-hour cache.
            (Some((_, PricedBy::Catalog)), Some((total, spend)))
                if (start.prompt, start.output) == (prompt, Some(output)) =>
            {
                Priced {
                    tokens: tokens(&prompt, output),
                    spend,
                    total,
                    priced_by: PricedBy::Catalog,
                    estimated,
                }
            }
            (Some((rates, priced_by)), _) => {
                Priced::at(&rates, &prompt, output, priced_by, estimated)
            }
            (None, Some((total, spend))) => Priced {
                tokens: tokens(&prompt, output),
                spend,
                total,
                priced_by: PricedBy::Catalog,
                // The report may have come before the last of the answer: its
                // cost is then of a part, and no exact figure.
                estimated: estimated || (start.prompt, start.output) != (prompt, Some(output)),
            },
            (None, None) => {
                self.warn_unpriced(start);
                Priced::unpriced(tokens(&prompt, output), estimated)
            }
        };
        let (micro_usd, priced_by) = (priced.total.0, priced.priced_by.as_str());
        let estimated = priced.estimated;
        if self
            .record(request, start, pricing.as_ref(), status, priced)
            .await
        {
            tracing::info!(
                %payer, model, input = prompt.input, cache_read = prompt.cache_read,
                cache_write = prompt.cache_write, output, micro_usd, priced_by,
                estimated, "charged a request agentgateway never reported in full"
            );
            if !tallied {
                tracing::warn!(
                    %payer, model,
                    "the Sekisho that relayed an answer is gone: charged only what agentgateway reported of it"
                );
            }
        }
    }

    /// Records a request nobody is billed for: an error answer, or none.
    async fn record_unbilled(&self, request: &str, start: &Start, status: Option<u16>) {
        tracing::debug!(
            payer = %start.payer, model = start.model, status,
            "no answer to charge for"
        );
        let Ok(pricing) = self.pricing(start).await else {
            return;
        };
        self.record(request, start, pricing.as_ref(), status, Priced::unbilled())
            .await;
    }

    /// Writes the request's row and charges what it cost to every budget the
    /// payer's requests in the environment count against, all or nothing.
    /// `false` when it was recorded before, or couldn't be.
    async fn record(
        &self,
        request: &str,
        start: &Start,
        pricing: Option<&ModelPricing>,
        status: Option<u16>,
        priced: Priced,
    ) -> bool {
        let Start {
            payer,
            env,
            model,
            context,
            ..
        } = start;
        let cost = priced.total;
        let budgets = if cost.0 > 0 {
            let budgets = retried(|| {
                self.store
                    .applicable_budgets(env, payer.key.as_ref(), payer.person)
            });
            match budgets.await {
                Ok(budgets) => budgets.iter().map(|b| b.id).collect(),
                Err(error) => {
                    tracing::error!(%payer, cost = cost.0, %error, "spend not recorded: reading budgets failed");
                    return false;
                }
            }
        } else {
            Vec::new()
        };
        let call = ModelCall {
            // Made once, before the first attempt: another for each would
            // count the request again.
            request_id: match request {
                "" => request_id(),
                id => id.to_owned(),
            },
            occurred_at: context.occurred_at,
            actor: context.actor.clone(),
            key_id: payer.key.as_ref().map(|key| key.as_str().to_owned()),
            environment: context.environment.clone(),
            labels: context.labels.clone(),
            provider: pricing.map_or_else(|| "unknown".to_owned(), |p| p.provider.to_string()),
            model: model.clone(),
            tokens: priced.tokens,
            spend: priced.spend,
            total: cost,
            priced_by: priced.priced_by,
            estimated: priced.estimated,
            status,
            tool: context.tool.clone(),
            user_agent: context.user_agent.clone(),
            trace_id: context.trace_id.clone(),
        };
        let now = (self.clock)(); // every attempt charges the request's window
        match retried(|| self.store.record_model_call(&call, &budgets, now)).await {
            Ok(charged) if charged.new => true,
            Ok(_) => {
                tracing::debug!(%payer, model, "a request recorded before: nothing changed");
                false
            }
            Err(error) => {
                tracing::error!(
                    %payer, model, cost = cost.0, %error,
                    "spend not recorded: the database kept failing"
                );
                false
            }
        }
    }
}

/// What a request agentgateway reported costs: the admin's prices, else
/// agentgateway's catalog cost.
fn reported_cost(report: &Report, pricing: Option<&ModelPricing>, output: u64) -> Priced {
    let prompt = report.prompt();
    if let Some(rates) = pricing.and_then(|p| Some(p.prices?.rates(p.cache))) {
        return Priced::at(&rates, &prompt, output, PricedBy::Admin, false);
    }
    let tokens = tokens(&prompt, output);
    let Some(&catalog) = report.counts.get(&Measure::Catalog) else {
        return Priced::unpriced(tokens, false);
    };
    let Ok(total) = i64::try_from(catalog) else {
        tracing::error!(
            payer = %report.caller.payer, model = report.caller.model, catalog,
            "not charged: cost too large"
        );
        return Priced::unpriced(tokens, false);
    };
    // Sekisho's copy of the catalog, should the gateway still run a config
    // that doesn't send the parts.
    let copied = || {
        let p = pricing?;
        let rates = catalog::rates(p.catalog_key.as_deref()?, p.cache, &report.caller.model)?;
        Some(rates.parts(&prompt, output))
    };
    Priced {
        tokens,
        spend: report
            .catalog_parts(&prompt)
            .or_else(copied)
            .unwrap_or_default(),
        total: MicroUsd(total),
        priced_by: PricedBy::Catalog,
        estimated: false,
    }
}

/// The value of the descriptor's entry `key`.
fn entry<'a>(descriptor: &'a RateLimitDescriptor, key: &str) -> Option<&'a str> {
    descriptor
        .entries
        .iter()
        .find(|e| e.key == key)
        .map(|e| e.value.as_str())
}

/// A value for the record alone: absent when it is empty, too long or anything
/// but printable ASCII, which the hook's answer never is.
fn shown(value: &str, max: usize) -> Option<String> {
    let printable = value.bytes().all(|b| (b' '..=b'~').contains(&b));
    (printable && (1..=max).contains(&value.len())).then(|| value.to_owned())
}

/// Runs `attempt` until it succeeds, pausing as [`CHARGE_RETRIES`] says after
/// each failure. Returns the last error when every attempt failed.
async fn retried<T, F, Fut>(mut attempt: F) -> Result<T, StoreError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, StoreError>>,
{
    let mut pauses = CHARGE_RETRIES.iter();
    loop {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(error) => match pauses.next() {
                Some(pause) => {
                    tracing::warn!(%error, "database error while recording spend; trying again");
                    tokio::time::sleep(*pause).await;
                }
                None => return Err(error),
            },
        }
    }
}
