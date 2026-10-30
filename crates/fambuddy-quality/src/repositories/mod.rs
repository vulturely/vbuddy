use crate::{
    application::ports::{Reports, SourceRepository},
    domain::{Result, Source},
};
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub struct Filesystem {
    root: PathBuf,
    scope: PathBuf,
    report: PathBuf,
}

impl Filesystem {
    pub fn new(root: &Path, scope: PathBuf, report: PathBuf) -> Result<Self> {
        Ok(Self {
            root: root.canonicalize().map_err(|e| e.to_string())?,
            scope,
            report,
        })
    }

    fn read_json(&self, path: &Path) -> Result<Value> {
        let path = if path.is_absolute() {
            path.to_owned()
        } else {
            self.root.join(path)
        };
        serde_json::from_str(&fs::read_to_string(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }

    fn collect(&self, directory: &Path, sources: &mut Vec<Source>) -> Result<()> {
        let mut entries = fs::read_dir(directory)
            .map_err(|e| e.to_string())?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            let path = entry.path();
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if ![
                    "target",
                    "node_modules",
                    "vendor",
                    ".git",
                    ".agents",
                    ".codex",
                    ".aws",
                    ".cache",
                    ".pnpm-store",
                    ".pytest_cache",
                    ".ruff_cache",
                ]
                .iter()
                .any(|name| entry.file_name() == *name)
                {
                    self.collect(&path, sources)?;
                }
            } else if crate::domain::python_artifact(&path)
                || ["rs", "sh"]
                    .iter()
                    .any(|extension| path.extension().is_some_and(|value| value == *extension))
            {
                sources.push(Source {
                    path: path
                        .strip_prefix(&self.root)
                        .map_err(|e| e.to_string())?
                        .to_owned(),
                    text: if crate::domain::python_artifact(&path) {
                        String::new()
                    } else {
                        fs::read_to_string(path).map_err(|e| e.to_string())?
                    },
                });
            }
        }
        Ok(())
    }
}

impl SourceRepository for Filesystem {
    fn sources(&self) -> Result<Vec<Source>> {
        let mut sources = Vec::new();
        self.collect(&self.root, &mut sources)?;
        Ok(sources)
    }
}

impl Reports for Filesystem {
    fn scope(&self) -> Result<Value> {
        self.read_json(&self.scope)
    }
    fn report(&self) -> Result<Value> {
        self.read_json(&self.report)
    }
    fn relative(&self, filename: &str) -> Option<String> {
        relative_path(&self.root, filename)
    }
}

pub fn relative_path(root: &Path, filename: &str) -> Option<String> {
    let path = Path::new(filename);
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return None;
    }
    let path = if path.is_absolute() {
        path.strip_prefix(root).ok()?
    } else {
        path
    };
    Some(
        path.components()
            .filter(|part| !matches!(part, Component::CurDir))
            .collect::<PathBuf>()
            .to_string_lossy()
            .replace('\\', "/"),
    )
}
