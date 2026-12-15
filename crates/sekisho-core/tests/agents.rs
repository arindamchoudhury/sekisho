//! Who holds Run, Call and Manage on an agent.

use std::collections::BTreeSet;

use sekisho_core::access::{Access, idp_group};
use sekisho_core::agents::{AccessGrant, AgentLevel, Subject, held};
use uuid::Uuid;

fn person() -> Uuid {
    Uuid::from_u128(1)
}

fn access(groups: &[&str]) -> Access {
    Access {
        disabled: false,
        idp_refused: false,
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
    }
}

fn grant(level: AgentLevel, subject: Subject) -> AccessGrant {
    AccessGrant { level, subject }
}

fn levels(l: &[AgentLevel]) -> BTreeSet<AgentLevel> {
    l.iter().copied().collect()
}

#[test]
fn levels_are_spelled_run_call_manage() {
    for (level, text) in [
        (AgentLevel::Run, "run"),
        (AgentLevel::Call, "call"),
        (AgentLevel::Manage, "manage"),
    ] {
        assert_eq!(level.as_str(), text);
        assert_eq!(AgentLevel::parse(text), Some(level));
    }
    for bad in ["", "Run", "RUN", "admin", "run ", "manage,run"] {
        assert_eq!(AgentLevel::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn nobody_holds_anything_without_a_grant() {
    assert!(held(&[], person(), &access(&["eng"]), false).is_empty());
    let other = grant(AgentLevel::Run, Subject::User(Uuid::from_u128(2)));
    assert!(held(&[other], person(), &access(&["eng"]), false).is_empty());
}

#[test]
fn a_grant_to_the_person_counts() {
    let grants = [
        grant(AgentLevel::Run, Subject::User(person())),
        grant(AgentLevel::Call, Subject::User(Uuid::from_u128(2))),
    ];
    assert_eq!(
        held(&grants, person(), &access(&[]), false),
        levels(&[AgentLevel::Run])
    );
}

#[test]
fn admins_hold_every_level() {
    // With no grant at all, and whatever the grants say.
    for grants in [
        Vec::new(),
        vec![grant(AgentLevel::Run, Subject::User(Uuid::from_u128(2)))],
    ] {
        assert_eq!(
            held(&grants, person(), &access(&[]), true),
            levels(&[AgentLevel::Run, AgentLevel::Call, AgentLevel::Manage])
        );
    }
}

#[test]
fn a_group_grant_counts_for_a_member_of_that_group_only() {
    let grants = [
        grant(AgentLevel::Run, Subject::Group("eng".into())),
        grant(AgentLevel::Manage, Subject::Group("leads".into())),
    ];
    assert_eq!(
        held(&grants, person(), &access(&["eng"]), false),
        levels(&[AgentLevel::Run])
    );
    assert_eq!(
        held(&grants, person(), &access(&["eng", "leads"]), false),
        levels(&[AgentLevel::Run, AgentLevel::Manage])
    );
    assert!(held(&grants, person(), &access(&["ops"]), false).is_empty());
    assert!(held(&grants, person(), &access(&[]), false).is_empty());
    // Names match exactly.
    assert!(held(&grants, person(), &access(&["ENG", "eng "]), false).is_empty());
}

#[test]
fn an_idp_group_grant_matches_the_connector_name() {
    let grants = [grant(
        AgentLevel::Call,
        Subject::Group(idp_group("github", "acme:eng")),
    )];
    assert_eq!(
        held(&grants, person(), &access(&["github/acme:eng"]), false),
        levels(&[AgentLevel::Call])
    );
    // Another connector's group of the same name, and a bare Sekisho group
    // spelled like it, don't match.
    assert!(held(&grants, person(), &access(&["gitlab/acme:eng"]), false).is_empty());
    assert!(held(&grants, person(), &access(&["acme:eng"]), false).is_empty());
}

#[test]
fn a_disabled_person_holds_nothing() {
    let grants = [
        grant(AgentLevel::Run, Subject::User(person())),
        grant(AgentLevel::Manage, Subject::Group("eng".into())),
    ];
    let disabled = Access {
        disabled: true,
        ..access(&["eng"])
    };
    assert!(held(&grants, person(), &disabled, false).is_empty());
    // An admin mark or admin group changes nothing for a disabled person.
    assert!(held(&grants, person(), &disabled, true).is_empty());
}

#[test]
fn a_person_the_identity_provider_refused_holds_nothing() {
    let grants = [grant(AgentLevel::Run, Subject::User(person()))];
    let refused = Access {
        idp_refused: true,
        ..access(&["eng"])
    };
    assert!(held(&grants, person(), &refused, false).is_empty());
    assert!(held(&grants, person(), &refused, true).is_empty());
}
