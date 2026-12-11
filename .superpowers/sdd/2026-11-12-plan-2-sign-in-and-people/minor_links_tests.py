"""Minors, RED: setup links locked across Dex, and deleted with the account."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-testkit/src/fake_dex.rs', [
    ('''    refresh_delay: Duration,
''', '''    refresh_delay: Duration,
    /// How long putting a password takes.
    password_delay: Duration,
'''),
    ('''    async fn put_password(&self, p: &DexPassword) -> Result<(), DexError> {
        self.grpc()?.passwords.insert(p.email.clone(), p.clone());
        Ok(())
    }''', '''    async fn put_password(&self, p: &DexPassword) -> Result<(), DexError> {
        let delay = self.inner().password_delay;
        tokio::time::sleep(delay).await;
        self.grpc()?.passwords.insert(p.email.clone(), p.clone());
        Ok(())
    }'''),
    ('''    /// Every code exchange takes this long to answer, after Dex has made the''', '''    /// Putting a password takes this long, before Dex stores it.
    pub fn delay_passwords(&self, delay: Duration) {
        self.inner().password_delay = delay;
    }

    /// Every code exchange takes this long to answer, after Dex has made the'''),
])

edit('crates/sekisho-auth/tests/local.rs', [
    ('''#[tokio::test]
async fn passwords_follow_the_rules() {''', '''/// Two submissions of one link at once: the second waits for the first and
/// finds the link used, so Dex keeps the password of the one told it worked.
#[tokio::test]
async fn one_link_submitted_twice_at_once_sets_one_password() {
    let t = setup().await;
    let (_, link) = invited(&t, "ada@example.com").await;
    t.dex.delay_passwords(StdDuration::from_millis(300));
    let other = "my cat eats tulips on fridays";
    let (first, second) = tokio::join!(set_password(&t, &link, PASSWORD, PASSWORD), async {
        tokio::time::sleep(StdDuration::from_millis(100)).await;
        set_password(&t, &link, other, other).await
    });
    assert_eq!(first.status, StatusCode::OK, "{}", first.text());
    assert_eq!(second.status, StatusCode::NOT_FOUND, "{}", second.text());
    let entry = t.dex.password("ada@example.com").expect("Dex's entry");
    assert!(
        bcrypt::verify(PASSWORD, &entry.bcrypt_hash).unwrap(),
        "Dex holds the password of the submission that was refused"
    );
}

/// Disabling an account deletes its unused links: enabling it again brings
/// none back. Offboarding and deleting a local account disable it.
#[tokio::test]
async fn disabling_an_account_deletes_its_unused_links() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    t.store.set_disabled(&ada.id, true, t.now()).await.unwrap();
    t.store.set_disabled(&ada.id, false, t.now()).await.unwrap();
    assert_eq!(t.get(&path(&link)).await.status, StatusCode::NOT_FOUND);

    let (bob, link) = invited(&t, "bob@example.com").await;
    t.store.offboard(&bob.id, None, t.now()).await.unwrap();
    t.store.set_disabled(&bob.id, false, t.now()).await.unwrap();
    assert_eq!(t.get(&path(&link)).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn passwords_follow_the_rules() {'''),
])
print('ok')
