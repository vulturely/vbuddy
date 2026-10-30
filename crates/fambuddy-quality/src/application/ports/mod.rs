use crate::domain::{Result, Source};
use serde_json::Value;

pub trait SourceRepository {
    fn sources(&self) -> Result<Vec<Source>>;
}

pub trait Reports {
    fn scope(&self) -> Result<Value>;
    fn report(&self) -> Result<Value>;
    fn relative(&self, filename: &str) -> Option<String>;
}
