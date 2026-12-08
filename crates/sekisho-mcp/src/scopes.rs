//! Which scopes to ask a server for (D179).

use std::collections::BTreeSet;

use sekisho_store::ScopeCap;

pub const OFFLINE_ACCESS: &str = "offline_access";

/// The server asked for, or can't be signed in to without, more than the
/// cap allows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeyondCap {
    pub refused: Vec<String>,
    pub cap: Vec<String>,
}

/// The challenge's scopes, else the supported ones, plus those held, all
/// within the cap; sorted. `offline_access` only where offered, and outside
/// the cap's count. With nothing left, the cap itself is asked for, so a
/// capped server is never left to choose.
pub fn choose_scopes(
    challenge: Option<&[String]>,
    supported: &[String],
    held: &[String],
    cap: &ScopeCap,
    as_scopes: &[String],
) -> Result<Vec<String>, BeyondCap> {
    let offline = |list: &[String]| list.iter().any(|s| s == OFFLINE_ACCESS);
    let cap: Option<BTreeSet<&String>> = cap.0.as_ref().map(|c| c.iter().collect());
    let allowed = |s: &String| cap.as_ref().is_none_or(|c| c.contains(s));
    let challenged: Vec<&String> = challenge
        .unwrap_or_default()
        .iter()
        .filter(|s| *s != OFFLINE_ACCESS)
        .collect();
    let refused: Vec<String> = challenged
        .iter()
        .filter(|s| !allowed(s))
        .map(|s| (*s).clone())
        .collect();
    if !refused.is_empty() || cap.as_ref().is_some_and(BTreeSet::is_empty) {
        return Err(BeyondCap {
            refused,
            cap: cap.unwrap_or_default().into_iter().cloned().collect(),
        });
    }
    let asked = match challenge {
        Some(scopes) => scopes,
        None => supported,
    };
    let mut scopes: BTreeSet<String> = asked
        .iter()
        .chain(held)
        .filter(|s| *s != OFFLINE_ACCESS && allowed(s))
        .cloned()
        .collect();
    if scopes.is_empty() {
        scopes.extend(cap.iter().flatten().map(|s| (*s).clone()));
    }
    if offline(supported) || offline(as_scopes) {
        scopes.insert(OFFLINE_ACCESS.to_owned());
    }
    Ok(scopes.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    /// challenge, supported, held, cap, authorization server's, expected
    #[test]
    #[allow(clippy::type_complexity)]
    fn the_rules() {
        let table: &[(
            Option<&[&str]>,
            &[&str],
            &[&str],
            Option<&[&str]>,
            &[&str],
            Result<&[&str], &[&str]>,
        )] = &[
            // The challenge's, not everything supported.
            (
                Some(&["read"]),
                &["read", "write"],
                &[],
                None,
                &[],
                Ok(&["read"]),
            ),
            // Else what is supported.
            (
                None,
                &["write", "read"],
                &[],
                None,
                &[],
                Ok(&["read", "write"]),
            ),
            // Plus what is held.
            (
                Some(&["write"]),
                &[],
                &["read"],
                None,
                &[],
                Ok(&["read", "write"]),
            ),
            // Supported and held ones outside the cap are left out.
            (
                None,
                &["read", "admin"],
                &["old"],
                Some(&["read"]),
                &[],
                Ok(&["read"]),
            ),
            // A challenged scope outside it is refused.
            (
                Some(&["read", "admin"]),
                &[],
                &[],
                Some(&["read"]),
                &[],
                Err(&["admin"]),
            ),
            // Nothing asked for: the cap.
            (None, &[], &[], Some(&["b", "a"]), &[], Ok(&["a", "b"])),
            // Nothing left within the cap: the cap, never the server's default.
            (None, &["admin"], &[], Some(&["read"]), &[], Ok(&["read"])),
            // Nothing asked for and no cap.
            (None, &[], &[], None, &[], Ok(&[])),
            // offline_access is asked for when offered, whatever the cap,
            // by the resource or the authorization server.
            (
                None,
                &["read"],
                &[],
                Some(&["read"]),
                &["offline_access"],
                Ok(&["offline_access", "read"]),
            ),
            (
                None,
                &["read", "offline_access"],
                &[],
                Some(&["read"]),
                &[],
                Ok(&["offline_access", "read"]),
            ),
            (
                Some(&["offline_access"]),
                &[],
                &[],
                Some(&["read"]),
                &["offline_access"],
                Ok(&["offline_access", "read"]),
            ),
            // And never when not offered.
            (
                Some(&["offline_access", "read"]),
                &[],
                &["offline_access"],
                None,
                &[],
                Ok(&["read"]),
            ),
            // An empty cap lets nobody connect.
            (None, &["read"], &[], Some(&[]), &[], Err(&[])),
            (Some(&["read"]), &[], &[], Some(&[]), &[], Err(&["read"])),
        ];
        for (i, (challenge, supported, held, cap, server, expected)) in table.iter().enumerate() {
            let challenge = challenge.map(s);
            let cap = ScopeCap(cap.map(|c| {
                let mut c = s(c);
                c.sort();
                c
            }));
            let got = choose_scopes(
                challenge.as_deref(),
                &s(supported),
                &s(held),
                &cap,
                &s(server),
            );
            let expected = match expected {
                Ok(scopes) => Ok(s(scopes)),
                Err(refused) => Err(BeyondCap {
                    refused: s(refused),
                    cap: cap.0.clone().unwrap_or_default(),
                }),
            };
            assert_eq!(got, expected, "row {i}");
        }
    }
}
