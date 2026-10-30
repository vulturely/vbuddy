use crate::{
    application::services::{coding_rules, coverage},
    domain::Result,
    repositories::Filesystem,
};
use std::path::{Path, PathBuf};

pub fn run(arguments: Vec<String>) -> Result<bool> {
    run_at(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        arguments,
    )
}

pub(crate) fn run_at(root: &Path, arguments: Vec<String>) -> Result<bool> {
    let mut scope = PathBuf::from("crates/fambuddy-quality/coverage-scope.json");
    let mut report = PathBuf::from("target/coverage/rust.json");
    let command = arguments
        .first()
        .map(String::as_str)
        .ok_or("Use coding-rules or coverage")?;
    let mut options = arguments.iter().skip(1);
    while let Some(option) = options.next() {
        let value = options.next().ok_or("Missing option value")?;
        match option.as_str() {
            "--scope" => scope = value.into(),
            "--report" => report = value.into(),
            _ => return Err("Unknown option".into()),
        }
    }
    let repository = Filesystem::new(root, scope, report)?;
    match command {
        "coding-rules" => {
            let issues = coding_rules::check(&repository)?;
            for issue in &issues {
                println!("{issue}");
            }
            if issues.is_empty() {
                println!("Coding rules passed.");
            }
            Ok(issues.is_empty())
        }
        "coverage" => {
            let result = coverage::evaluate(&repository)?;
            for file in &result.files {
                println!(
                    "{}: lines={:.2}% regions={:.2}%",
                    file.path,
                    file.lines.percent(),
                    file.regions.percent()
                );
            }
            for failure in &result.failures {
                println!("FAIL: {failure}");
            }
            Ok(result.failures.is_empty())
        }
        _ => Err("Use coding-rules or coverage".into()),
    }
}
