use super::*;
#[test]
fn configuration_files_preserve_bytes_and_missing_file_errors() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("config");
    std::fs::write(&path, b"exact bytes\n").unwrap();
    assert_eq!(
        FileConfigurationRepository.read(&path).unwrap(),
        b"exact bytes\n"
    );
    assert!(FileConfigurationRepository
        .read(&root.path().join("missing"))
        .is_err());
}
#[cfg(unix)]
#[test]
fn database_key_rejects_public_files_and_symlinks() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("key");
    std::fs::write(&path, [7; 32]).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(FileConfigurationRepository.private_key(&path).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        FileConfigurationRepository.private_key(&path).unwrap(),
        [7; 32]
    );
    let link = root.path().join("link");
    symlink(&path, &link).unwrap();
    assert!(FileConfigurationRepository.private_key(&link).is_err());
}
