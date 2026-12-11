"""Fix for Task 7: Dex's errors at the callback mean what they say. Only
access_denied refuses; temporarily_unavailable and any other error are
failures a client (or the person at the device page) may retry."""

OAUTH = 'crates/sekisho-auth/src/oauth.rs'
DEVICE = 'crates/sekisho-auth/src/device.rs'


def edit(path, pairs):
    s = open(path, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old)
        s = s.replace(old, new)
    open(path, 'w', encoding='utf-8', newline='\n').write(s)


edit(OAUTH, [
    ("""/// Whether this browser holds the cookie the sign-in with this `nonce` set.""",
     """/// What Dex sent back to the callback (RFC 6749 section 4.1.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DexAnswer<'a> {
    /// A code to exchange.
    Code(&'a str),
    /// `access_denied`: the person, or their identity provider, said no.
    Refused,
    /// `temporarily_unavailable`: Dex can't finish now.
    Unavailable,
    /// Any other error, or neither a code nor an error: Dex failed, or
    /// Sekisho's request to it did. Never the client's fault.
    Failed,
}

impl<'a> DexAnswer<'a> {
    fn of(params: &'a Params) -> Self {
        match params.get("error") {
            Some("access_denied") => Self::Refused,
            Some("temporarily_unavailable") => Self::Unavailable,
            Some(error) => {
                // Dex's own codes only: the value comes through the browser.
                const CODES: [&str; 5] = [
                    "invalid_request",
                    "unauthorized_client",
                    "unsupported_response_type",
                    "invalid_scope",
                    "server_error",
                ];
                let error = CODES.into_iter().find(|c| *c == error).unwrap_or("another error");
                warn!(%error, "Dex answered a sign-in with an error");
                Self::Failed
            }
            None => params.get("code").map_or_else(
                || {
                    warn!("Dex answered a sign-in with neither a code nor an error");
                    Self::Failed
                },
                Self::Code,
            ),
        }
    }
}

/// Whether this browser holds the cookie the sign-in with this `nonce` set."""),
    ("""    let dex_code = if params.get("error").is_some() {
        info!("Dex answered a sign-in with an error");
        None
    } else {
        params.get("code")
    };
""", """    let answer = DexAnswer::of(params);
"""),
    ("""            return device::finish(state, dex_code, request.dex_verifier, request.nonce, found)
                .await;""",
     """            return device::finish(state, answer, request.dex_verifier, request.nonce, found)
                .await;"""),
    ("""    let Some(dex_code) = dex_code else {
        return back(&[("error", "access_denied")]);
    };""",
     """    let dex_code = match answer {
        DexAnswer::Code(code) => code,
        DexAnswer::Refused => return back(&[("error", "access_denied")]),
        DexAnswer::Unavailable => return back(&[("error", "temporarily_unavailable")]),
        DexAnswer::Failed => return back(&[("error", "server_error")]),
    };"""),
])

edit(DEVICE, [
    ("use crate::oauth::{Params, finish_sign_in, to_dex};",
     "use crate::oauth::{DexAnswer, Params, finish_sign_in, to_dex};"),
    ("""/// The callback for a device: Dex's code (`None` when Dex answered with an
/// error) exchanged, and the device approved, on a task the browser can't
/// cancel.
pub(crate) async fn finish(
    state: &AuthState,
    dex_code: Option<&str>,
    dex_verifier: String,
    nonce: String,
    device: Device,
) -> Response {
    if device.expires_at <= state.now() {
        return unknown_code(state);
    }
    let Some(dex_code) = dex_code else {
        return match state.store.deny_device(&device).await {
            Ok(_) => cancelled(),
            Err(e) => database_failed(&e),
        };
    };""",
     """/// The callback for a device: Dex's code exchanged and the device approved,
/// on a task the browser can't cancel. Only Dex's refusal denies the
/// device (RFC 8628's `access_denied`); when Dex fails, the code stays
/// usable and the person can enter it again.
pub(crate) async fn finish(
    state: &AuthState,
    answer: DexAnswer<'_>,
    dex_verifier: String,
    nonce: String,
    device: Device,
) -> Response {
    if device.expires_at <= state.now() {
        return unknown_code(state);
    }
    let dex_code = match answer {
        DexAnswer::Code(code) => code,
        DexAnswer::Refused => {
            return match state.store.deny_device(&device).await {
                Ok(_) => cancelled(),
                Err(e) => database_failed(&e),
            };
        }
        DexAnswer::Unavailable => {
            return pages::error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Try again",
                "The sign-in service is busy right now. Enter the code again in a minute.",
            );
        }
        DexAnswer::Failed => {
            return pages::error(
                StatusCode::BAD_GATEWAY,
                "Try again",
                "The sign-in service couldn't finish the sign-in. Enter the code again.",
            );
        }
    };"""),
])
print('fixed')
