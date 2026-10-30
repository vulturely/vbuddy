use crate::{
    application::{
        ports::{display::AssetRepository, startup::RuntimeRepository},
        services::startup,
    },
    repositories::{display::FileAssets, runtime::RuntimeFiles},
};
use std::fs;
#[test]
fn bounded_runtime_reads_and_private_material_validation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file");
    let repository = RuntimeFiles;
    let config = crate::domain::configuration::Configuration {
        credential_file: path.clone(),
        ca: path.clone(),
        ..Default::default()
    };
    assert!(repository.read(&path, 8).is_err());
    fs::write(&path, "vrd_good\n").unwrap();
    assert_eq!(
        startup::gateway_material(&repository, &config)
            .unwrap()
            .credential,
        "vrd_good"
    );
    assert_eq!(
        startup::gateway_material(&repository, &config)
            .unwrap()
            .certificate,
        b"vrd_good\n"
    );
    assert!(repository.read(&path, 2).is_err());
    for value in ["bad", "vrd_has space"] {
        fs::write(&path, value).unwrap();
        assert!(startup::gateway_material(&repository, &config).is_err());
    }
    fs::write(&path, [0xff]).unwrap();
    assert!(startup::gateway_material(&repository, &config).is_err());
    fs::write(&path, "{}").unwrap();
    assert!(startup::configuration(&repository, &path).is_ok());
    fs::write(&path, r#"{"gateway":"http://remote.example"}"#).unwrap();
    assert!(startup::configuration(&repository, &path).is_err());
}
#[test]
fn immutable_assets_reject_escape_and_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("assets");
    fs::create_dir(&root).unwrap();
    fs::write(dir.path().join("private"), "secret").unwrap();
    let repository = FileAssets::new(&root).unwrap();
    assert!(repository.read("../private").unwrap().is_none());
    assert!(repository.read("missing").unwrap().is_none());
    assert!(repository.read(".").unwrap().is_none());
    for (extension, mime) in [
        ("html", "text/html; charset=utf-8"),
        ("js", "text/javascript; charset=utf-8"),
        ("css", "text/css; charset=utf-8"),
        ("svg", "image/svg+xml"),
        ("png", "image/png"),
        ("ico", "image/x-icon"),
        ("woff2", "font/woff2"),
        ("bin", "application/octet-stream"),
    ] {
        let name = format!("asset.{extension}");
        fs::write(root.join(&name), "body").unwrap();
        let asset = repository.read(&name).unwrap().unwrap();
        assert_eq!(asset.content_type, mime);
        assert_eq!(asset.body, b"body");
    }
    fs::write(root.join("large"), vec![0; 2 * 1024 * 1024 + 1]).unwrap();
    assert!(repository.read("large").unwrap().is_none());
    assert!(FileAssets::new(&root.join("missing")).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("private"), root.join("escape")).unwrap();
        assert!(repository.read("escape").unwrap().is_none());
    }
}

#[cfg(all(feature = "linux", target_os = "linux"))]
#[test]
fn browser_profiles_are_private_and_removed_with_all_children() {
    use crate::repositories::display::BrowserProfile;
    use std::os::unix::fs::PermissionsExt;
    let profile = BrowserProfile::create().unwrap();
    let path = profile.path().to_owned();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o700
    );
    fs::create_dir(path.join("nested")).unwrap();
    fs::write(path.join("nested/history"), "temporary only").unwrap();
    drop(profile);
    assert!(!path.exists());
}

#[test]
fn agent_startup_requires_dedicated_capture_uid_and_the_exact_pinned_voice() {
    use crate::{
        application::ports::deployment::ModelRepository,
        domain::deployment::{VOICE_ARTIFACTS, VOICE_MODEL},
    };
    use std::{
        cell::Cell,
        path::{Path, PathBuf},
    };
    struct Models {
        calls: Cell<usize>,
        bad_digest: bool,
        bad_rate: bool,
    }
    impl ModelRepository for Models {
        fn digest(&self, path: &Path) -> crate::Result<String> {
            self.calls.set(self.calls.get() + 1);
            Ok(if self.bad_digest {
                "invalid".into()
            } else {
                VOICE_ARTIFACTS
                    .iter()
                    .find(|(name, _)| path.ends_with(name))
                    .unwrap()
                    .1
                    .to_owned()
            })
        }
        fn model_json(&self, _: &Path) -> crate::Result<serde_json::Value> {
            Ok(serde_json::json!({"audio":{"sample_rate":if self.bad_rate {16000} else {22050}}}))
        }
        fn prepare(&self, _: &Path) -> crate::Result<()> {
            panic!("startup must never provision")
        }
        fn exists(&self, _: &Path) -> bool {
            panic!("startup must validate digests")
        }
        fn create_stage(&self, _: &Path) -> crate::Result<PathBuf> {
            panic!("startup must never download")
        }
        fn promote(&self, _: &Path, _: &Path) -> crate::Result<()> {
            panic!("startup must never promote")
        }
        fn remove_stage(&self, _: &Path) -> crate::Result<()> {
            panic!("startup must never remove")
        }
        fn extract(&self, _: &Path, _: &Path, _: &str) -> crate::Result<()> {
            panic!("startup must never extract")
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let mut config = crate::domain::configuration::Configuration::default();
    let models = Models {
        calls: Cell::new(0),
        bad_digest: false,
        bad_rate: false,
    };
    fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    // Old capture configuration is valid, but root must not own the capture peer.
    assert!(startup::configuration(&RuntimeFiles, &path).is_ok());
    assert!(startup::agent_configuration(&RuntimeFiles, &models, &path)
        .unwrap_err()
        .to_string()
        .contains("non-root"));
    assert_eq!(models.calls.get(), 0);
    config.capture_uid = 103;
    config.voice_model = dir.path().join(VOICE_MODEL);
    fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    assert_eq!(
        startup::agent_configuration(&RuntimeFiles, &models, &path)
            .unwrap()
            .voice_model,
        config.voice_model
    );
    for (bad_digest, bad_rate) in [(true, false), (false, true)] {
        let invalid = Models {
            calls: Cell::new(0),
            bad_digest,
            bad_rate,
        };
        assert!(startup::agent_configuration(&RuntimeFiles, &invalid, &path).is_err());
    }
    for voice in [
        PathBuf::from("model.onnx"),
        dir.path().join("unapproved.onnx"),
    ] {
        config.voice_model = voice;
        fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        assert!(startup::agent_configuration(&RuntimeFiles, &models, &path).is_err());
    }
    fs::write(&path, "not-json").unwrap();
    assert!(startup::agent_configuration(&RuntimeFiles, &models, &path).is_err());
}
