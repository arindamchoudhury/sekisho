//! MCP session IDs tied to the person who started the session (D263).
//!
//! agentgateway's session IDs don't say whose they are, so anyone who learns
//! one could use it. The gateway's response gets `~` and a MAC added to the
//! `mcp-session-id`; each request's is checked and removed. The MAC covers the
//! environment, the person and the ID, under a key derived from the subject
//! key. A person's own key and session share their sessions, since both are
//! the same person.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sekisho_core::mac::{hmac_sha256, same_bytes};
use sekisho_core::names::EnvName;
use sekisho_core::subject_token::SubjectKey;
use uuid::Uuid;

/// Tells this key's use from every other.
const LABEL: &str = "sekisho-mcp-session-binding";
/// How much of the HMAC is kept.
const MAC_LEN: usize = 16;
/// Between the gateway's ID and the MAC. IDs may hold it too: the last one
/// counts.
const SEPARATOR: char = '~';

fn mac(key: &SubjectKey, env: &EnvName, user: Uuid, session_id: &str) -> [u8; MAC_LEN] {
    // Neither name nor UUID holds a NUL, so no two inputs share a message.
    let message = format!("{env}\0{user}\0{session_id}");
    let full = hmac_sha256(&key.derive(LABEL), message.as_bytes());
    let mut kept = [0; MAC_LEN];
    kept.copy_from_slice(&full[..MAC_LEN]);
    kept
}

/// `<id>~<first 16 bytes of the HMAC, base64url>`.
pub fn bind(key: &SubjectKey, env: &EnvName, user: Uuid, session_id: &str) -> String {
    let mac = URL_SAFE_NO_PAD.encode(mac(key, env, user, session_id));
    format!("{session_id}{SEPARATOR}{mac}")
}

/// The ID `bound` wraps, if its MAC is this person's in this environment.
pub fn unbind<'a>(key: &SubjectKey, env: &EnvName, user: Uuid, bound: &'a str) -> Option<&'a str> {
    let (id, given) = bound.rsplit_once(SEPARATOR)?;
    let given = URL_SAFE_NO_PAD.decode(given).ok()?;
    (!id.is_empty() && same_bytes(&given, &mac(key, env, user, id))).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SubjectKey {
        SubjectKey::new([7; 32])
    }

    fn env(name: &str) -> EnvName {
        EnvName::parse(name).unwrap()
    }

    const ANA: Uuid = Uuid::from_u128(1);
    const BEN: Uuid = Uuid::from_u128(2);
    const ID: &str = "7c5f1e0a-2d54-4c8e-9a5a-5f0d2f1c9b11";

    #[test]
    fn a_bound_id_comes_back_for_its_person() {
        let bound = bind(&key(), &env("dev"), ANA, ID);
        assert_ne!(bound, ID);
        assert!(bound.starts_with(&format!("{ID}~")), "{bound}");
        assert_eq!(unbind(&key(), &env("dev"), ANA, &bound), Some(ID));
    }

    #[test]
    fn the_mac_is_16_bytes_of_base64url() {
        let bound = bind(&key(), &env("dev"), ANA, ID);
        let mac = bound.rsplit_once('~').unwrap().1;
        assert_eq!(mac.len(), 22, "{mac}");
        assert!(
            mac.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{mac}"
        );
    }

    #[test]
    fn another_person_another_environment_or_another_key_is_refused() {
        let bound = bind(&key(), &env("dev"), ANA, ID);
        assert_eq!(unbind(&key(), &env("dev"), BEN, &bound), None);
        assert_eq!(unbind(&key(), &env("prod"), ANA, &bound), None);
        assert_eq!(
            unbind(&SubjectKey::new([8; 32]), &env("dev"), ANA, &bound),
            None
        );
    }

    #[test]
    fn a_changed_id_or_a_changed_mac_is_refused() {
        let bound = bind(&key(), &env("dev"), ANA, ID);
        let (_, mac) = bound.rsplit_once('~').unwrap();
        assert_eq!(
            unbind(&key(), &env("dev"), ANA, &format!("x{ID}~{mac}")),
            None
        );
        assert_eq!(
            unbind(&key(), &env("dev"), ANA, &format!("{ID}~A{}", &mac[1..])),
            None
        );
    }

    #[test]
    fn a_cut_off_a_missing_or_an_empty_mac_is_refused() {
        let bound = bind(&key(), &env("dev"), ANA, ID);
        let (_, mac) = bound.rsplit_once('~').unwrap();
        for bad in [
            &bound[..bound.len() - 1],
            ID,
            &format!("{ID}~"),
            &format!("{ID}~{mac}A"),
            &format!("~{mac}"),
            "",
            "~",
        ] {
            assert_eq!(unbind(&key(), &env("dev"), ANA, bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_id_with_a_tilde_of_its_own_still_binds() {
        let bound = bind(&key(), &env("dev"), ANA, "a~b");
        assert_eq!(unbind(&key(), &env("dev"), ANA, &bound), Some("a~b"));
    }

    #[test]
    fn the_same_person_gets_the_same_binding_whoever_asks() {
        // The key and the session of one person are the same person here.
        assert_eq!(
            bind(&key(), &env("dev"), ANA, ID),
            bind(&key(), &env("dev"), ANA, ID)
        );
    }
}
