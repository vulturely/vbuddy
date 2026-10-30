use super::*;

#[test]
fn credentials_keep_the_private_exclusive_two_line_format() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("credential");
    let repository = FileCredentialRepository;
    let credential = DeviceCredential {
        device: "device".into(),
        token: "credential".into(),
    };
    assert!(!repository.exists(&path));
    repository.save_new(&path, &credential).unwrap();
    assert!(repository.exists(&path));
    assert!(repository.save_new(&path, &credential).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "device\ncredential\n"
    );
    assert_eq!(repository.load(&path).unwrap(), credential);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn malformed_credentials_keep_existing_errors() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("credential");
    for (contents, expected) in [
        ("", "Missing device ID"),
        ("device\n", "Missing credential"),
    ] {
        std::fs::write(&path, contents).unwrap();
        assert_eq!(
            FileCredentialRepository
                .load(&path)
                .unwrap_err()
                .to_string(),
            expected
        );
    }
}
