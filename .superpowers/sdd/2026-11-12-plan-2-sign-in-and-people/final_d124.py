"""Final review, D124: identity providers' groups are named
<connector>/<group>; admin and access groups name a Sekisho group or one."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:70])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-core/src/access.rs', [
    ('''use std::collections::BTreeSet;
''', '''use std::collections::BTreeSet;

use crate::names::{ConnectorId, GroupName};

/// What may name a group in an environment's access groups or in
/// `SEKISHO_ADMIN_GROUPS`.
pub const GROUP_RULE: &str = "name a Sekisho group (1-63 lowercase letters, digits or hyphens) \\
     or an identity provider's group as <connector>/<group>, such as github/acme:platform";

/// An identity provider's group as Sekisho names it: `<connector>/<group>`,
/// such as `github/acme:platform`. Neither a connector's ID nor a Sekisho
/// group's name holds a `/`, so an identity provider's group can never stand
/// in for a Sekisho group, or for another connector's group of the same name.
pub fn idp_group(connector: &str, group: &str) -> String {
    format!("{connector}/{group}")
}

/// Whether `name` names a Sekisho group, or an identity provider's group as
/// [`idp_group`] names it.
pub fn is_group_reference(name: &str) -> bool {
    match name.split_once('/') {
        None => GroupName::parse(name).is_ok(),
        Some((connector, group)) => {
            ConnectorId::parse(connector).is_ok()
                && !group.is_empty()
                && group.trim() == group
                && !group.chars().any(char::is_control)
        }
    }
}
'''),
    ('''#[cfg(test)]
mod tests {
    use super::*;
''', '''#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_are_sekisho_s_or_named_by_connector() {
        assert_eq!(idp_group("github", "acme:eng"), "github/acme:eng");
        for good in [
            "eng",
            "data-team",
            "github/acme:eng",
            "gitlab/acme/ops",
            "okta/Eng Team",
        ] {
            assert!(is_group_reference(good), "{good:?}");
        }
        for bad in [
            "",
            "acme:eng",
            "Eng",
            "/eng",
            "github/",
            "github/ eng",
            "GitHub/eng",
            "local/eng",
            "github/a\\nb",
        ] {
            assert!(!is_group_reference(bad), "{bad:?}");
        }
    }
'''),
])

edit('crates/sekisho-core/src/names.rs', [
    ('''    /// A Sekisho group's name. Identity providers' groups are plain strings;
    /// only groups made in Sekisho follow this rule.''', '''    /// A Sekisho group's name. Identity providers' groups don't follow this
    /// rule: Sekisho names them `<connector>/<group>`
    /// ([`crate::access::idp_group`]).'''),
])

edit('crates/sekisho-store/src/users.rs', [
    ('use sekisho_core::access::Access;\n', 'use sekisho_core::access::{Access, idp_group};\n'),
    ('''    /// The identity provider's groups at the latest sign-in.
    pub idp_groups: Vec<String>,''', '''    /// The identity provider's groups at the latest sign-in, each named
    /// `<connector>/<group>` ([`idp_group`]).
    pub idp_groups: Vec<String>,'''),
    ('''    /// The identity provider's groups.
    pub groups: Vec<String>,
    pub connector_id: String,''', '''    /// The identity provider's groups, as it names them.
    pub groups: Vec<String>,
    pub connector_id: String,'''),
    ('''    /// subject, or created. Never by email. The identity provider's email (not
    /// a local account's), name and groups replace the stored ones, and an
    /// earlier refusal at the identity provider is cleared.
    pub async fn sign_in(&self, s: &SignIn, now: OffsetDateTime) -> Result<SignInOutcome> {
        let local = s.connector_id == LOCAL_CONNECTOR;''', '''    /// subject, or created. Never by email. The identity provider's email (not
    /// a local account's), name and groups (named by the connector) replace
    /// the stored ones, and an earlier refusal at the identity provider is
    /// cleared.
    pub async fn sign_in(&self, s: &SignIn, now: OffsetDateTime) -> Result<SignInOutcome> {
        let local = s.connector_id == LOCAL_CONNECTOR;
        let groups = connector_groups(s);'''),
    ('''                    .bind(&s.name)
                    .bind(&s.groups)
                    .bind(&s.subject)
                    .bind(&s.connector_id)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                    break (id, idp_groups != s.groups || refused);''', '''                    .bind(&s.name)
                    .bind(&groups)
                    .bind(&s.subject)
                    .bind(&s.connector_id)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                    break (id, idp_groups != groups || refused);'''),
    ('''                    .bind(&s.email)
                    .bind(&s.name)
                    .bind(&s.groups)
                    .bind(&s.subject)
                    .bind(&s.connector_id)
                    .bind(now)
                    .fetch_optional(&mut *tx)''', '''                    .bind(&s.email)
                    .bind(&s.name)
                    .bind(&groups)
                    .bind(&s.subject)
                    .bind(&s.connector_id)
                    .bind(now)
                    .fetch_optional(&mut *tx)'''),
    ('''        let groups = match found {
            None | Some((_, true, _, _)) => return Ok(Confirmation::Disabled),
            Some((_, false, true, _)) => return Ok(Confirmation::Refused),
            Some((subject, false, false, groups)) => {
                if subject.as_deref() != Some(s.subject.as_str()) {
                    return Ok(Confirmation::OtherSubject);
                }
                groups
            }
        };''', '''        let stored = match found {
            None | Some((_, true, _, _)) => return Ok(Confirmation::Disabled),
            Some((_, false, true, _)) => return Ok(Confirmation::Refused),
            Some((subject, false, false, groups)) => {
                if subject.as_deref() != Some(s.subject.as_str()) {
                    return Ok(Confirmation::OtherSubject);
                }
                groups
            }
        };
        let groups = connector_groups(s);'''),
    ('''        .bind(&s.name)
        .bind(&s.groups)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if groups != s.groups {''', '''        .bind(&s.name)
        .bind(&groups)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if stored != groups {'''),
    ('''/// A local account's email, trimmed and lowercased, or why it isn't one.''', '''/// The sign-in's groups, each named `<connector>/<group>`.
fn connector_groups(s: &SignIn) -> Vec<String> {
    s.groups
        .iter()
        .map(|g| idp_group(&s.connector_id, g))
        .collect()
}

/// A local account's email, trimmed and lowercased, or why it isn't one.'''),
])

edit('crates/sekisho-store/src/environments.rs', [
    ('use sekisho_core::formats::ApiFormat;\n',
     'use sekisho_core::access::{GROUP_RULE, is_group_reference};\nuse sekisho_core::formats::ApiFormat;\n'),
    ('''        if group.trim().is_empty() {
            errors.push(FieldError::new(field, "must not be empty"));
        } else if !groups.insert(group.as_str()) {''', '''        if group.trim().is_empty() {
            errors.push(FieldError::new(field, "must not be empty"));
        } else if !is_group_reference(group) {
            errors.push(FieldError::new(field, GROUP_RULE));
        } else if !groups.insert(group.as_str()) {'''),
])

edit('crates/sekisho-server/src/config.rs', [
    ('use sekisho_core::keys::hash_secret;\n',
     'use sekisho_core::access::{GROUP_RULE, is_group_reference};\nuse sekisho_core::keys::hash_secret;\n'),
    ('''        // Identity providers' group names, such as GitHub's org:team, as well
        // as Sekisho's own.
        let admin_groups = var("SEKISHO_ADMIN_GROUPS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_owned)
            .collect();''', '''        // Sekisho's groups, and identity providers' groups named
        // <connector>/<group>, such as github/acme:admins.
        let admin_groups: Vec<String> = var("SEKISHO_ADMIN_GROUPS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_owned)
            .collect();
        if let Some(bad) = admin_groups.iter().find(|g| !is_group_reference(g)) {
            return Err(invalid(
                "SEKISHO_ADMIN_GROUPS",
                format!("{bad}: {GROUP_RULE}"),
            ));
        }'''),
])

edit('crates/sekisho-server/src/api/groups.rs', [
    ('''/// (their mark, another admin group, their identity provider's groups) makes
/// them an admin.
fn ends_own_admin(caller: &Caller, group: &GroupName, admin_groups: &[String]) -> bool {
    let user = &caller.user;
    if !caller.admin || !user.groups.contains(group) {
        return false;
    }
    let mut access = user.access();
    if !user.idp_groups.iter().any(|g| g == group.as_str()) {
        access.groups.remove(group.as_str());
    }
    !is_admin(user.admin, &access, admin_groups)
}''', '''/// (their mark, another admin group, their identity provider's groups) makes
/// them an admin. An identity provider's group is named by its connector, so
/// it is never the Sekisho group itself.
fn ends_own_admin(caller: &Caller, group: &GroupName, admin_groups: &[String]) -> bool {
    let user = &caller.user;
    if !caller.admin || !user.groups.contains(group) {
        return false;
    }
    let mut access = user.access();
    access.groups.remove(group.as_str());
    !is_admin(user.admin, &access, admin_groups)
}'''),
])
print('ok')
