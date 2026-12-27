//! Audit keys (D383): `sekaudit_<id>_<secret>` tokens for a program that only
//! reads the audit, such as a SIEM.
//!
//! They are made and checked as environment keys are ([`crate::keys`]) and
//! are a kind of their own: neither parses as the other, so no route that
//! takes one can take the other by mistake.

use std::fmt;

use time::Duration;

use crate::keys::{is_key_id, new_token, split_token};

const PREFIX: &str = "sekaudit_";

/// How long a key lasts when its maker doesn't say.
pub const AUDIT_KEY_LIFE: Duration = Duration::days(90);

/// The longest a key may last. Longer than an agent's: it only reads, and a
/// SIEM that stops unnoticed is a gap in monitoring.
pub const AUDIT_KEY_MAX_LIFE: Duration = Duration::days(365);

/// An audit key's public id: 12 characters, as an environment key's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AuditKeyId(String);

impl AuditKeyId {
    pub fn parse(s: &str) -> Option<Self> {
        is_key_id(s).then(|| Self(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AuditKeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A newly made audit key. Give `token` to its maker once and store only
/// `secret_sha256`.
pub struct GeneratedAuditKey {
    pub id: AuditKeyId,
    pub token: String,
    pub secret_sha256: [u8; 32],
}

/// Shows the id only, so a stray log line never carries the token.
impl fmt::Debug for GeneratedAuditKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedAuditKey")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

pub fn generate_audit_key() -> GeneratedAuditKey {
    let (id, token, secret_sha256) = new_token(PREFIX);
    GeneratedAuditKey {
        id: AuditKeyId(id),
        token,
        secret_sha256,
    }
}

/// Splits `sekaudit_<id>_<secret>` into its id and secret; anything else is
/// `None`, as for [`crate::keys::parse_token`].
pub fn parse_audit_token(token: &str) -> Option<(AuditKeyId, String)> {
    let (id, secret) = split_token(PREFIX, token)?;
    Some((AuditKeyId(id.to_owned()), secret.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{generate_key, hash_secret, parse_token, verify_secret};

    const ID: &str = "abcdefghijk2";
    const SECRET: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    #[test]
    fn an_audit_token_round_trips() {
        let k = generate_audit_key();
        let (id, secret) = parse_audit_token(&k.token).unwrap();
        assert_eq!(id, k.id);
        assert_eq!(k.token, format!("sekaudit_{id}_{secret}"));
        assert_eq!((id.as_str().len(), secret.len()), (12, 43));
        assert_eq!(k.secret_sha256, hash_secret(&secret));
        assert!(verify_secret(&secret, &k.secret_sha256));
        assert!(!verify_secret("wrong", &k.secret_sha256));
        assert_eq!(AuditKeyId::parse(&id.to_string()), Some(id));
        let other = generate_audit_key();
        assert_ne!(other.id, k.id);
        assert_ne!(other.token, k.token);
    }

    #[test]
    fn neither_kind_of_key_parses_as_the_other() {
        assert!(parse_token(&generate_audit_key().token).is_none());
        assert!(parse_audit_token(&generate_key().token).is_none());
    }

    #[test]
    fn a_malformed_audit_token_is_none() {
        let ok = format!("sekaudit_{ID}_{SECRET}");
        assert!(parse_audit_token(&ok).is_some());
        for bad in [
            String::new(),
            "sekaudit_".to_owned(),
            "sekaudit_short_secret!".to_owned(),
            format!("Bearer {ok}"),
            format!("{ok} "),
            format!("{ok}\n"),
            format!("SEKAUDIT_{ID}_{SECRET}"),
            format!("ekaudit_{ID}_{SECRET}"),
            format!("sekaudit_{}_{SECRET}", ID.to_uppercase()),
            format!("sekaudit_abcdefghijk1_{SECRET}"), // 1 is not base32
            format!("sekaudit_abcdefghijk_{SECRET}"),  // 11-char id
            format!("sekaudit_{ID}{SECRET}"),          // missing separator
            format!("sekaudit_{ID}_{}", &SECRET[1..]), // 42-char secret
            format!("sekaudit_{ID}_{SECRET}A"),        // 44-char secret
            format!("sekaudit_{ID}_{}+", &SECRET[1..]), // '+' is not base64url
        ] {
            assert!(parse_audit_token(&bad).is_none(), "{bad:?}");
        }
        let secret = "ab_cd-ef_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let (id, got) = parse_audit_token(&format!("sekaudit_{ID}_{secret}")).unwrap();
        assert_eq!((id.as_str(), got.as_str()), (ID, secret));
    }

    #[test]
    fn an_audit_key_never_prints_its_secret() {
        let k = generate_audit_key();
        let (_, secret) = parse_audit_token(&k.token).unwrap();
        let shown = format!("{k:?}");
        assert!(shown.contains(k.id.as_str()), "{shown}");
        assert!(!shown.contains(&secret), "{shown}");
        assert!(!shown.contains("secret_sha256"), "{shown}");
    }
}
