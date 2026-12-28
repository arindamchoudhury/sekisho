//! Sending what is due: each delivery to its endpoint, again on a schedule
//! until a 2xx, at most eight times.

use std::sync::Arc;
use std::time::{Duration, Instant};

use http::header::{CONTENT_TYPE, HeaderMap, HeaderValue, RETRY_AFTER};
use http::{HeaderName, Method};
use sekisho_core::keys::random_bytes;
use sekisho_core::secret_box::SecretBox;
use sekisho_outbound::{Outbound, OwnAddresses, is_own_address};
use sekisho_store::address::resolve_checked;
use sekisho_store::webhooks::{Attempt, Claim, DeliveryState};
use sekisho_store::{Store, StoreError};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;
use tokio::sync::Semaphore;
use url::Url;

use super::body;
use super::sign::sign;

/// How long a receiver has to answer, from the first lookup of its host.
pub const DEADLINE: Duration = Duration::from_secs(15);

/// How many deliveries one replica sends at once. Each goes to an endpoint of
/// its own.
const AT_ONCE: u32 = 8;

/// The seconds before each attempt.
const GAPS: [i32; 8] = [0, 5, 300, 1800, 7200, 18_000, 28_800, 28_800];

/// The longest a receiver can ask to be left alone.
const LONGEST_RETRY_AFTER: time::Duration = time::Duration::hours(8);

/// The most of an error the delivery log keeps, in characters.
const LONGEST_ERROR: usize = 300;

/// Sends deliveries. Clones share what they are sending.
#[derive(Clone)]
pub struct Deliverer {
    store: Store,
    secret_box: SecretBox,
    outbound: Outbound,
    /// By name: they are looked up again for each attempt.
    own: Arc<OwnAddresses>,
    deadline: Duration,
    sending: Arc<Semaphore>,
}

impl Deliverer {
    pub fn new(
        store: Store,
        secret_box: SecretBox,
        outbound: Outbound,
        own: Arc<OwnAddresses>,
        deadline: Duration,
    ) -> Self {
        Self {
            store,
            secret_box,
            outbound,
            own,
            deadline,
            sending: Arc::new(Semaphore::new(AT_ONCE as usize)),
        }
    }

    /// Starts sending what is due at `now`, the database's time, and doesn't
    /// wait for it.
    pub async fn run_due(&self, now: OffsetDateTime) -> Result<(), StoreError> {
        self.run_due_while(now, || true).await
    }

    /// [`run_due`](Self::run_due), which claims nothing more once `go_on` says
    /// no.
    pub async fn run_due_while(
        &self,
        now: OffsetDateTime,
        go_on: impl Fn() -> bool,
    ) -> Result<(), StoreError> {
        let began = Instant::now();
        while go_on() {
            let Ok(permit) = self.sending.clone().try_acquire_owned() else {
                return Ok(());
            };
            let started_at = now + began.elapsed();
            let Some(claim) = self.store.claim_delivery(started_at).await? else {
                return Ok(());
            };
            let deliverer = self.clone();
            tokio::spawn(async move {
                deliverer.deliver(&claim, started_at).await;
                drop(permit);
            });
        }
        Ok(())
    }

    /// Resolves once nothing is being sent.
    pub async fn idle(&self) {
        let _ = self.sending.acquire_many(AT_ONCE).await;
    }

    /// One attempt, and its result.
    async fn deliver(&self, claim: &Claim, started_at: OffsetDateTime) {
        let began = Instant::now();
        let answer = tokio::time::timeout(self.deadline, self.send(claim, started_at))
            .await
            .unwrap_or_else(|_| Err(format!("no answer within {:?}", self.deadline)));
        let duration = began.elapsed();
        let ended_at = started_at + duration;
        let (status, error, retry_after) = match answer {
            Ok(answer) => {
                let error = (300..400)
                    .contains(&answer.status)
                    .then(|| "redirects aren't followed".to_owned());
                (Some(answer.status), error, answer.retry_after)
            }
            Err(error) => (None, Some(one_line(&error)), None),
        };
        let retry_at = next_attempt(claim.attempt, jitter(), retry_after.as_deref(), ended_at);
        let attempt = Attempt {
            started_at,
            duration,
            status,
            error,
            retry_at,
        };
        match self.store.finish_attempt(claim, &attempt, ended_at).await {
            Ok(Some(DeliveryState::Failed)) => tracing::warn!(
                webhook = %claim.endpoint,
                delivery = %claim.delivery,
                attempts = claim.attempt,
                status,
                "a webhook delivery failed for good"
            ),
            Ok(_) => {}
            // The lease ends by itself, and the attempt is made again.
            Err(error) => tracing::error!(
                webhook = %claim.endpoint,
                delivery = %claim.delivery,
                %error,
                "a webhook attempt's result couldn't be stored"
            ),
        }
    }

    /// Sends the message as it is now. The status decides, so the answer's
    /// body is dropped unread.
    async fn send(&self, claim: &Claim, started_at: OffsetDateTime) -> Result<Answer, String> {
        let destination = claim.open(&self.secret_box)?;
        let url = &destination.url;
        // Whether it may be private is `open`'s to say, below: it judges the
        // addresses it connects to.
        reachable(url, true, &self.own).await?;
        let body = body(&claim.message).to_string().into_bytes();
        let id = claim.webhook_id.to_string();
        let timestamp = started_at.unix_timestamp();
        let signature = sign(&destination.secrets, &id, timestamp, &body);
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        for (name, value) in [
            ("webhook-id", id),
            ("webhook-timestamp", timestamp.to_string()),
            ("webhook-signature", signature),
        ] {
            let value = HeaderValue::try_from(value).map_err(|_| "a header can't be made")?;
            headers.insert(HeaderName::from_static(name), value);
        }
        let answer = self
            .outbound
            .open(
                Method::POST,
                url,
                claim.allow_private_network,
                headers,
                Some(body),
            )
            .await?;
        let retry_after = answer.headers.get(RETRY_AFTER);
        Ok(Answer {
            status: answer.status,
            retry_after: retry_after.and_then(|v| v.to_str().ok().map(str::to_owned)),
        })
    }
}

/// What counts of a receiver's answer.
struct Answer {
    status: u16,
    retry_after: Option<String>,
}

/// Whether messages may go to `url` now: its host resolves, to addresses that
/// may be used, and it isn't Sekisho itself. The error never holds the URL.
pub(crate) async fn reachable(
    url: &Url,
    allow_private: bool,
    own: &OwnAddresses,
) -> Result<(), String> {
    const OWN: &str = "it is one of Sekisho's own addresses";
    if is_own_address(url, &[], own) {
        return Err(OWN.to_owned());
    }
    let host = url.host().ok_or("the URL has no host")?.to_owned();
    let port = url.port_or_known_default().ok_or("the URL has no port")?;
    let addresses = resolve_checked(&host, port, allow_private).await?;
    let addresses: Vec<_> = addresses.iter().map(|a| a.ip()).collect();
    let own = OwnAddresses::resolve(own.urls.clone(), own.internal.clone()).await;
    if is_own_address(url, &addresses, &own) {
        return Err(OWN.to_owned());
    }
    Ok(())
}

/// An error for the delivery log. One of TLS may quote the receiver's
/// certificate, so its length and characters are the receiver's choice.
fn one_line(error: &str) -> String {
    error
        .chars()
        .take(LONGEST_ERROR)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// From -1 to 1, so that endpoints that failed together don't come back
/// together.
fn jitter() -> f64 {
    f64::from(u32::from_le_bytes(random_bytes())) / f64::from(u32::MAX) * 2.0 - 1.0
}

/// When to try again after `attempt` attempts, or `None` after the last.
///
/// `jitter`, from -1 to 1, moves the schedule's gap by up to 10 % either way.
/// `retry_after` is the answer's header: it is waited for when that is longer,
/// up to 8 hours, and ignored when it can't be read.
pub fn next_attempt(
    attempt: i16,
    jitter: f64,
    retry_after: Option<&str>,
    now: OffsetDateTime,
) -> Option<OffsetDateTime> {
    let gap = f64::from(*GAPS.get(usize::try_from(attempt).ok()?)?);
    let gap = time::Duration::seconds_f64(gap * (1.0 + jitter / 10.0));
    let asked = retry_after
        .and_then(|header| asked_wait(header, now))
        .map(|wait| wait.min(LONGEST_RETRY_AFTER));
    Some(now + asked.map_or(gap, |asked| asked.max(gap)))
}

/// The wait a `Retry-After` asks for: a number of seconds, or a date.
fn asked_wait(header: &str, now: OffsetDateTime) -> Option<time::Duration> {
    let header = header.trim();
    if !header.is_empty() && header.bytes().all(|b| b.is_ascii_digit()) {
        // One too long for a number is longer than any wait.
        return Some(time::Duration::seconds(header.parse().unwrap_or(i64::MAX)));
    }
    let at = OffsetDateTime::parse(header, &Rfc2822).ok()?;
    Some(at - now)
}

#[cfg(test)]
mod tests {
    use time::Duration;
    use time::macros::datetime;

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-28 12:00:00 UTC);

    fn wait(attempt: i16, jitter: f64, retry_after: Option<&str>) -> Option<Duration> {
        next_attempt(attempt, jitter, retry_after, NOW).map(|at| at - NOW)
    }

    #[test]
    fn each_gap_is_the_schedules_give_or_take_a_tenth() {
        let seconds = [0, 5, 300, 1800, 7200, 18_000, 28_800, 28_800];
        assert_eq!(seconds.iter().sum::<i64>(), 23 * 3600 + 35 * 60 + 5);
        for (attempt, gap) in (0..).zip(seconds) {
            for (jitter, tenths) in [(-1.0, 9), (0.0, 10), (1.0, 11)] {
                assert_eq!(
                    wait(attempt, jitter, None),
                    Some(Duration::milliseconds(gap * 100 * tenths)),
                    "attempt {attempt}, jitter {jitter}"
                );
            }
        }
    }

    #[test]
    fn nothing_follows_the_eighth_attempt() {
        assert_eq!(wait(8, 0.0, None), None);
        assert_eq!(wait(8, 0.0, Some("60")), None);
        assert_eq!(wait(9, 0.0, None), None);
    }

    #[test]
    fn a_longer_retry_after_is_waited_for() {
        let hours = |n| Some(Duration::hours(n));
        for (header, expected) in [
            // Shorter than the 30 minutes of the schedule.
            ("10", Some(Duration::minutes(30))),
            ("3600", hours(1)),
            (" 3600 ", hours(1)),
            ("28800", hours(8)),
            ("28801", hours(8)),
            ("99999999999999999999999999", hours(8)),
            ("Mon, 28 Dec 2026 13:00:00 GMT", hours(1)),
            ("Tue, 29 Dec 2026 12:00:00 GMT", hours(8)),
            ("Mon, 28 Dec 2026 11:00:00 GMT", Some(Duration::minutes(30))),
            ("soon", Some(Duration::minutes(30))),
            ("-3600", Some(Duration::minutes(30))),
            ("3600.5", Some(Duration::minutes(30))),
            ("", Some(Duration::minutes(30))),
        ] {
            assert_eq!(wait(3, 0.0, Some(header)), expected, "{header:?}");
        }
        // The schedule's own gap may be longer than 8 hours.
        let longest = Duration::minutes(8 * 60 + 48);
        assert_eq!(wait(7, 1.0, Some("99999")), Some(longest));
    }
}
