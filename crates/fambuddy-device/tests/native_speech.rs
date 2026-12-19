//! Native ABI plumbing only: no acoustic models, microphone or voice quality assertions.
#![cfg(all(feature = "linux", target_os = "linux"))]
use fambuddy_device::adapters::linux::{recognition::VoskRecognizer, speech};
use libloading::Library;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, MutexGuard, OnceLock},
};

static SERIAL: Mutex<()> = Mutex::new(());
static LIBRARIES: OnceLock<tempfile::TempDir> = OnceLock::new();

struct Fixture {
    _serial: MutexGuard<'static, ()>,
    library: Library,
    path: PathBuf,
    missing: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let serial = SERIAL.lock().unwrap();
        let directory = LIBRARIES.get_or_init(|| {
            let directory = tempfile::tempdir().unwrap();
            for missing in [false, true] {
                let mut command = Command::new("rustc");
                command
                    .args([
                        "--edition=2021",
                        "--crate-type=cdylib",
                        "--crate-name",
                        "native_abi",
                    ])
                    .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native_abi.rs"))
                    .arg("-o")
                    .arg(
                        directory
                            .path()
                            .join(if missing { "missing.so" } else { "native.so" }),
                    );
                if missing {
                    command.args(["--cfg", "missing_symbols"]);
                }
                let output = command.output().unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            directory
        });
        let path = directory.path().join("native.so");
        // SAFETY: fixture ABI is compiled above from the checked-in Rust source.
        let library = unsafe { Library::new(&path).unwrap() };
        unsafe {
            library
                .get::<unsafe extern "C" fn()>(b"fixture_reset\0")
                .unwrap()()
        };
        Self {
            _serial: serial,
            library,
            path,
            missing: directory.path().join("missing.so"),
        }
    }
    fn count(&self, index: usize) -> usize {
        // SAFETY: signature matches the fixture's fixed counter inspection ABI.
        unsafe {
            self.library
                .get::<unsafe extern "C" fn(usize) -> usize>(b"fixture_count\0")
                .unwrap()(index)
        }
    }
    fn no_objects(&self) {
        for index in 0..4 {
            assert_eq!(self.count(index), 0, "leaked native object {index}");
        }
    }
    fn synthesize(
        &self,
        model: &str,
        text: &str,
        writer: &mut impl Write,
    ) -> fambuddy_device::Result<()> {
        speech::synthesize_library(
            &self.path,
            Path::new(model),
            text,
            Path::new("test-data"),
            writer,
        )
    }
}

#[test]
fn recognition_validates_frames_copies_json_resets_and_frees_including_partial_initialization() {
    let fixture = Fixture::new();
    let open = |model: &str, speaker: &str| {
        VoskRecognizer::open_library(&fixture.path, Path::new(model), Path::new(speaker))
    };
    for (model, speaker, expected) in [
        ("model-fail", "speaker", "Recognition model unavailable"),
        ("model", "speaker-fail", "Speaker model unavailable"),
        ("recognizer-fail", "speaker", "Recognizer unavailable"),
    ] {
        let error = open(model, speaker).err().unwrap().to_string();
        assert!(error.contains(expected), "{error}");
        fixture.no_objects();
    }
    assert!(VoskRecognizer::open(Path::new("nul\0model"), Path::new("speaker")).is_err());
    assert!(open("nul\0model", "speaker").is_err());
    assert!(open("model", "nul\0speaker").is_err());
    assert!(VoskRecognizer::open_library(
        Path::new("/missing/native.so"),
        Path::new("model"),
        Path::new("speaker")
    )
    .is_err());
    assert!(VoskRecognizer::open_library(
        &fixture.missing,
        Path::new("model"),
        Path::new("speaker")
    )
    .is_err());
    fixture.no_objects();
    let mut recognizer = open("model", "speaker").unwrap();
    for index in 0..3 {
        assert_eq!(fixture.count(index), 1);
    }
    assert_eq!(fixture.count(5), 1);
    for frame in [vec![], vec![1], vec![0; 4098]] {
        assert!(recognizer.accept(&frame).is_err());
    }
    assert_eq!(recognizer.accept(&[0; 4096]).unwrap(), None);
    let json = recognizer.accept(&[1, 0]).unwrap().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&json).unwrap()["text"],
        "hello buddy"
    );
    assert!(recognizer
        .accept(&[2, 0])
        .unwrap_err()
        .to_string()
        .contains("unavailable"));
    assert!(recognizer
        .accept(&[3, 0])
        .unwrap_err()
        .to_string()
        .contains("exceeds limit"));
    assert!(recognizer
        .accept(&[4, 0])
        .unwrap_err()
        .to_string()
        .contains("failed"));
    assert!(
        String::from_utf8(json).unwrap().contains("hello buddy"),
        "result must be owned before next native call"
    );
    recognizer.reset();
    assert_eq!(fixture.count(4), 1);
    drop(recognizer);
    fixture.no_objects();
}

#[test]
fn speech_converts_clamps_and_streams_pcm_and_frees_every_success_and_error_path() {
    let fixture = Fixture::new();
    // Public entry points must reject unauthorized/invalid text before attempting native loading.
    assert!(speech::synthesize(Path::new("model"), " ", &mut io::sink()).is_err());
    assert!(speech::synthesize_with_data(
        Path::new("model"),
        "",
        Path::new("custom-data"),
        &mut io::sink()
    )
    .is_err());
    let expected = [-32767i16, -32767, -16384, 0, 16384, 32767, 32767]
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect::<Vec<_>>();
    // "done" is how libpiper ends every phrase: the last audio arrives with PIPER_DONE.
    for mode in ["success", "last", "done"] {
        let mut pcm = Vec::new();
        fixture.synthesize("model", mode, &mut pcm).unwrap();
        assert_eq!(pcm, expected);
        fixture.no_objects();
    }
    let mut pcm = Vec::new();
    fixture.synthesize("model", "empty", &mut pcm).unwrap();
    assert!(pcm.is_empty());
    fixture.no_objects();
    for (model, mode, expected) in [
        ("create-fail", "hello", "voice unavailable"),
        ("model", "start-fail", "synthesis failed"),
        ("model", "next-fail", "synthesis failed"),
        ("model", "wrong-rate", "Invalid offline audio"),
        ("model", "oversized", "Invalid offline audio"),
        ("model", "null", "Invalid offline audio"),
        ("model", "nan", "Invalid offline sample"),
        ("model", "infinite", "Invalid offline sample"),
        ("model", "limit", "exceeds deadline"),
    ] {
        let error = fixture
            .synthesize(model, mode, &mut io::sink())
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{model}/{mode}: {error}");
        fixture.no_objects();
    }
    for (model, text, data) in [
        ("model", "", "test-data"),
        ("model", "   ", "test-data"),
        ("nul\0model", "hello", "test-data"),
        ("model", "nul\0text", "test-data"),
        ("model", "hello", "nul\0data"),
    ] {
        assert!(speech::synthesize_library(
            &fixture.path,
            Path::new(model),
            text,
            Path::new(data),
            &mut io::sink()
        )
        .is_err());
        fixture.no_objects();
    }
    assert!(fixture
        .synthesize("model", &"x".repeat(8001), &mut io::sink())
        .is_err());
    assert!(speech::synthesize_library(
        Path::new("/missing/native.so"),
        Path::new("model"),
        "hello",
        Path::new("test-data"),
        &mut io::sink()
    )
    .is_err());
    assert!(speech::synthesize_library(
        &fixture.missing,
        Path::new("model"),
        "hello",
        Path::new("test-data"),
        &mut io::sink()
    )
    .is_err());
    fixture.no_objects();
    for fail_flush in [false, true] {
        let freed = fixture.count(6);
        let error = fixture
            .synthesize("model", "success", &mut FailedOutput { fail_flush })
            .unwrap_err();
        assert!(error.to_string().contains(if fail_flush {
            "flush failed"
        } else {
            "write failed"
        }));
        assert_eq!(fixture.count(6), freed + 1);
        fixture.no_objects();
    }
}

struct FailedOutput {
    fail_flush: bool,
}
impl Write for FailedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.fail_flush {
            Ok(bytes.len())
        } else {
            Err(io::Error::other("write failed"))
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.fail_flush {
            Err(io::Error::other("flush failed"))
        } else {
            Ok(())
        }
    }
}
