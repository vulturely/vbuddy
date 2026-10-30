use crate::cli::{run, run_at};
use serde_json::json;
use std::fs;

#[test]
fn malformed_cli_options_fail_without_guessing_defaults() {
    for arguments in [
        vec![],
        vec!["unknown"],
        vec!["coverage", "--report"],
        vec!["coverage", "--invalid", "value"],
    ] {
        assert!(run(arguments.into_iter().map(String::from).collect()).is_err());
    }
}

#[test]
fn native_cli_runs_rules_and_coverage_against_repository_owned_files() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("crates/example/src")).unwrap();
    fs::write(
        root.path().join("crates/example/src/lib.rs"),
        "pub fn valid() {}\n",
    )
    .unwrap();
    assert!(run_at(root.path(), vec!["coding-rules".into()]).unwrap());
    fs::write(root.path().join("crates/example/legacy.py"), "pass").unwrap();
    assert!(!run_at(root.path(), vec!["coding-rules".into()]).unwrap());
    let scope = root.path().join("scope.json");
    let report = root.path().join("report.json");
    fs::write(&scope, r#"{"rust":["feature.rs"]}"#).unwrap();
    let data = json!({"type":"llvm.coverage.json.export", "data":[{"files":[{"filename":"feature.rs","summary":{"lines":{"count":10,"covered":9},"regions":{"count":10,"covered":9}}}]}]});
    fs::write(&report, data.to_string()).unwrap();
    let arguments = vec![
        "coverage".into(),
        "--scope".into(),
        scope.to_string_lossy().into_owned(),
        "--report".into(),
        report.to_string_lossy().into_owned(),
    ];
    assert!(run_at(root.path(), arguments.clone()).unwrap());
    fs::write(&scope, r#"{"rust":["missing.rs"]}"#).unwrap();
    assert!(!run_at(root.path(), arguments).unwrap());
}
