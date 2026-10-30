use crate::{
    application::ports::Reports,
    domain::{CoverageResult, FileCoverage, Metric, Result},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub fn metric(covered: &Value, total: &Value) -> Result<Metric> {
    let covered = covered.as_u64().ok_or("Invalid covered count")?;
    let total = total.as_u64().ok_or("Invalid total count")?;
    if covered > total {
        return Err("Covered count exceeds total".into());
    }
    Ok(Metric { covered, total })
}

pub fn evaluate(repository: &impl Reports) -> Result<CoverageResult> {
    let scope = repository.scope()?;
    let paths = scope
        .get("rust")
        .and_then(Value::as_array)
        .ok_or("Missing Rust coverage scope")?;
    let mut selected = BTreeSet::new();
    if paths.is_empty() {
        return Err("Empty Rust coverage scope".into());
    }
    for value in paths {
        let path = value
            .as_str()
            .filter(|p| !p.is_empty())
            .ok_or("Invalid scope path")?;
        let normalized = repository
            .relative(path)
            .filter(|p| p == path)
            .ok_or("Invalid scope path")?;
        if !selected.insert(normalized) {
            return Err("Duplicate scope path".into());
        }
    }
    let report = repository.report()?;
    if report.get("type").and_then(Value::as_str) != Some("llvm.coverage.json.export") {
        return Err("Expected an LLVM coverage JSON export".into());
    }
    let mut available = BTreeMap::new();
    for export in report
        .get("data")
        .and_then(Value::as_array)
        .ok_or("Missing LLVM data")?
    {
        for file in export
            .get("files")
            .and_then(Value::as_array)
            .ok_or("Missing LLVM files")?
        {
            let filename = file
                .get("filename")
                .and_then(Value::as_str)
                .ok_or("Invalid LLVM filename")?;
            if let Some(path) = repository.relative(filename) {
                if available.insert(path, file).is_some() {
                    return Err("Duplicate coverage report entry".into());
                }
            }
        }
    }
    let mut result = CoverageResult {
        files: Vec::new(),
        failures: Vec::new(),
    };
    for path in selected {
        let Some(file) = available.get(&path) else {
            result
                .failures
                .push(format!("{path}: missing coverage data"));
            continue;
        };
        let lines = metric(
            &file["summary"]["lines"]["covered"],
            &file["summary"]["lines"]["count"],
        )?;
        let regions = metric(
            &file["summary"]["regions"]["covered"],
            &file["summary"]["regions"]["count"],
        )?;
        for (name, value) in [("lines", &lines), ("regions", &regions)] {
            if value.total == 0 {
                result
                    .failures
                    .push(format!("{path}: no executable {name} measured"));
            } else if !value.passes() {
                result
                    .failures
                    .push(format!("{path}: {name} {:.2}% < 90%", value.percent()));
            }
        }
        result.files.push(FileCoverage {
            path,
            lines,
            regions,
        });
    }
    Ok(result)
}
