use crate::application::administration::Administration;
use crate::{application::repository::Repository, domain::Error, storage::Store};

#[test]
fn administration_preserves_initialization_and_enrollment_limits_without_partial_writes() {
    let root = tempfile::tempdir().unwrap();
    let mut repository = Store::open(&root.path().join("home.db"), &[7; 32]).unwrap();
    let (_, device, _) = Administration::new(&mut repository).initialize().unwrap();
    assert!(matches!(
        Administration::new(&mut repository).initialize(),
        Err(Error::Invalid)
    ));
    for samples in [
        vec![vec![1.0; 128]; 2],
        vec![vec![1.0; 127]; 3],
        vec![vec![f64::NAN; 128]; 3],
        vec![vec![0.0; 128]; 3],
    ] {
        assert!(matches!(
            Administration::new(&mut repository).enroll(device, samples),
            Err(Error::Invalid)
        ));
    }
    {
        let tx = repository.begin().unwrap();
        assert_eq!(tx.speaker_count(device).unwrap(), 0);
        tx.commit().unwrap();
    }
    for _ in 0..8 {
        Administration::new(&mut repository)
            .enroll(device, vec![vec![1.0; 128]; 3])
            .unwrap();
    }
    assert!(matches!(
        Administration::new(&mut repository).enroll(device, vec![vec![1.0; 128]; 3]),
        Err(Error::Invalid)
    ));
    let tx = repository.begin().unwrap();
    assert_eq!(tx.speaker_count(device).unwrap(), 8);
    tx.commit().unwrap();
}

#[test]
fn service_pairing_is_single_use_and_revocation_invalidates_unused_codes() {
    let root = tempfile::tempdir().unwrap();
    let mut repository = Store::open(&root.path().join("home.db"), &[8; 32]).unwrap();
    let (family, _, _) = Administration::new(&mut repository).initialize().unwrap();
    let code = Administration::new(&mut repository).phone_code().unwrap();
    let paired = Administration::new(&mut repository)
        .pair_phone(&code)
        .unwrap();
    assert_eq!(paired.family, family);
    assert!(paired.expires_at > chrono::Utc::now());
    assert!(matches!(
        Administration::new(&mut repository).pair_phone(&code),
        Err(Error::Forbidden)
    ));
    let unused = Administration::new(&mut repository).phone_code().unwrap();
    Administration::new(&mut repository)
        .revoke_phones()
        .unwrap();
    assert!(matches!(
        Administration::new(&mut repository).pair_phone(&unused),
        Err(Error::Forbidden)
    ));
}
