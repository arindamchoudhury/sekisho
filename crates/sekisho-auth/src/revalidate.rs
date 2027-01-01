//! Asking Dex about a person again: Sekisho replays their one Dex refresh
//! token, and through it Dex asks the identity provider.
//!
//! Dex keeps one refresh token per person and rotates it on every use, so
//! the replay happens under the token's row lock (two refreshes never show
//! Dex the same token) and on a task of its own: a client that hangs up
//! while Dex answers can't make Sekisho lose the token Dex rotated to.
//!
//! A sign-in replaces that token at Dex a moment before Sekisho can store the
//! new one, and Dex refuses a replaced token just as it refuses a revoked one.
//! So a refusal is believed only once the sign-ins that were waiting for Dex
//! are over and the refused token is still the one stored, or none is.
//!
//! Only Dex's refusal ends sessions. Dex not answering, or failing on its
//! side, changes nothing.
//!
//! Locks are taken in one order, as everywhere: the person's row, then their
//! sessions, then their Dex token. A refresh holds its session's row while
//! Dex answers, so it stores what Dex said about the person only after
//! letting the session go.

use std::time::Duration;

use sekisho_core::audit::AuditContext;
use sekisho_store::{
    Confirmation, DEX_EXCHANGE_LIMIT, DexTokenSeen, RefreshLock, SignIn, StoreError,
};
use tokio::time::{Instant, sleep, timeout};
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::AuthState;
use crate::dex::{DEX_TIMEOUT, DexError, DexIdentity};

/// How often a refusal looks whether the sign-ins it waits for are over.
const EXCHANGE_POLL: Duration = Duration::from_millis(100);

/// How long a refresh waits for them. It holds its session's row meanwhile,
/// which disabling or offboarding the person waits for, and the sign-in may in
/// turn wait for that. Past it the client is asked to try again.
const REFRESH_WAITS: Duration = Duration::from_secs(5);

/// A token is shown to Dex only this soon after a re-check began. A refresh
/// needs its session's transaction afterwards, which PostgreSQL ends after 60
/// idle seconds: 20, then two tries at Dex, stay within it.
const REPLAY_WITHIN: Duration = Duration::from_secs(20);

const _: () = assert!(
    DEX_EXCHANGE_LIMIT.as_secs() > DEX_TIMEOUT.as_secs(),
    "a sign-in counts as pending for as long as Dex may take"
);
const _: () = assert!(
    REPLAY_WITHIN.as_secs() + 2 * DEX_TIMEOUT.as_secs() < 60,
    "a re-check ends before its session's transaction does"
);

/// Why a person couldn't be confirmed at Dex.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Revalidation {
    /// Dex refused them, or Sekisho holds no Dex token for them: every
    /// session of theirs has ended, and their keys are invalid until they
    /// sign in again.
    #[error("Dex refused the person")]
    Refused,
    /// The user is disabled (or gone); nothing was asked of Dex.
    #[error("the user is disabled")]
    Disabled,
    /// Dex couldn't be reached or didn't answer within [`DEX_TIMEOUT`];
    /// nothing changed.
    #[error("Dex couldn't be reached")]
    Unreachable,
    /// Dex answered with a failure of its own (including, in Dex v2.46.1, a
    /// connector's refusal) or an answer that failed Sekisho's checks, or a
    /// refusal couldn't be settled while the person may be signing in;
    /// nothing changed.
    #[error("Dex failed")]
    Unavailable,
    /// Sekisho's database failed.
    #[error("Sekisho's database failed")]
    Internal,
}

/// Who Dex says signed in, as the store records it.
pub(crate) fn sign_in_of(identity: &DexIdentity) -> SignIn {
    SignIn {
        subject: identity.subject.clone(),
        email: identity.email.clone(),
        name: identity.name.clone(),
        groups: identity.groups.clone(),
        connector_id: identity.connector_id.clone(),
        connector_user_id: identity.connector_user_id.clone(),
    }
}

fn internal(e: StoreError) -> Revalidation {
    error!(error = %e, "the store failed while re-checking a person at Dex");
    Revalidation::Internal
}

/// Re-checks `user` at Dex: replays their Dex token, stores the token Dex
/// rotated to and the identity it answered with. A refusal ends every
/// session of the user and marks them refused at the identity provider.
pub async fn revalidate(state: &AuthState, user: Uuid) -> Result<(), Revalidation> {
    let state = state.clone();
    on_task(user, async move {
        let (_, identity) = conclude(&state, user, None).await?;
        confirm(&state, user, &identity).await
    })
    .await
}

/// [`revalidate`] for a refresh holding its session's row. Dex's answer
/// comes back with the lock, to be stored with [`record`] once the lock is
/// committed: storing it locks the person's row, which disabling,
/// offboarding and refusals lock before their sessions. If the person isn't
/// confirmed the lock is gone: a refusal has ended the session with the
/// person's others, a disabled user has ended it, and anything else changed
/// nothing.
pub(crate) async fn revalidate_session(
    state: &AuthState,
    lock: RefreshLock,
) -> Result<(RefreshLock, DexIdentity), Revalidation> {
    let user = lock.session().user_id;
    let state = state.clone();
    let (held, identity) = on_task(
        user,
        async move { conclude(&state, user, Some(lock)).await },
    )
    .await?;
    Ok((held.ok_or(Revalidation::Internal)?, identity))
}

/// Stores the identity Dex confirmed for a refresh, on a task of its own so
/// that a client hanging up can't undo it. Call it only once the refresh's
/// session lock is committed.
pub(crate) async fn record(
    state: &AuthState,
    user: Uuid,
    identity: DexIdentity,
) -> Result<(), Revalidation> {
    let state = state.clone();
    on_task(user, async move { confirm(&state, user, &identity).await }).await
}

/// Runs `check` on a task of its own, which finishes even if the caller's
/// future is dropped. A session lock it hands back then is dropped with the
/// task's output, which rolls it back.
async fn on_task<T: Send + 'static>(
    user: Uuid,
    check: impl Future<Output = Result<T, Revalidation>> + Send + 'static,
) -> Result<T, Revalidation> {
    tokio::spawn(check).await.unwrap_or_else(|e| {
        error!(%user, error = %e, "the re-check at Dex failed");
        Err(Revalidation::Internal)
    })
}

/// What asking Dex came to, when it didn't confirm the person.
enum NotConfirmed {
    /// Dex refused the token stored then, or none was.
    Refused(DexTokenSeen),
    /// Anything else; never [`Revalidation::Refused`].
    Other(Revalidation),
}

impl From<StoreError> for NotConfirmed {
    fn from(e: StoreError) -> Self {
        Self::Other(internal(e))
    }
}

/// Asks Dex, then records what a refusal or a disabled user means.
async fn conclude(
    state: &AuthState,
    user: Uuid,
    mut held: Option<RefreshLock>,
) -> Result<(Option<RefreshLock>, DexIdentity), Revalidation> {
    let system = AuditContext::system();
    // A refusal can be out of date by the time it is recorded. The daily check
    // then asks again; a refresh has let go of its session, so its client does.
    let (tries, wait) = match held {
        Some(_) => (1, REFRESH_WAITS),
        None => (2, DEX_EXCHANGE_LIMIT),
    };
    for _ in 0..tries {
        let seen = match ask_dex(state, user, wait).await {
            Ok(identity) => return Ok((held, identity)),
            Err(NotConfirmed::Refused(seen)) => seen,
            Err(NotConfirmed::Other(Revalidation::Disabled)) => {
                if let Some(mut lock) = held.take() {
                    lock.end("disabled", state.now(), &system)
                        .await
                        .map_err(internal)?;
                    lock.commit().await.map_err(internal)?;
                }
                return Err(Revalidation::Disabled);
            }
            Err(NotConfirmed::Other(e)) => return Err(e),
        };
        // Let go of the held session first: the refusal ends it with the
        // others, after locking the person, or ends none of them.
        drop(held.take());
        if state
            .store
            .mark_idp_refused(user, &seen, state.now(), &system)
            .await
            .map_err(internal)?
        {
            warn!(%user, "Dex refused the person: their sessions have ended and their keys are invalid");
            return Err(Revalidation::Refused);
        }
        info!(%user, "Dex's refusal was out of date before it was recorded; it doesn't count");
    }
    Err(Revalidation::Unavailable)
}

/// Stores the identity Dex answered with, unless the person was disabled or
/// refused meanwhile. Never while one of their sessions' rows is held.
async fn confirm(
    state: &AuthState,
    user: Uuid,
    identity: &DexIdentity,
) -> Result<(), Revalidation> {
    match state
        .store
        .confirm_identity(&user, &sign_in_of(identity), state.now())
        .await
    {
        Ok(Confirmation::Confirmed) => Ok(()),
        Ok(Confirmation::Disabled) => Err(Revalidation::Disabled),
        Ok(Confirmation::Refused) => {
            info!(%user, "the person was refused at the identity provider meanwhile");
            Err(Revalidation::Refused)
        }
        Ok(Confirmation::OtherSubject) => {
            error!(%user, "Dex answered a refresh with another subject");
            Err(Revalidation::Internal)
        }
        Err(e) => Err(internal(e)),
    }
}

/// Replays the user's Dex token under its lock, and stores the rotated
/// token (committed before anything else can fail). Says they are refused only
/// when no sign-in could have replaced the token Dex refused; it waits up to
/// `wait` to know.
async fn ask_dex(
    state: &AuthState,
    user: Uuid,
    wait: Duration,
) -> Result<DexIdentity, NotConfirmed> {
    let started = Instant::now();
    let account = match state.store.user(&user).await {
        Ok(account) => account,
        Err(StoreError::NotFound) => return Err(NotConfirmed::Other(Revalidation::Disabled)),
        Err(e) => return Err(e.into()),
    };
    if account.disabled_at.is_some() {
        return Err(NotConfirmed::Other(Revalidation::Disabled));
    }
    // What was stored when Dex refused it, if it did.
    let mut refused: Option<DexTokenSeen> = None;
    loop {
        let mut lock = state.store.lock_dex_token(&state.secret_box, user).await?;
        if let Some(seen) = refused.take()
            && seen.same_token(lock.seen())
        {
            return Err(NotConfirmed::Refused(seen));
        }
        if started.elapsed() > REPLAY_WITHIN {
            warn!(%user, "no time was left to ask Dex about the person");
            return Err(NotConfirmed::Other(Revalidation::Unavailable));
        }
        let answer = match lock.token() {
            Some(token) => replay_twice(state, user, token).await,
            None => Err(DexError::Refused("Sekisho holds no token".to_owned())),
        };
        match answer {
            Ok(identity) => {
                // Dex has rotated its token: keep the new one before anything
                // else.
                if let Some(next) = &identity.refresh_token {
                    lock.replace(next).await?;
                }
                lock.commit().await?;
                return Ok(identity);
            }
            Err(DexError::Refused(why)) => {
                // A sign-in may have replaced the token at Dex, and not have
                // stored the new one yet: look again once it has.
                info!(%user, %why, "the person's refresh token was refused; looking again");
                refused = Some(lock.seen().clone());
                drop(lock);
                if !exchanges_over(state, wait).await? {
                    warn!(%user, "a sign-in at Dex takes long; the refusal isn't settled");
                    return Err(NotConfirmed::Other(Revalidation::Unavailable));
                }
            }
            Err(e @ (DexError::Unreachable(_) | DexError::NoAnswer(_))) => {
                warn!(%user, error = %e, "Dex couldn't be asked about the person");
                return Err(NotConfirmed::Other(Revalidation::Unreachable));
            }
            Err(e @ (DexError::Unavailable(_) | DexError::Invalid(_))) => {
                warn!(%user, error = %e, "Dex failed while asked about the person");
                return Err(NotConfirmed::Other(Revalidation::Unavailable));
            }
        }
    }
}

/// Waits until every sign-in now waiting for Dex has stored its token, failed
/// or run out ([`DEX_EXCHANGE_LIMIT`]); false when `wait` passed first. A
/// sign-in that replaced a token Dex has already refused was noted before Dex
/// was asked, so it is among them or over; later ones don't matter. Takes a
/// connection only to look.
async fn exchanges_over(state: &AuthState, wait: Duration) -> Result<bool, StoreError> {
    let pending = state.store.pending_dex_exchanges().await?;
    if pending.is_empty() {
        return Ok(true);
    }
    let started = Instant::now();
    while state.store.any_dex_exchange_pending(&pending).await? {
        // One look more, so that waiting for the limit sees them run out.
        if started.elapsed() > wait + EXCHANGE_POLL {
            return Ok(false);
        }
        sleep(EXCHANGE_POLL).await;
    }
    Ok(true)
}

/// [`replay`], once more if the answer didn't arrive. Dex may have rotated the
/// token before its answer was lost. Asked again within its reuse interval, Dex
/// hands back the token it rotated to; later, it would refuse this one.
async fn replay_twice(state: &AuthState, user: Uuid, token: &str) -> Result<DexIdentity, DexError> {
    let answer = replay(state, token).await;
    if let Err(e @ DexError::Unreachable(_)) = &answer {
        warn!(%user, error = %e, "Dex's answer about the person didn't arrive; asking again");
        return replay(state, token).await;
    }
    answer
}

/// One refresh at Dex, within [`DEX_TIMEOUT`]: no answer by then is
/// [`DexError::Unreachable`].
async fn replay(state: &AuthState, token: &str) -> Result<DexIdentity, DexError> {
    timeout(DEX_TIMEOUT, state.dex.refresh(token))
        .await
        .unwrap_or_else(|_| {
            Err(DexError::Unreachable(format!(
                "no answer within {DEX_TIMEOUT:?}"
            )))
        })
}
