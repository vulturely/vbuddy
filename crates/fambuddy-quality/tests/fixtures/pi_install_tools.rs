//! Hermetic installer command fixture. Never uses root privileges or the network.
#![cfg(all(feature = "linux", target_os = "linux"))]
use std::{fs, io::Write, path::PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let tool = PathBuf::from(&args[0]);
    let tool = tool.file_name().unwrap().to_str().unwrap();
    match tool {
        "uname" => println!(
            "{}",
            if args[1] == "-s" {
                "Linux".into()
            } else {
                std::env::var("BUDDY_TEST_ARCH").unwrap_or("aarch64".into())
            }
        ),
        "id" => println!("{}", std::env::var("BUDDY_TEST_UID").unwrap_or("0".into())),
        "getconf" => println!(
            "{}",
            std::env::var("BUDDY_TEST_GLIBC").unwrap_or("glibc 2.36".into())
        ),
        "curl" => {
            if std::env::var_os("BUDDY_TEST_DOWNLOAD_FAIL").is_some() {
                std::process::exit(22);
            }
            let url = args.iter().find(|v| v.starts_with("https://")).unwrap();
            assert!(url.starts_with("https://github.com/swavan/vbuddy/releases/"));
            log(&format!("download {url}"));
            let filename = url.rsplit('/').next().unwrap();
            assert!(matches!(
                filename,
                "SHA256SUMS" | "vbuddy-raspberry-pi-aarch64.tar.gz"
            ));
            let output = &args[args.iter().position(|v| v == "--output").unwrap() + 1];
            fs::copy(
                PathBuf::from(std::env::var_os("BUDDY_TEST_ASSETS").unwrap()).join(filename),
                output,
            )
            .unwrap();
        }
        "fambuddy-device" => {
            log(&format!("native {}", args[1..].join("|")));
            match args[1].as_str() {
                "voice-model" | "install-models" => {
                    let directory =
                        &args[args.iter().position(|v| v == "--directory").unwrap() + 1];
                    fs::create_dir_all(directory).unwrap();
                }
                "install-system" | "upgrade" => {
                    use std::os::unix::fs::PermissionsExt;
                    let repo =
                        PathBuf::from(&args[args.iter().position(|v| v == "--repo").unwrap() + 1]);
                    assert_eq!(
                        fs::read(repo.join("target/native/lib/libpiper.so")).unwrap(),
                        b"reviewed fixture SDK"
                    );
                    assert!(repo.join("models/voice").is_dir());
                    for path in [
                        &repo,
                        &repo.join("target"),
                        &repo.join("target/release"),
                        &repo.join("target/release/fambuddy-device"),
                    ] {
                        assert_eq!(
                            fs::metadata(path).unwrap().permissions().mode() & 0o055,
                            0o055
                        );
                    }
                }
                _ => panic!("Unexpected native command"),
            }
            if std::env::var("BUDDY_TEST_NATIVE_FAIL").ok().as_deref() == Some(&args[1]) {
                std::process::exit(1);
            }
        }
        _ => panic!("Unexpected fixture tool: {tool}"),
    }
}
fn log(value: &str) {
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::var_os("BUDDY_INSTALL_TEST_LOG").unwrap())
        .unwrap();
    writeln!(log, "{value}").unwrap();
}
