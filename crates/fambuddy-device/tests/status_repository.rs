use fambuddy_device::{
    application::ports::status::StatusRepository, repositories::status::FileStatusRepository,
};
#[test]
fn indicator_replaces_complete_status_and_rejects_unknown_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state");
    let repository = FileStatusRepository;
    repository.indicator(&path, "speaking").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "speaking\n");
    repository.indicator(&path, "reading").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "reading\n");
    repository.indicator(&path, "muted").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "muted\n");
    assert!(repository.indicator(&path, "untrusted\nstate").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "muted\n");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
#[test]
fn indicator_failed_parent_leaves_no_partial_artifact() {
    let dir = tempfile::tempdir().unwrap();
    assert!(FileStatusRepository
        .indicator(&dir.path().join("missing/state"), "muted")
        .is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn update_status_is_read_bounded_and_requests_replace_atomically() {
    use fambuddy_device::domain::update::{UpdateRequest, UpdateState, UpdateStatus};
    let dir = tempfile::tempdir().unwrap();
    let repository = FileStatusRepository;
    let status = dir.path().join("status.json");
    // The updater has not run yet.
    assert_eq!(repository.update_status(&status).unwrap(), None);
    std::fs::write(
        &status,
        br#"{"installed":"v0.1.1","available":"v0.1.2","state":"available"}"#,
    )
    .unwrap();
    assert_eq!(
        repository.update_status(&status).unwrap(),
        Some(UpdateStatus {
            installed: "v0.1.1".into(),
            available: "v0.1.2".into(),
            state: UpdateState::Available,
        })
    );
    std::fs::write(&status, vec![b' '; 5000]).unwrap();
    assert!(repository.update_status(&status).is_err());
    assert!(repository.update_status(dir.path()).is_err());
    let request = dir.path().join("update-request");
    for apply in [true, false] {
        let wanted = UpdateRequest {
            apply,
            automatic: true,
            idle: !apply,
        };
        repository.update_request(&request, &wanted).unwrap();
        assert_eq!(
            UpdateRequest::parse(&std::fs::read(&request).unwrap()).unwrap(),
            wanted
        );
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&request).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
    assert!(repository
        .update_request(
            &dir.path().join("missing/request"),
            &UpdateRequest::default()
        )
        .is_err());
}
