//! Synthetic V4L2 process fixture; never opens hardware or IP sockets.
use std::{io::Write, time::Duration};
fn main() {
    let executable = std::env::current_exe().unwrap();
    std::fs::write(
        executable.with_extension("pid"),
        std::process::id().to_string(),
    )
    .unwrap();
    let mode = std::fs::read_to_string(executable.with_extension("mode")).unwrap();
    let mut output = std::io::stdout();
    let image = [255, 216, 255, 192, 0, 8, 8, 0, 16, 0, 16, 1, 255, 217];
    match mode.as_str() {
        "eof" => return,
        "frame" => {
            output.write_all(&image).unwrap();
            output.flush().unwrap();
        }
        "partial" => {
            output.write_all(&image[..7]).unwrap();
            output.flush().unwrap();
            std::thread::sleep(Duration::from_millis(40));
            output.write_all(&image[7..]).unwrap();
            output.flush().unwrap();
        }
        _ => {}
    }
    std::thread::sleep(Duration::from_secs(60));
}
