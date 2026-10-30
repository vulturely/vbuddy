use crate::{
    application::{
        ports::diagnostics::{RecognitionEngine, SpeechEngine},
        services::diagnostics::*,
    },
    Result,
};
use std::io::Write;
struct Speech {
    mode: u8,
}
impl SpeechEngine for Speech {
    fn synthesize(&mut self, _: &str, output: &mut dyn Write) -> Result<()> {
        match self.mode {
            0 => output.write_all(&vec![0; 44100])?,
            1 => {}
            2 => output.write_all(&[0])?,
            3 => output.write_all(&vec![0; 22050 * 2 * 30 + 1])?,
            _ => return Err("Synthetic engine failure".into()),
        }
        output.flush()?;
        Ok(())
    }
}
struct Recognition {
    mode: u8,
}
impl RecognitionEngine for Recognition {
    fn accept(&mut self, _: &[u8]) -> Result<Option<Vec<u8>>> {
        match self.mode {
            0 => Ok(Some(serde_json::to_vec(
                &serde_json::json!({"spk":vec![0.;128]}),
            )?)),
            1 => Ok(None),
            2 => Ok(Some(b"invalid".to_vec())),
            _ => Err("Synthetic recognition failure".into()),
        }
    }
}
#[test]
fn synthetic_diagnostics_measure_real_callbacks_without_hardware() {
    let measurements = benchmark_voice(&mut Speech { mode: 0 }).unwrap();
    assert_eq!(measurements.len(), 2);
    assert_eq!(measurements[0].audio_seconds, 1.0);
    assert!(measurements[0].first_chunk_seconds.is_some());
    assert!(measurements[0].real_time_factor.is_finite());
    for mode in 1..5 {
        assert!(benchmark_voice(&mut Speech { mode }).is_err());
    }
    let result =
        benchmark_recognition(&mut Speech { mode: 0 }, &mut Recognition { mode: 0 }).unwrap();
    assert_eq!(result["completed_utterance"], true);
    assert_eq!(result["speaker_embedding"], true);
    let result =
        benchmark_recognition(&mut Speech { mode: 0 }, &mut Recognition { mode: 1 }).unwrap();
    assert_eq!(result["completed_utterance"], false);
    for mode in [2, 3] {
        assert!(benchmark_recognition(&mut Speech { mode: 0 }, &mut Recognition { mode }).is_err());
    }
    assert!(benchmark_recognition(&mut Speech { mode: 4 }, &mut Recognition { mode: 0 }).is_err());
    assert_eq!(resample(&[0, 0, 0, 0]).unwrap(), [0, 0]);
    for pcm in [vec![], vec![0], vec![0; 22050 * 2 * 30 + 2]] {
        assert!(resample(&pcm).is_err());
    }
}

use crate::application::ports::{
    deployment::ModelRepository,
    diagnostics::{RecognitionFactory, RecognitionPaths, SpeechFactory, VoicePaths},
};
use std::path::{Path, PathBuf};
struct Models {
    valid: bool,
}
impl ModelRepository for Models {
    fn prepare(&self, _: &Path) -> Result<()> {
        unreachable!()
    }
    fn digest(&self, path: &Path) -> Result<String> {
        Ok(if self.valid {
            crate::domain::deployment::VOICE_ARTIFACTS
                .iter()
                .find(|(name, _)| path.file_name().is_some_and(|file| file == *name))
                .unwrap()
                .1
                .into()
        } else {
            "invalid".into()
        })
    }
    fn model_json(&self, _: &Path) -> Result<serde_json::Value> {
        Ok(serde_json::json!({"audio":{"sample_rate":22050}}))
    }
    fn exists(&self, _: &Path) -> bool {
        unreachable!()
    }
    fn create_stage(&self, _: &Path) -> Result<PathBuf> {
        unreachable!()
    }
    fn promote(&self, _: &Path, _: &Path) -> Result<()> {
        unreachable!()
    }
    fn remove_stage(&self, _: &Path) -> Result<()> {
        unreachable!()
    }
    fn extract(&self, _: &Path, _: &Path, _: &str) -> Result<()> {
        unreachable!()
    }
}
struct Factory {
    fail_speech: bool,
    fail_recognition: bool,
}
impl SpeechFactory for Factory {
    type Engine = Speech;
    fn open_speech(&self, _: &Path, _: &Path) -> Result<Speech> {
        if self.fail_speech {
            Err("speech open failure".into())
        } else {
            Ok(Speech { mode: 0 })
        }
    }
}
impl RecognitionFactory for Factory {
    type Engine = Recognition;
    fn open_recognition(&self, _: &Path, _: &Path) -> Result<Recognition> {
        if self.fail_recognition {
            Err("recognition open failure".into())
        } else {
            Ok(Recognition { mode: 0 })
        }
    }
}
#[test]
fn reports_validate_pinned_models_before_factories_and_preserve_measurements() {
    let directory = Path::new("voice");
    let data = Path::new("test-data");
    let model = Path::new("recognizer");
    let speaker = Path::new("speaker");
    let voice = directory.join(crate::domain::deployment::VOICE_MODEL);
    let paths = || RecognitionPaths {
        model,
        speaker,
        voice: &voice,
        data,
    };
    let factory = Factory {
        fail_speech: false,
        fail_recognition: false,
    };
    let report = voice_report(
        &Models { valid: true },
        &factory,
        VoicePaths { directory, data },
    )
    .unwrap();
    assert_eq!(report["mode"], "cold_native_synthesis");
    assert_eq!(report["samples"].as_array().unwrap().len(), 2);
    assert!(voice_report(
        &Models { valid: false },
        &factory,
        VoicePaths { directory, data }
    )
    .is_err());
    assert!(voice_report(
        &Models { valid: true },
        &Factory {
            fail_speech: true,
            fail_recognition: false
        },
        VoicePaths { directory, data }
    )
    .is_err());
    let report = recognition_report(&Models { valid: true }, &factory, &factory, paths()).unwrap();
    assert_eq!(report["completed_utterance"], true);
    assert!(report["load_seconds"].as_f64().unwrap() >= 0.0);
    assert!(recognition_report(&Models { valid: false }, &factory, &factory, paths()).is_err());
    for failing in [
        Factory {
            fail_speech: true,
            fail_recognition: false,
        },
        Factory {
            fail_speech: false,
            fail_recognition: true,
        },
    ] {
        assert!(recognition_report(&Models { valid: true }, &failing, &failing, paths()).is_err());
    }
    for wrong in [Path::new("/"), Path::new("voice/wrong.onnx")] {
        assert!(recognition_report(
            &Models { valid: true },
            &factory,
            &factory,
            RecognitionPaths {
                model,
                speaker,
                voice: wrong,
                data
            }
        )
        .is_err());
    }
}
#[cfg(all(target_os = "linux", feature = "linux"))]
#[test]
fn native_diagnostic_factories_use_real_abi_without_acoustic_models() {
    use crate::adapters::linux::diagnostics::{self as native, NativeEngines};
    let directory = tempfile::tempdir().unwrap();
    let library = directory.path().join("native.so");
    let output = std::process::Command::new("rustc")
        .args([
            "--edition=2021",
            "--crate-type=cdylib",
            "--crate-name",
            "diagnostic_abi",
        ])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native_abi.rs"))
        .arg("-o")
        .arg(&library)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let abi = unsafe { libloading::Library::new(&library).unwrap() };
    let factory = NativeEngines {
        piper: library.clone(),
        vosk: library.clone(),
    };
    let model = Path::new("recognizer");
    let speaker = Path::new("speaker");
    let data = Path::new("test-data");
    let voice = Path::new("voice").join(crate::domain::deployment::VOICE_MODEL);
    let report = voice_report(
        &Models { valid: true },
        &factory,
        VoicePaths {
            directory: Path::new("voice"),
            data,
        },
    )
    .unwrap();
    assert_eq!(report["samples"].as_array().unwrap().len(), 2);
    assert!(recognition_report(
        &Models { valid: true },
        &factory,
        &factory,
        RecognitionPaths {
            model,
            speaker,
            voice: &voice,
            data
        }
    )
    .unwrap()["load_seconds"]
        .is_number());
    let missing = NativeEngines {
        piper: directory.path().join("missing.so"),
        vosk: directory.path().join("missing.so"),
    };
    let mut speech = missing.open_speech(&voice, data).unwrap();
    assert!(speech
        .synthesize("Approved synthetic text", &mut vec![])
        .is_err());
    assert!(missing.open_recognition(model, speaker).is_err());
    assert!(native::benchmark_voice(directory.path(), data).is_err());
    assert!(native::benchmark_recognition(model, speaker, &voice, data).is_err());
    for index in 0..4 {
        assert_eq!(
            unsafe {
                abi.get::<unsafe extern "C" fn(usize) -> usize>(b"fixture_count\0")
                    .unwrap()(index)
            },
            0,
            "native object leak"
        );
    }
}
