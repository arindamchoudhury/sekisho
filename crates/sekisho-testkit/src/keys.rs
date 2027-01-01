//! Ends for test keys.

use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

/// A month from now, for a person's key that only has to work: one with no
/// end is refused unless an admin lifts the limit (D405).
pub fn in_a_month() -> Option<OffsetDateTime> {
    Some(OffsetDateTime::now_utc() + Duration::days(30))
}

/// [`in_a_month`] as a request's `expires_at`.
pub fn in_a_month_text() -> String {
    let at = in_a_month().expect("an end");
    at.format(&Rfc3339).expect("times format")
}
