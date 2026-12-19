//! A parent can see the family's phone sessions and end one of them, which is the
//! remedy for a lost phone. Revoking every phone is the blunt instrument it replaces.
use crate::{
    application::{administration::Administration, repository::Repository},
    domain::{session, Error},
    storage::Store,
};
use uuid::Uuid;

/// Milliseconds now, as the hub stamps its sessions.
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A store with one family and one device.
fn family(key: &[u8; 32]) -> (tempfile::TempDir, Store, Uuid) {
    let root = tempfile::tempdir().unwrap();
    let mut repository = Store::open(&root.path().join("home.db"), key).unwrap();
    let (family, _, _) = Administration::new(&mut repository).initialize().unwrap();
    (root, repository, family)
}

/// Pairs one more phone and answers with its token.
fn pair(repository: &mut Store) -> String {
    let code = Administration::new(repository).phone_code().unwrap();
    Administration::new(repository)
        .pair_phone(&code)
        .unwrap()
        .token
}

/// The identifier the store holds for a token's session.
fn id(repository: &mut Store, token: &str) -> Uuid {
    let tx = repository.begin().unwrap();
    let parent = tx.parent(token).unwrap();
    tx.commit().unwrap();
    parent.id
}

/// Whether a token still authenticates as a parent.
fn alive(repository: &mut Store, token: &str) -> bool {
    let tx = repository.begin().unwrap();
    let parent = tx.parent(token);
    tx.commit().unwrap();
    parent.is_ok()
}

/// The family's live sessions as the store lists them.
fn listed(repository: &mut Store, family: Uuid) -> Vec<Uuid> {
    let tx = repository.begin().unwrap();
    let phones = tx.phones(family).unwrap();
    tx.commit().unwrap();
    phones.into_iter().map(|phone| phone.id).collect()
}

#[test]
fn pairing_records_when_the_phone_paired_and_was_last_used() {
    let (_root, mut repository, family) = family(&[21; 32]);
    let token = pair(&mut repository);

    let tx = repository.begin().unwrap();
    let phones = tx.phones(family).unwrap();
    tx.commit().unwrap();

    let phone = phones.first().expect("the paired phone should be listed");
    assert_eq!(phone.id, id(&mut repository, &token));
    let paired = phone.paired.expect("pairing should record its moment");
    let seen = phone.seen.expect("a new session counts as just used");
    assert!((paired - now()).abs() < 60_000, "paired at {paired}");
    assert_eq!(paired, seen, "a phone has been used as of pairing");
}

#[test]
fn renewing_a_session_records_that_the_app_was_used() {
    let (_root, mut repository, family) = family(&[22; 32]);
    let token = pair(&mut repository);
    let parent = id(&mut repository, &token);

    // An older session, as one left alone for most of a window would be.
    let stale = now() - session::LIFETIME_MS / 2;
    repository
        .db
        .execute(
            "UPDATE phones SET seen=?2 WHERE id=?1",
            rusqlite::params![parent.to_string(), stale],
        )
        .unwrap();

    let tx = repository.begin().unwrap();
    tx.renew_parent(parent, now() + session::LIFETIME_MS)
        .unwrap();
    tx.commit().unwrap();

    let tx = repository.begin().unwrap();
    let phone = tx
        .phones(family)
        .unwrap()
        .into_iter()
        .find(|phone| phone.id == parent)
        .expect("the session should still be listed");
    tx.commit().unwrap();
    let seen = phone.seen.expect("a renewal should record the moment");
    assert!(seen > stale, "last used should have moved from {stale}");
    assert!((seen - now()).abs() < 60_000, "last used {seen}");
}

#[test]
fn a_listing_holds_the_familys_live_sessions_most_recently_used_first() {
    let (_root, mut repository, family) = family(&[23; 32]);
    let older = pair(&mut repository);
    let newer = pair(&mut repository);
    let older = id(&mut repository, &older);
    let newer = id(&mut repository, &newer);

    // Both paired within the same millisecond in a test, so the order is set here.
    repository
        .db
        .execute(
            "UPDATE phones SET seen=?2 WHERE id=?1",
            rusqlite::params![older.to_string(), now() - 60_000],
        )
        .unwrap();

    assert_eq!(listed(&mut repository, family), vec![newer, older]);
}

#[test]
fn a_listing_leaves_out_revoked_and_lapsed_sessions() {
    let (_root, mut repository, family) = family(&[24; 32]);
    let kept = pair(&mut repository);
    let revoked = pair(&mut repository);
    let lapsed = pair(&mut repository);
    let kept = id(&mut repository, &kept);
    let revoked = id(&mut repository, &revoked);
    let lapsed = id(&mut repository, &lapsed);

    {
        let tx = repository.begin().unwrap();
        tx.revoke_phone(family, revoked).unwrap();
        tx.commit().unwrap();
    }
    repository
        .db
        .execute(
            "UPDATE phones SET expires=?2 WHERE id=?1",
            rusqlite::params![lapsed.to_string(), now() - 1],
        )
        .unwrap();

    assert_eq!(listed(&mut repository, family), vec![kept]);
}

#[test]
fn revoking_one_phone_leaves_the_rest_of_the_family_signed_in() {
    let (_root, mut repository, family) = family(&[25; 32]);
    let lost = pair(&mut repository);
    let kept = pair(&mut repository);
    let lost_id = id(&mut repository, &lost);

    {
        let tx = repository.begin().unwrap();
        tx.revoke_phone(family, lost_id).unwrap();
        tx.commit().unwrap();
    }

    assert!(
        !alive(&mut repository, &lost),
        "the lost phone keeps access"
    );
    assert!(
        alive(&mut repository, &kept),
        "the other phone was signed out"
    );
}

#[test]
fn a_revoked_session_cannot_be_renewed_back_into_use() {
    let (_root, mut repository, family) = family(&[26; 32]);
    let lost = pair(&mut repository);
    let parent = id(&mut repository, &lost);

    {
        let tx = repository.begin().unwrap();
        tx.revoke_phone(family, parent).unwrap();
        tx.commit().unwrap();
    }

    // A request already in flight when the revoke landed must not restore the session.
    let tx = repository.begin().unwrap();
    tx.renew_parent(parent, now() + session::LIFETIME_MS)
        .unwrap();
    tx.commit().unwrap();

    assert!(!alive(&mut repository, &lost));
}

#[test]
fn a_revoke_refuses_a_session_of_another_family() {
    let (_root, mut repository, _) = family(&[27; 32]);
    let token = pair(&mut repository);
    let parent = id(&mut repository, &token);

    let tx = repository.begin().unwrap();
    // A guessed identifier reached with another family's authority.
    let refused = tx.revoke_phone(Uuid::new_v4(), parent);
    tx.commit().unwrap();

    assert!(matches!(refused, Err(Error::Invalid)));
    assert!(
        alive(&mut repository, &token),
        "the session was revoked anyway"
    );
}

#[test]
fn a_revoke_refuses_an_identifier_that_is_no_session() {
    let (_root, mut repository, family) = family(&[28; 32]);
    pair(&mut repository);

    let tx = repository.begin().unwrap();
    let unknown = tx.revoke_phone(family, Uuid::new_v4());
    tx.commit().unwrap();
    assert!(matches!(unknown, Err(Error::Invalid)));
}

/// An away-from-home endpoint grant keeps a `phones` row for foreign key integrity. It
/// is inert today (revoked, expiring at zero), but it is not a session a parent can hold
/// or lose, so neither the listing nor a revoke may treat it as one even if that row ever
/// comes to look live.
#[test]
fn an_endpoint_grant_is_neither_listed_nor_revocable_as_a_phone() {
    let (_root, mut repository, family) = family(&[30; 32]);
    let session = pair(&mut repository);
    let session = id(&mut repository, &session);
    let grant = Uuid::new_v4();
    let device: String = repository
        .db
        .query_row("SELECT id FROM devices LIMIT 1", [], |row| row.get(0))
        .unwrap();

    repository
        .db
        .execute(
            "INSERT INTO endpoint_grants(id,device,token_hash) VALUES(?1,?2,?3)",
            rusqlite::params![grant.to_string(), device, format!("grant:{grant}")],
        )
        .unwrap();
    // Deliberately written as a live session would be, which the mirror row is not.
    repository
        .db
        .execute(
            "INSERT INTO phones(id,family,token_hash,expires,revoked,paired,seen)
             VALUES(?1,?2,?3,?4,0,?5,?5)",
            rusqlite::params![
                grant.to_string(),
                family.to_string(),
                format!("endpoint-ref:{grant}"),
                now() + session::LIFETIME_MS,
                now()
            ],
        )
        .unwrap();

    assert_eq!(
        listed(&mut repository, family),
        vec![session],
        "a grant should not appear among the family's phones"
    );

    let tx = repository.begin().unwrap();
    let refused = tx.revoke_phone(family, grant);
    tx.commit().unwrap();
    assert!(
        matches!(refused, Err(Error::Invalid)),
        "revoking a grant here would take away-from-home access with no sign of it"
    );
}

/// A household cannot pile up sessions it has forgotten. The hub cannot tell a phone
/// reinstalling the app from a new one, so each re-pair used to leave the old session
/// live for a whole window, holding the relay channel enrolled under it.
#[test]
fn pairing_past_the_cap_pushes_out_the_least_recently_used_session() {
    let (_root, mut repository, family) = family(&[31; 32]);
    let mut paired = Vec::new();
    for _ in 0..session::MAX_SESSIONS {
        let token = pair(&mut repository);
        paired.push(id(&mut repository, &token));
    }
    assert_eq!(listed(&mut repository, family).len(), session::MAX_SESSIONS);

    // The first of them was used longest ago.
    let stale = paired[0];
    repository
        .db
        .execute(
            "UPDATE phones SET seen=?2 WHERE id=?1",
            rusqlite::params![stale.to_string(), now() - 7 * 24 * 60 * 60 * 1000],
        )
        .unwrap();

    let newcomer = pair(&mut repository);
    let newcomer = id(&mut repository, &newcomer);

    let live = listed(&mut repository, family);
    assert_eq!(live.len(), session::MAX_SESSIONS, "the cap should hold");
    assert!(
        live.contains(&newcomer),
        "the new phone should be signed in"
    );
    assert!(
        !live.contains(&stale),
        "the least recently used session should have given way"
    );
    for kept in &paired[1..] {
        assert!(live.contains(kept), "a session in use was pushed out");
    }
}

#[test]
fn pairing_under_the_cap_pushes_nobody_out() {
    let (_root, mut repository, family) = family(&[32; 32]);
    let first = pair(&mut repository);
    let first = id(&mut repository, &first);
    let second = pair(&mut repository);
    let second = id(&mut repository, &second);

    let live = listed(&mut repository, family);
    assert_eq!(live.len(), 2);
    assert!(live.contains(&first) && live.contains(&second));
}

/// The point of the cap: the channel the pushed-out session held is reclaimed, so a
/// household cannot reach the eight-channel limit through sessions it abandoned.
#[test]
fn a_session_pushed_out_by_the_cap_gives_up_its_relay_channel() {
    let (_root, mut repository, _family) = family(&[33; 32]);
    let mut paired = Vec::new();
    for _ in 0..session::MAX_SESSIONS {
        let token = pair(&mut repository);
        paired.push(id(&mut repository, &token));
    }
    let stale = paired[0];
    let device: String = repository
        .db
        .query_row("SELECT id FROM devices LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let channel = Uuid::new_v4();
    repository
        .db
        .execute(
            "INSERT INTO remote_channels(id,parent,device,origin,credential,state)
             VALUES(?1,?2,?3,'https://example.invalid','credential','{}')",
            rusqlite::params![channel.to_string(), stale.to_string(), device],
        )
        .unwrap();
    repository
        .db
        .execute(
            "UPDATE phones SET seen=?2 WHERE id=?1",
            rusqlite::params![stale.to_string(), now() - 7 * 24 * 60 * 60 * 1000],
        )
        .unwrap();

    pair(&mut repository);

    let channels: i64 = repository
        .db
        .query_row("SELECT count(*) FROM remote_channels", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        channels, 0,
        "the abandoned session's channel should have been reclaimed"
    );
}

#[test]
fn revoking_every_phone_still_empties_the_listing() {
    let (_root, mut repository, family) = family(&[29; 32]);
    pair(&mut repository);
    pair(&mut repository);

    Administration::new(&mut repository)
        .revoke_phones()
        .unwrap();

    assert!(listed(&mut repository, family).is_empty());
}
