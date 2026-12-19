//! A paired parent app keeps its session while it is being used.
use crate::{
    application::{administration::Administration, repository::Repository},
    domain::{session, Error},
    storage::Store,
};

/// Milliseconds now, as the hub stamps its sessions.
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A store with one family and one paired parent, and that parent's token.
fn paired(key: &[u8; 32]) -> (tempfile::TempDir, Store, String) {
    let root = tempfile::tempdir().unwrap();
    let mut repository = Store::open(&root.path().join("home.db"), key).unwrap();
    Administration::new(&mut repository).initialize().unwrap();
    let code = Administration::new(&mut repository).phone_code().unwrap();
    let token = Administration::new(&mut repository)
        .pair_phone(&code)
        .unwrap()
        .token;
    (root, repository, token)
}

/// What the store says this parent's session expires at.
fn expiry(repository: &mut Store, token: &str) -> Result<i64, Error> {
    let tx = repository.begin()?;
    let parent = tx.parent(token)?;
    tx.commit()?;
    Ok(parent.expires.expect("a paired parent session expires"))
}

/// Moves a session's expiry to set up a case; the hub would never shorten one.
fn set_expiry(repository: &mut Store, token: &str, expires: i64) {
    let tx = repository.begin().unwrap();
    let parent = tx.parent(token).unwrap();
    tx.renew_parent(parent.id, expires).unwrap();
    tx.commit().unwrap();
}

#[test]
fn a_fresh_session_starts_with_a_full_idle_window() {
    let (_root, mut repository, token) = paired(&[11; 32]);
    let expires = expiry(&mut repository, &token).unwrap();
    let full = now() + session::LIFETIME_MS;
    assert!(
        (expires - full).abs() < 60_000,
        "expected about a full lifetime, got {expires} against {full}"
    );
}

#[test]
fn the_store_moves_a_live_session_to_the_expiry_it_is_given() {
    // The decision belongs to `domain::session`; this is only the store keeping
    // its half of the bargain. The hub path itself is covered in `tests::mod`.
    let (_root, mut repository, token) = paired(&[12; 32]);
    let moved = now() + session::LIFETIME_MS;
    set_expiry(&mut repository, &token, moved);
    assert_eq!(expiry(&mut repository, &token).unwrap(), moved);
    assert!(expiry(&mut repository, &token).unwrap() > now());
}

#[test]
fn a_session_left_idle_past_the_window_lapses_and_cannot_be_revived() {
    let (_root, mut repository, token) = paired(&[13; 32]);
    // A whole window with nobody opening the app.
    set_expiry(&mut repository, &token, now() - 1);

    assert!(matches!(
        expiry(&mut repository, &token),
        Err(Error::Forbidden)
    ));

    // The store refuses to move a lapsed session, so a stale token cannot be
    // renewed back into validity by a later request.
    let tx = repository.begin().unwrap();
    assert!(matches!(tx.parent(&token), Err(Error::Forbidden)));
    tx.commit().unwrap();
}

#[test]
fn revoking_parents_is_not_undone_by_renewal() {
    let (_root, mut repository, token) = paired(&[14; 32]);
    let before = expiry(&mut repository, &token).unwrap();
    let id = {
        let tx = repository.begin().unwrap();
        let parent = tx.parent(&token).unwrap();
        tx.commit().unwrap();
        parent.id
    };
    Administration::new(&mut repository)
        .revoke_phones()
        .unwrap();

    // A renewal that arrives after a parent revoked every app must not restore it.
    let tx = repository.begin().unwrap();
    tx.renew_parent(id, before + session::LIFETIME_MS).unwrap();
    tx.commit().unwrap();

    assert!(matches!(
        expiry(&mut repository, &token),
        Err(Error::Forbidden)
    ));
}
