use std::path::PathBuf;

pub fn python_artifact(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|value| {
        ["py", "pyi", "pyc", "pyo", "pyw", "pyz"]
            .iter()
            .any(|extension| value == *extension)
    })
}

pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone)]
pub struct Source {
    pub path: PathBuf,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Issue {
    pub line: usize,
    pub message: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Metric {
    pub covered: u64,
    pub total: u64,
}

impl Metric {
    pub fn percent(&self) -> f64 {
        if self.total == 0 {
            100.0
        } else {
            self.covered as f64 * 100.0 / self.total as f64
        }
    }
    pub fn passes(&self) -> bool {
        u128::from(self.covered) * 100 >= u128::from(self.total) * 90
    }
}

#[derive(Debug)]
pub struct FileCoverage {
    pub path: String,
    pub lines: Metric,
    pub regions: Metric,
}

#[derive(Debug)]
pub struct CoverageResult {
    pub files: Vec<FileCoverage>,
    pub failures: Vec<String>,
}
