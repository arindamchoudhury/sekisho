"""Minors, RED: groups in another order are the same groups."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-store/tests/people.rs', [
    ('''    signed_in(&store, &github("gh|1", "ada@example.com", &["eng", "ml"])).await;
    assert_eq!(next_change(&mut rx).await, ChangeKind::Users);
}''', '''    signed_in(&store, &github("gh|1", "ada@example.com", &["eng", "ml"])).await;
    assert_eq!(next_change(&mut rx).await, ChangeKind::Users);
    // An identity provider that lists the same groups in another order
    // changes nothing: groups are kept sorted.
    let reordered = signed_in(&store, &github("gh|1", "ada@example.com", &["ml", "eng", "ml"])).await;
    assert_eq!(reordered.idp_groups, ["github/eng", "github/ml"]);
    assert!(quiet(&mut rx).await, "reordered groups announce nothing");
}'''),
    ('''    assert_eq!(ada.idp_groups, ["github/eng", "github/acme:ops"]);''',
     '''    assert_eq!(ada.idp_groups, ["github/acme:ops", "github/eng"]);'''),
])
print('ok')
