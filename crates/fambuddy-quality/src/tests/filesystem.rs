use crate::{
    application::ports::{Reports, SourceRepository},
    repositories::Filesystem,
};
use std::{fs, path::PathBuf};

#[test]
fn source_repository_reads_owned_files_and_excludes_dependencies_without_following_links() {
    let root = tempfile::tempdir().unwrap();
    for name in [
        "crates/example/src/main.rs",
        "scripts/setup/hooks.sh",
        "tools/legacy.py",
        "devices/target/generated.rs",
        "apps/node_modules/dependency/code.py",
        "vendor/upstream.rs",
        "legacy.py",
        "new_component/toplevel.py",
        ".git/metadata.rs",
        ".agents/cache/tool.py",
        ".codex/cache/tool.py",
        ".aws/private.py",
        ".venv/bin/tool.py",
        "__pycache__/legacy.pyc",
    ] {
        let path = root.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    fs::write(root.path().join("__pycache__/legacy.pyc"), [0xff, 0x00]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.path().join("vendor"), root.path().join("crates/link"))
        .unwrap();
    let repository =
        Filesystem::new(root.path(), "scope.json".into(), "report.json".into()).unwrap();
    assert_eq!(
        repository
            .sources()
            .unwrap()
            .iter()
            .map(|source| source.path.clone())
            .collect::<Vec<_>>(),
        vec![
            PathBuf::from(".venv/bin/tool.py"),
            PathBuf::from("__pycache__/legacy.pyc"),
            PathBuf::from("crates/example/src/main.rs"),
            PathBuf::from("legacy.py"),
            PathBuf::from("new_component/toplevel.py"),
            PathBuf::from("scripts/setup/hooks.sh"),
            PathBuf::from("tools/legacy.py")
        ]
    );
    fs::write(root.path().join("scope.json"), r#"{"rust":["feature.rs"]}"#).unwrap();
    fs::write(root.path().join("report.json"), "{}").unwrap();
    assert!(repository.scope().unwrap()["rust"].is_array());
    assert!(repository.report().unwrap().is_object());
    fs::write(root.path().join("report.json"), "bad JSON").unwrap();
    assert!(repository.report().is_err());
    fs::remove_file(root.path().join("scope.json")).unwrap();
    assert!(repository.scope().is_err());
    assert_eq!(repository.relative("../outside.rs"), None);
    assert!(Filesystem::new(
        &root.path().join("missing"),
        "scope".into(),
        "report".into()
    )
    .is_err());
}

#[test]
fn source_repository_rejects_unreadable_sources_and_accepts_absolute_report_paths() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("crates")).unwrap();
    fs::write(root.path().join("crates/notes.txt"), "ignored").unwrap();
    fs::write(root.path().join("crates/invalid.rs"), [0xff]).unwrap();
    let report = root.path().join("report.json");
    fs::write(&report, "{}").unwrap();
    let repository = Filesystem::new(root.path(), report.clone(), report).unwrap();
    assert!(repository.scope().unwrap().is_object());
    assert!(repository.sources().is_err());
    fs::remove_file(root.path().join("crates/invalid.rs")).unwrap();
    fs::remove_dir(root.path().join("crates")).unwrap_err();
    fs::remove_file(root.path().join("crates/notes.txt")).unwrap();
    fs::remove_dir(root.path().join("crates")).unwrap();
    fs::remove_dir_all(root.path()).unwrap();
    assert!(repository.sources().is_err());
}
