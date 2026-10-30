//! Synthetic offline text reader (Tesseract's command line); never reads images or opens
//! sockets. Its mode file says what it does with the photo on standard input.
use std::{
    io::{Read, Write},
    time::Duration,
};
fn main() {
    let executable = std::env::current_exe().unwrap();
    let mode = std::fs::read_to_string(executable.with_extension("mode")).unwrap();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let environment: Vec<String> = std::env::vars()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    let mut output = std::io::stdout();
    match mode.trim() {
        "echo" => {
            let mut photo = Vec::new();
            std::io::stdin().read_to_end(&mut photo).unwrap();
            let limits = std::fs::read_to_string("/proc/self/limits").unwrap_or_default();
            let limit = |name: &str| {
                limits
                    .lines()
                    .find(|line| line.starts_with(name))
                    .map(|line| {
                        line.split_whitespace()
                            .rev()
                            .nth(1)
                            .unwrap_or("")
                            .to_owned()
                    })
                    .unwrap_or_default()
            };
            writeln!(
                output,
                "Read {} bytes\nargs={}\nenv={}\ncwd={}\nfsize={}\ncore={}",
                photo.len(),
                arguments.join(" "),
                environment.join(" "),
                std::env::current_dir().unwrap().display(),
                limit("Max file size"),
                limit("Max core file size"),
            )
            .unwrap();
            for line in limits
                .lines()
                .filter(|line| line.starts_with("Max address space"))
            {
                writeln!(output, "{line}").unwrap();
            }
        }
        // Never reads its input, never answers.
        "hang" => std::thread::sleep(Duration::from_secs(60)),
        // Closes its output at once, then lingers.
        "linger" => {
            drop(output);
            unsafe_close_stdout();
            std::thread::sleep(Duration::from_secs(60));
        }
        "flood" => {
            let line = "word ".repeat(1000);
            for _ in 0..100 {
                if writeln!(output, "{line}").is_err() {
                    return;
                }
            }
        }
        "fail" => {
            writeln!(output, "partial").unwrap();
            std::process::exit(1);
        }
        mode => {
            // "file:<path>": tries to write a file, which its limits forbid.
            let path = mode.strip_prefix("file:").unwrap();
            std::fs::write(path, b"photo").unwrap();
            writeln!(output, "wrote a file").unwrap();
        }
    }
}
/// Standard output closed for good, as a reader that finished writing early.
fn unsafe_close_stdout() {
    extern "C" {
        fn close(fd: i32) -> i32;
    }
    unsafe {
        close(1);
    }
}
