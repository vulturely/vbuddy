use crate::{
    application::ports::Reports,
    application::services::coverage::{evaluate, metric},
    domain::Result,
    repositories::relative_path,
};
use serde_json::{json, Value};
use std::path::Path;

struct Memory {
    scope: Value,
    report: Value,
}
impl Memory {
    fn valid() -> Self {
        Self {
            scope: json!({"rust":["feature.rs"]}),
            report: json!({"type":"llvm.coverage.json.export", "data":[{"files":[{"filename":"/repo/feature.rs","summary":{"lines":{"count":100,"covered":90},"regions":{"count":10,"covered":9}}}]}]}),
        }
    }
}
impl Reports for Memory {
    fn scope(&self) -> Result<Value> {
        Ok(self.scope.clone())
    }
    fn report(&self) -> Result<Value> {
        Ok(self.report.clone())
    }
    fn relative(&self, filename: &str) -> Option<String> {
        relative_path(Path::new("/repo"), filename)
    }
}

#[test]
fn exact_floor_passes_and_each_metric_below_floor_fails_without_rounding() {
    let result = evaluate(&Memory::valid()).unwrap();
    assert!(result.failures.is_empty());
    assert_eq!(result.files[0].lines.percent(), 90.0);
    for name in ["lines", "regions"] {
        let mut input = Memory::valid();
        input.report["data"][0]["files"][0]["summary"][name]["covered"] = json!(0);
        let result = evaluate(&input).unwrap();
        assert_eq!(result.failures.len(), 1);
        assert!(result.failures[0].contains(name));
    }
    assert!(!metric(&json!(89999999), &json!(100000000))
        .unwrap()
        .passes());
}

#[test]
fn missing_files_and_zero_executable_counts_cannot_hide_behind_aggregate() {
    let mut input = Memory::valid();
    input.scope["rust"] = json!(["feature.rs", "missing.rs"]);
    assert!(evaluate(&input).unwrap().failures[0].contains("missing coverage"));
    input.scope["rust"] = json!(["feature.rs"]);
    for name in ["lines", "regions"] {
        input.report["data"][0]["files"][0]["summary"][name] = json!({"count":0,"covered":0});
    }
    assert_eq!(evaluate(&input).unwrap().failures.len(), 2);
    assert_eq!(metric(&json!(0), &json!(0)).unwrap().percent(), 100.0);
}

#[test]
fn malformed_scopes_reports_counts_and_duplicate_entries_are_rejected() {
    for scope in [
        json!({}),
        json!({"rust":[]}),
        json!({"rust":[1]}),
        json!({"rust":[""]}),
        json!({"rust":["../feature.rs"]}),
        json!({"rust":["/repo/feature.rs"]}),
        json!({"rust":["feature.rs", "feature.rs"]}),
    ] {
        let mut input = Memory::valid();
        input.scope = scope;
        assert!(evaluate(&input).is_err(), "{}", input.scope);
    }
    for report in [
        json!({}),
        json!({"type":"llvm.coverage.json.export"}),
        json!({"type":"llvm.coverage.json.export","data":[{}]}),
        json!({"type":"llvm.coverage.json.export","data":[{"files":[{}]}]}),
    ] {
        let mut input = Memory::valid();
        input.report = report;
        assert!(evaluate(&input).is_err());
    }
    for (covered, total) in [
        (json!(-1), json!(10)),
        (json!(true), json!(10)),
        (json!(1.5), json!(10)),
        (json!(1), json!(false)),
        (json!(11), json!(10)),
    ] {
        assert!(metric(&covered, &total).is_err());
    }
    let mut input = Memory::valid();
    let file = input.report["data"][0]["files"][0].clone();
    input.report["data"][0]["files"] = json!([file.clone(), file]);
    assert!(evaluate(&input).is_err());
}

#[test]
fn outside_report_paths_are_ignored_and_lexical_traversal_is_never_normalized_in() {
    let mut input = Memory::valid();
    input.report["data"][0]["files"][0]["filename"] = json!("/outside/feature.rs");
    assert_eq!(evaluate(&input).unwrap().failures.len(), 1);
    assert_eq!(
        relative_path(Path::new("/repo"), "./feature.rs"),
        Some("feature.rs".into())
    );
    assert_eq!(relative_path(Path::new("/repo"), "dir/../feature.rs"), None);
    assert_eq!(
        relative_path(Path::new("/repo"), "/repo/feature.rs"),
        Some("feature.rs".into())
    );
}
