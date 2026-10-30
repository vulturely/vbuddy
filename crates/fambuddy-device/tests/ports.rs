//! Fixed cue and repository-error contracts are shared by every native host.
use fambuddy_device::application::ports::{deployment::ConfigurationRepository, runtime::Notice};
use std::path::Path;
struct Configuration {
    body: Option<&'static str>,
}
impl ConfigurationRepository for Configuration {
    fn text(&self, _: &Path) -> fambuddy_device::Result<String> {
        self.body
            .map(str::to_owned)
            .ok_or_else(|| "Configuration unavailable".into())
    }
    fn exists(&self, _: &Path) -> bool {
        self.body.is_some()
    }
}
#[test]
fn repository_json_preserves_parse_and_read_failures() {
    let path = Path::new("agent.json");
    assert_eq!(
        Configuration {
            body: Some(r#"{"muted":true}"#)
        }
        .json(path)
        .unwrap()["muted"],
        true
    );
    assert!(Configuration {
        body: Some("malformed")
    }
    .json(path)
    .is_err());
    assert!(Configuration { body: None }.json(path).is_err());
}
#[test]
fn status_notices_are_fixed_and_cannot_carry_remote_answer_text() {
    assert_eq!(Notice::Paired.phrase(), "I am paired");
    assert_eq!(Notice::Listening.phrase(), "I am listening now");
}
