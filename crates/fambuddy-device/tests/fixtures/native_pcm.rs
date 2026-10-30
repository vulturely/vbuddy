//! Native microphone fixture: deterministic PCM, no microphone or audio device.
use std::io::Write;
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(
        args,
        [
            "-q",
            "-D",
            "fixture-mic",
            "-t",
            "raw",
            "-f",
            "S16_LE",
            "-r",
            "16000",
            "-c",
            "1"
        ]
    );
    std::io::stdout().lock().write_all(&[1; 9600]).unwrap();
}
