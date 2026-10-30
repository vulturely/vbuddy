use std::{fs, process::Command};

#[test]
fn executable_reports_success_failed_threshold_and_invalid_invocation() {
    let root = tempfile::tempdir().unwrap();
    let scope = root.path().join("scope.json");
    let report = root.path().join("report.json");
    fs::write(&scope, r#"{"rust":["feature.rs"]}"#).unwrap();
    fs::write(&report, r#"{"type":"llvm.coverage.json.export","data":[{"files":[{"filename":"feature.rs","summary":{"lines":{"covered":9,"count":10},"regions":{"covered":9,"count":10}}}]}]}"#).unwrap();
    let invoke = || {
        Command::new(env!("CARGO_BIN_EXE_fambuddy-quality"))
            .args(["coverage", "--scope"])
            .arg(&scope)
            .arg("--report")
            .arg(&report)
            .output()
            .unwrap()
    };
    let success = invoke();
    assert!(success.status.success());
    assert!(String::from_utf8(success.stdout)
        .unwrap()
        .contains("lines=90.00% regions=90.00%"));
    fs::write(&scope, r#"{"rust":["missing.rs"]}"#).unwrap();
    assert!(!invoke().status.success());
    let invalid = Command::new(env!("CARGO_BIN_EXE_fambuddy-quality"))
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8(invalid.stderr)
        .unwrap()
        .contains("Use coding-rules or coverage"));
}
