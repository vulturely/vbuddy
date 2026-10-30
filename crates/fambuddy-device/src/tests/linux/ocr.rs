//! The offline text reader's process bounds with a synthetic reader, and the real
//! Tesseract on a generated photo where it is installed (the Linux Docker suite).
use super::*;
use std::{path::Path, process::Command, sync::OnceLock};

static BINARY: OnceLock<tempfile::TempDir> = OnceLock::new();
/// A synthetic reader in its own directory, doing `mode`.
fn fixture(mode: &str) -> (tempfile::TempDir, PathBuf) {
    let binary = BINARY.get_or_init(|| {
        let directory = tempfile::tempdir().unwrap();
        let output = Command::new("rustc")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr_process.rs"))
            .arg("-o")
            .arg(directory.path().join("reader"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        directory
    });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("reader");
    std::fs::hard_link(binary.path().join("reader"), &path).unwrap();
    std::fs::write(path.with_extension("mode"), mode).unwrap();
    (directory, path)
}
fn reader(program: PathBuf, time: Duration) -> Tesseract {
    Tesseract {
        program,
        limits: Limits {
            time,
            ..Limits::default()
        },
    }
}

#[test]
fn the_photo_goes_in_on_standard_input_to_a_bounded_reader_without_environment() {
    let (_directory, program) = fixture("echo");
    // Larger than a pipe holds, so it is written while the reader reads.
    let photo = vec![7; 200_000];
    let text = reader(program, Duration::from_secs(10))
        .read(&photo)
        .unwrap();
    assert!(text.starts_with("Read 200000 bytes\n"), "{text}");
    assert!(text.contains("\nargs=stdin stdout -l eng\n"), "{text}");
    assert!(text.contains("\nenv=OMP_THREAD_LIMIT=1\n"), "{text}");
    assert!(text.contains("\ncwd=/\n"), "{text}");
    assert!(text.contains("\nfsize=0\n"), "{text}");
    assert!(text.contains("\ncore=0\n"), "{text}");
    let memory = Limits::default().memory.to_string();
    assert!(
        text.lines()
            .any(|line| line.starts_with("Max address space") && line.contains(&memory)),
        "{text}"
    );
}

#[test]
fn a_reader_that_hangs_floods_fails_or_writes_files_gives_no_text() {
    let started = Instant::now();
    let (_directory, program) = fixture("hang");
    assert!(reader(program, Duration::from_millis(300))
        .read(&vec![1; 200_000])
        .is_err());
    let (_directory, program) = fixture("linger");
    assert!(reader(program, Duration::from_millis(300))
        .read(b"photo")
        .is_err());
    assert!(started.elapsed() < Duration::from_secs(5));
    let (_directory, program) = fixture("flood");
    assert!(reader(program, Duration::from_secs(10))
        .read(b"photo")
        .is_err());
    let (_directory, program) = fixture("fail");
    assert!(reader(program, Duration::from_secs(10))
        .read(b"photo")
        .is_err());
    let (directory, program) = fixture("file");
    let written = directory.path().join("photo.jpg");
    std::fs::write(
        program.with_extension("mode"),
        format!("file:{}", written.display()),
    )
    .unwrap();
    assert!(reader(program, Duration::from_secs(10))
        .read(b"photo")
        .is_err());
    // It may create the file, but not put a byte of the photo in it.
    assert!(std::fs::read(&written).unwrap_or_default().is_empty());
    assert!(reader(
        "/nonexistent-fambuddy-reader".into(),
        Duration::from_secs(1)
    )
    .read(b"photo")
    .is_err());
}

/// A 5 by 7 dot letter, top row first.
fn glyph(letter: char) -> [&'static str; 7] {
    match letter {
        'H' => [
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
        'E' => [
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ],
        'L' => [
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
        'O' => [
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
        _ => ["....."; 7],
    }
}
/// A JPEG photo of a white page with `text` in large black letters, made with FFmpeg.
fn photo(text: &str) -> Vec<u8> {
    const SCALE: usize = 12;
    const MARGIN: usize = 60;
    let columns = text.chars().count() * 6;
    let (width, height) = (columns * SCALE + 2 * MARGIN, 7 * SCALE + 2 * MARGIN);
    let mut pixels = vec![255_u8; width * height];
    for (index, letter) in text.chars().enumerate() {
        for (row, line) in glyph(letter).iter().enumerate() {
            for (column, dot) in line.chars().enumerate() {
                if dot != '#' {
                    continue;
                }
                for y in 0..SCALE {
                    for x in 0..SCALE {
                        let top = MARGIN + row * SCALE + y;
                        let left = MARGIN + (index * 6 + column) * SCALE + x;
                        pixels[top * width + left] = 0;
                    }
                }
            }
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let page = directory.path().join("page.pgm");
    let mut image = format!("P5\n{width} {height}\n255\n").into_bytes();
    image.extend(pixels);
    std::fs::write(&page, image).unwrap();
    let jpeg = directory.path().join("page.jpg");
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&page)
        .args(["-pix_fmt", "yuvj420p", "-q:v", "3"])
        .arg(&jpeg)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::read(jpeg).unwrap()
}

#[test]
fn tesseract_reads_a_photo_of_a_page_offline() {
    if !Path::new(PROGRAM).exists() {
        eprintln!(
            "skipped: {PROGRAM} is not installed (apt-get install tesseract-ocr tesseract-ocr-eng)"
        );
        return;
    }
    let photo = photo("HELLO");
    crate::application::services::capture::camera::validate_jpeg(&photo).unwrap();
    let text = Tesseract::default().read(&photo).unwrap();
    assert!(text.to_uppercase().contains("HELLO"), "{text:?}");
    assert_eq!(fambuddy::domain::actions::reading::clean(&text), "HELLO");
}
