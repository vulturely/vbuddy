//! Synthetic arecord process fixture: bounded PCM only, no hardware access.
use std::{io::Write, time::Duration};
fn main() {
    let executable = std::env::current_exe().unwrap();
    std::fs::write(
        executable.with_extension("pid"),
        std::process::id().to_string(),
    )
    .unwrap();
    let mode = if std::env::args().any(|value| value == "enroll") {
        1
    } else {
        0
    };
    let mut pcm = [0; 640];
    pcm[0] = mode;
    let mut output = std::io::stdout();
    loop {
        if output.write_all(&pcm).and_then(|_| output.flush()).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
