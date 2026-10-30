use super::super::{credentials::secret, identity};
use super::*;
use crate::application::repository::Repository;
use crate::storage::Store;
use std::sync::{Arc, Barrier};
use vulture_chat_crypto::bootstrap::Invite;

struct Fixture {
    dir: tempfile::TempDir,
    store: Store,
    device: Uuid,
    family: Uuid,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("home.db"), &[7; 32]).unwrap();
        let (family, device, _) = store.initialize().unwrap();
        Self {
            dir,
            store,
            device,
            family,
        }
    }
    fn invite(&mut self) -> (Uuid, String) {
        let code = self.store.relay_code().unwrap();
        let invite = Invite::parse(&code, time()).unwrap();
        (Uuid::parse_str(&invite.id).unwrap(), code)
    }
    fn grant(&self) -> EndpointGrant {
        EndpointGrant {
            parent: Uuid::new_v4(),
            device: self.device,
            token: secret("vrp_"),
        }
    }
}

#[test]
fn a_new_invite_invalidates_unused_codes_but_preserves_consumed_reply() {
    let mut f = Fixture::new();
    let (first, first_code) = f.invite();
    let tx = f.store.begin().unwrap();
    assert_eq!(tx.invitation(first).unwrap().code, first_code);
    tx.consume_invitation(first, &"a".repeat(64), b"sealed reply")
        .unwrap();
    tx.commit().unwrap();
    let (unused, _) = f.invite();
    let (latest, _) = f.invite();
    let tx = f.store.begin().unwrap();
    assert!(tx.invitation(unused).is_err());
    assert!(tx.invitation(latest).unwrap().response.is_none());
    assert_eq!(
        tx.invitation(first).unwrap().response.unwrap(),
        b"sealed reply"
    );
    assert_eq!(tx.invitations().unwrap().len(), 2);
}

#[test]
fn consumption_is_exact_idempotent_bounded_and_expiry_checked() {
    let mut f = Fixture::new();
    let (id, _) = f.invite();
    let tx = f.store.begin().unwrap();
    for (digest, response) in [
        ("bad".into(), b"reply".to_vec()),
        ("a".repeat(64), vec![0; 100_001]),
        ("a".repeat(64), vec![]),
    ] {
        assert!(tx.consume_invitation(id, &digest, &response).is_err());
        assert!(tx.invitation(id).unwrap().response.is_none());
    }
    tx.consume_invitation(id, &"a".repeat(64), b"reply")
        .unwrap();
    tx.consume_invitation(id, &"a".repeat(64), b"reply")
        .unwrap();
    assert!(tx
        .consume_invitation(id, &"b".repeat(64), b"reply")
        .is_err());
    assert!(tx
        .consume_invitation(id, &"a".repeat(64), b"different reply")
        .is_err());
    tx.commit().unwrap();
    f.store
        .db
        .execute("UPDATE setup_invitations SET expires=?1", params![time()])
        .unwrap();
    let tx = f.store.begin().unwrap();
    assert!(tx.invitations().unwrap().is_empty());
    assert!(tx.invitation(id).is_err());
    assert!(tx
        .consume_invitation(id, &"a".repeat(64), b"reply")
        .is_err());
}

#[test]
fn endpoint_creation_rolls_back_with_consumption_and_revocation_removes_authority() {
    let mut f = Fixture::new();
    let (id, _) = f.invite();
    let grant = f.grant();
    {
        let tx = f.store.begin().unwrap();
        tx.add_endpoint_grant(&grant).unwrap();
        tx.consume_invitation(id, &"a".repeat(64), b"reply")
            .unwrap();
        // Simulate a later failure: neither grant nor consumed reply may survive.
    }
    assert!(identity::parent(&f.store.db, &grant.token).is_err());
    let tx = f.store.begin().unwrap();
    assert!(tx.invitation(id).unwrap().response.is_none());
    tx.add_endpoint_grant(&grant).unwrap();
    tx.commit().unwrap();
    let parent = identity::parent(&f.store.db, &grant.token).unwrap();
    assert_eq!(parent.id, grant.parent);
    assert_eq!(parent.device, Some(f.device));
    assert_eq!(parent.family, f.family);
    assert!(identity::parent(&f.store.db, &grant.token.replacen("vrp_", "vps_", 1)).is_err());
    assert!(identity::parent_alive(&f.store.db, &grant.parent.to_string(), f.family).unwrap());
    let tx = f.store.begin().unwrap();
    tx.logout(grant.parent).unwrap();
    tx.commit().unwrap();
    assert!(identity::parent(&f.store.db, &grant.token).is_err());
    assert!(!identity::parent_alive(&f.store.db, &grant.parent.to_string(), f.family).unwrap());
}

#[test]
fn grants_are_hashed_limited_per_device_and_denied_after_device_revocation() {
    let mut f = Fixture::new();
    let mut grants = vec![];
    for _ in 0..8 {
        let grant = f.grant();
        let tx = f.store.begin().unwrap();
        tx.add_endpoint_grant(&grant).unwrap();
        tx.commit().unwrap();
        grants.push(grant);
    }
    let ninth = f.grant();
    let tx = f.store.begin().unwrap();
    assert!(tx.add_endpoint_grant(&ninth).is_err());
    tx.logout(grants[0].parent).unwrap();
    tx.add_endpoint_grant(&ninth).unwrap();
    tx.commit().unwrap();
    let stored: String = f
        .store
        .db
        .query_row(
            "SELECT token_hash FROM endpoint_grants WHERE id=?1",
            params![ninth.parent.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, hash(&ninth.token, "vrp_").unwrap());
    assert_ne!(stored, ninth.token);
    let (invite, _) = f.invite();
    let blocked = f.grant();
    let tx = f.store.begin().unwrap();
    tx.revoke_device(f.device).unwrap();
    assert!(tx.invitation(invite).is_err());
    assert!(tx.add_endpoint_grant(&blocked).is_err());
    tx.commit().unwrap();
    assert!(identity::parent(&f.store.db, &ninth.token).is_err());
    assert!(!identity::parent_alive(&f.store.db, &ninth.parent.to_string(), f.family).unwrap());
}

#[test]
fn concurrent_consumers_cannot_replace_the_first_committed_reply() {
    let mut f = Fixture::new();
    let (id, _) = f.invite();
    let barrier = Arc::new(Barrier::new(2));
    let jobs: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|label| {
            let path = f.dir.path().join("home.db");
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&path, &[7; 32]).unwrap();
                barrier.wait();
                let tx = store.begin().unwrap();
                if tx
                    .consume_invitation(id, &label.repeat(64), label.as_bytes())
                    .is_err()
                {
                    return false;
                }
                tx.commit().unwrap();
                true
            })
        })
        .collect();
    let successes = jobs
        .into_iter()
        .map(|job| job.join().unwrap())
        .filter(|success| *success)
        .count();
    assert_eq!(successes, 1);
    let tx = f.store.begin().unwrap();
    let value = tx.invitation(id).unwrap();
    let response = value.response.unwrap();
    let digest = value.request_hash.unwrap();
    assert_eq!(digest, String::from_utf8(response).unwrap().repeat(64));
}

#[test]
fn setup_requires_one_muted_device_and_database_files_hide_secrets() {
    let mut f = Fixture::new();
    let (_, code) = f.invite();
    let grant = f.grant();
    let tx = f.store.begin().unwrap();
    tx.add_endpoint_grant(&grant).unwrap();
    tx.commit().unwrap();
    for suffix in ["home.db", "home.db-wal"] {
        let path = f.dir.path().join(suffix);
        if let Ok(bytes) = std::fs::read(path) {
            assert!(!bytes
                .windows(code.len())
                .any(|part| part == code.as_bytes()));
            assert!(!bytes
                .windows(grant.token.len())
                .any(|part| part == grant.token.as_bytes()));
        }
    }
    assert!(Store::open(&f.dir.path().join("home.db"), &[8; 32]).is_err());
    f.store
        .db
        .execute("UPDATE devices SET muted=0", [])
        .unwrap();
    assert!(f.store.relay_code().is_err());
    f.store
        .db
        .execute("UPDATE devices SET muted=1", [])
        .unwrap();
    f.store
        .db
        .execute(
            "INSERT INTO devices(id,family,token_hash) VALUES(?1,?2,?3)",
            params![
                Uuid::new_v4().to_string(),
                f.family.to_string(),
                hash(&secret("vrd_"), "vrd_").unwrap()
            ],
        )
        .unwrap();
    assert!(f.store.relay_code().is_err());
}
