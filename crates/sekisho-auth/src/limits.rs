//! Limits on the routes anyone may call: registration (D253), and device
//! codes and the token endpoint (D404, RFC 8628 section 5.1). They are per
//! client address and kept in memory, so each replica has its own.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Mutex;

use axum::http::{StatusCode, header};
use axum::response::Response;
use sekisho_core::client_address::one_client;
use time::{Duration, OffsetDateTime};

use crate::tokens::oauth_error;

/// A burst, then one every so many seconds.
type Allowance = (u32, u32);

/// Registrations of one address.
const REGISTRATION: Allowance = (80, 10);
/// Valid registrations of everyone together.
const REGISTERED: Allowance = (300, 5);
/// New device codes of one address: 200 people of an office can start at
/// once, and one address holds at most about 400 live codes.
const NEW_DEVICE: Allowance = (200, 3);
/// Requests of one address the token endpoint refuses: a morning of expired
/// sessions in an office, then about a millisecond of signature checks a
/// second.
const TOKEN_FAILURE: Allowance = (300, 1);
/// Wrong user codes of one address: 50 in a code's 10 minutes, of 20^8.
const WRONG_CODE: Allowance = (30, 30);
/// Past this many addresses, those with a full allowance are forgotten.
const MAX_ADDRESSES: usize = 10_000;

/// Every limit of one replica.
pub(crate) struct Limits {
    pub registration: PerClient,
    pub registered: Total,
    pub new_device: PerClient,
    /// Held while a request is answered, and kept only if it failed by its
    /// own fault. So more than the burst in the same moment are refused too.
    pub token_failure: PerClient,
    /// Taken before a code is looked up, and given back if it was right.
    pub wrong_code: PerClient,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            registration: PerClient::new(REGISTRATION),
            registered: Total {
                allowance: REGISTERED,
                full: Mutex::default(),
            },
            new_device: PerClient::new(NEW_DEVICE),
            token_failure: PerClient::new(TOKEN_FAILURE),
            wrong_code: PerClient::new(WRONG_CODE),
        }
    }
}

/// Takes one from the allowance full at `full`, a token bucket kept as one
/// time, or says in how many seconds there is one to take.
fn take(
    full: Option<OffsetDateTime>,
    (burst, every): Allowance,
    now: OffsetDateTime,
) -> Result<OffsetDateTime, i64> {
    let every = Duration::seconds(every.into());
    let next = full.unwrap_or(now).max(now) + every;
    let over = next - now - every * burst;
    if over.is_positive() {
        return Err((over.as_seconds_f64().ceil() as i64).max(1));
    }
    Ok(next)
}

/// One allowance for everyone.
pub(crate) struct Total {
    allowance: Allowance,
    full: Mutex<Option<OffsetDateTime>>,
}

impl Total {
    pub fn take(&self, now: OffsetDateTime) -> Result<(), i64> {
        let mut full = self.full.lock().unwrap_or_else(|e| e.into_inner());
        *full = Some(take(*full, self.allowance, now)?);
        Ok(())
    }
}

/// An allowance for each client address, an IPv6 one's whole /64.
pub(crate) struct PerClient {
    allowance: Allowance,
    used: Mutex<Used>,
}

struct Used {
    /// When each address's allowance is next full.
    full: HashMap<IpAddr, OffsetDateTime>,
    /// At how many addresses the full ones are next forgotten.
    forget_at: usize,
}

/// The client an allowance belongs to. Requests served without connection
/// information share one.
fn client(address: Option<IpAddr>) -> IpAddr {
    one_client(address.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)))
}

impl PerClient {
    fn new(allowance: Allowance) -> Self {
        Self {
            allowance,
            used: Mutex::new(Used {
                full: HashMap::new(),
                forget_at: MAX_ADDRESSES,
            }),
        }
    }

    /// Takes one, or says in how many seconds there is one to take.
    pub fn take(&self, address: Option<IpAddr>, now: OffsetDateTime) -> Result<(), i64> {
        let client = client(address);
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        let next = take(used.full.get(&client).copied(), self.allowance, now)?;
        used.full.insert(client, next);
        if used.full.len() > used.forget_at {
            used.full.retain(|_, full| *full > now);
            // Twice what is left, so that many addresses at once don't make
            // every request look at all of them.
            used.forget_at = MAX_ADDRESSES.max(used.full.len() * 2);
        }
        Ok(())
    }

    /// Takes one that is given back unless it is kept.
    pub fn hold(&self, address: Option<IpAddr>, now: OffsetDateTime) -> Result<Held<'_>, i64> {
        self.take(address, now)?;
        Ok(Held {
            limit: self,
            address,
        })
    }

    /// Gives back what [`Self::take`] took.
    pub fn give_back(&self, address: Option<IpAddr>) {
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        // Never more than the burst: a time that has passed means full. If
        // it was full again meanwhile, this undoes another request's take.
        if let Some(full) = used.full.get_mut(&client(address)) {
            *full -= Duration::seconds(self.allowance.1.into());
        }
    }
}

/// One taken from an allowance, given back when dropped: also when the
/// client hangs up, which drops the work on its request.
pub(crate) struct Held<'a> {
    limit: &'a PerClient,
    address: Option<IpAddr>,
}

impl Held<'_> {
    /// Uses it up.
    pub fn keep(self) {
        std::mem::forget(self);
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.limit.give_back(self.address);
    }
}

/// 429 with `Retry-After`, as `error`.
pub(crate) fn too_many(error: &str, description: &str, seconds: i64) -> Response {
    retry_after(
        oauth_error(StatusCode::TOO_MANY_REQUESTS, error, Some(description)),
        seconds,
    )
}

pub(crate) fn retry_after(mut response: Response, seconds: i64) -> Response {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, seconds.into());
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn address(n: u32) -> Option<IpAddr> {
        Some(IpAddr::V4(Ipv4Addr::from_bits(n)))
    }

    #[test]
    fn what_is_given_back_can_be_taken_again_and_no_more() {
        let limit = PerClient::new((2, 10));
        for _ in 0..5 {
            limit.take(address(1), NOW).unwrap();
            limit.give_back(address(1));
        }
        limit.take(address(1), NOW).unwrap();
        limit.take(address(1), NOW).unwrap();
        assert_eq!(limit.take(address(1), NOW), Err(10));
        // Given back long after it had refilled: still only the burst.
        let later = NOW + Duration::hours(1);
        limit.give_back(address(1));
        limit.take(address(1), later).unwrap();
        limit.take(address(1), later).unwrap();
        assert_eq!(limit.take(address(1), later), Err(10));
    }

    #[test]
    fn addresses_with_a_full_allowance_are_forgotten() {
        let limit = PerClient::new((2, 10));
        let many = MAX_ADDRESSES as u32;
        for n in 0..many {
            limit.take(address(n), NOW).unwrap();
        }
        let later = NOW + Duration::seconds(10);
        limit.take(address(many), later).unwrap();
        let used = limit.used.lock().unwrap();
        assert_eq!((used.full.len(), used.forget_at), (1, MAX_ADDRESSES));
    }

    #[test]
    fn an_address_that_used_some_is_kept_however_many_there_are() {
        let limit = PerClient::new((1, 10));
        let many = 2 * MAX_ADDRESSES as u32;
        for n in 0..many {
            limit.take(address(n), NOW).unwrap();
        }
        assert_eq!(limit.take(address(0), NOW), Err(10));
        assert_eq!(limit.used.lock().unwrap().full.len(), many as usize);
    }
}
