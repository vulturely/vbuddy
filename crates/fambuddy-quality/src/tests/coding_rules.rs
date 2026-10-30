use crate::{
    application::ports::SourceRepository,
    application::services::coding_rules::{check, inspect},
    domain::{Result, Source},
};
use std::path::PathBuf;

fn source(path: &str, text: &str) -> Source {
    Source {
        path: PathBuf::from(path),
        text: text.into(),
    }
}
fn application(text: &str) -> Vec<crate::domain::Issue> {
    inspect(&source(
        "crates/fambuddy/src/application/services/example.rs",
        text,
    ))
}

#[test]
fn rejects_suppression_attributes_including_multiline_macro_and_cfg_attr() {
    for attribute in [
        "#[allow(\n dead_code, reason = \"not allowed\"\n)]",
        "#![expect(clippy::too_many_arguments)]",
        "#[cfg_attr(feature = \"server\", allow(warnings))]",
        "#[allow(unused)]",
    ] {
        let issues = application(&format!("// Heading\n{attribute}\nfn example() {{}}"));
        assert_eq!(issues.len(), 1, "{attribute}: {issues:?}");
        assert_eq!(issues[0].line, 2);
    }
    assert!(
        !application("macro_rules! hidden { () => { #[allow(dead_code)] fn unused() {} }; }")
            .is_empty()
    );
}

#[test]
fn ignores_comments_raw_strings_and_unrelated_generator_signature_allowances() {
    assert!(application(
        r###"
#![allow(clippy::result_large_err)]
// #[allow(dead_code)] use crate::storage::Store;
/* nested /* #[expect(unused)] */ std::fs::read("fixture"); */
const EXAMPLE: &str = r##"#[allow(dead_code)] crate::storage::Store"##;
fn borrow<'a>(text: &'a str) -> &'a str { text }
"###
    )
    .is_empty());
}

#[test]
fn rejects_direct_qualified_grouped_and_renamed_storage_imports() {
    for code in [
        "use crate::storage::Store;",
        "use crate::{application::Hub, storage::{Store as Database}};",
        "use rusqlite as database;",
        "use std::{fs, path::Path};",
        "use tokio::{fs::File};",
        "fn read() { let _ = std::fs::read(\"key\"); }",
        "fn connect() { rusqlite::Connection::open(); }",
        "use crate::storage::*;",
    ] {
        assert!(!application(code).is_empty(), "{code}");
    }
    assert!(application(
        "use crate::application::application::ports::repository::Repository; use {std::io, crate::domain::fs};"
    )
    .is_empty());
    assert!(inspect(&source(
        "crates/fambuddy/src/application/tests/example.rs",
        "use rusqlite::Connection;"
    ))
    .is_empty());
    assert!(inspect(&source(
        "crates/fambuddy/src/storage/sqlcipher/repositories/example.rs",
        "use rusqlite::Connection;"
    ))
    .is_empty());
}

#[test]
fn enforces_platform_feature_and_os_together() {
    for platform in ["android", "ios", "linux"] {
        let entry = format!("#[path = \"platform/{platform}.rs\"] pub mod platform;");
        assert!(!application(&entry).is_empty());
        assert!(
            !application(&format!("#[cfg(feature = \"device-{platform}\")] {entry}")).is_empty()
        );
        assert!(!application(&format!(
            "#[cfg(any(feature = \"device-{platform}\", target_os = \"{platform}\"))] {entry}"
        ))
        .is_empty());
        assert!(application(&format!(
            "#[cfg(all(feature = \"device-{platform}\", target_os = \"{platform}\"))] {entry}"
        ))
        .is_empty());
        assert!(application(&format!(
            "#[cfg(feature = \"device-{platform}\")] #[cfg(target_os = \"{platform}\")] {entry}"
        ))
        .is_empty());
    }
    assert!(application("#[path = \"portable.rs\"] pub mod portable; mod other {}").is_empty());
}

#[test]
fn rejects_owned_python_flat_implementations_and_invalid_rust() {
    for (path, text) in [
        ("tools/example.py", ""),
        ("legacy.pyi", ""),
        ("__pycache__/legacy.pyc", ""),
        ("legacy.pyo", ""),
        ("legacy.pyw", ""),
        ("legacy.pyz", ""),
        ("scripts/example.sh", "#!/bin/sh"),
        (
            "crates/fambuddy/src/application/example.rs",
            "fn example() {}",
        ),
        (
            "crates/fambuddy/src/storage/sqlcipher/example.rs",
            "fn example() {}",
        ),
        ("crates/fambud-simulator/src/example.rs", "fn example() {}"),
        ("crates/fambuddy-quality/src/example.rs", "fn example() {}"),
        (
            "crates/fambuddy/src/application/services/example.rs",
            "fn {",
        ),
        (
            "crates/fambuddy/src/application/services/example.rs",
            "fn example() nonsense;",
        ),
    ] {
        assert!(!inspect(&source(path, text)).is_empty(), "{path}");
    }
    for path in [
        "crates/fambuddy/src/application/mod.rs",
        "crates/fambud-simulator/src/main.rs",
        "crates/fambud-simulator/src/lib.rs",
        "scripts/verification/verify.sh",
    ] {
        assert!(inspect(&source(path, "")).is_empty());
    }
}

struct Sources(Vec<Source>);
impl SourceRepository for Sources {
    fn sources(&self) -> Result<Vec<Source>> {
        Ok(self.0.clone())
    }
}
#[test]
fn checker_reports_source_location_from_repository_port() {
    let issues = check(&Sources(vec![source("tools/bad.py", "pass")])).unwrap();
    assert_eq!(issues.len(), 1);
    assert!(issues[0].starts_with("tools/bad.py:1:"));
    assert!(check(&Sources(Vec::new())).unwrap().is_empty());
}

#[test]
fn native_device_modules_cannot_import_foreign_platforms_on_feature_alone() {
    let path = "crates/fambuddy-device/src/adapters/mod.rs";
    assert!(!inspect(&source(path, "#[cfg(feature = \"linux\")] pub mod linux;")).is_empty());
    assert!(inspect(&source(
        path,
        "#[cfg(all(feature = \"linux\", target_os = \"linux\"))] pub mod linux;"
    ))
    .is_empty());
}
