//! Recorded Raspberry Pi hardware (tests/fixtures/hardware/<profile>): the `/proc` and
//! `/sys` files under a fake system root, and each detection command's output.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub fn profile(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/hardware")
        .join(name)
}
fn recorded(name: &str, file: &str) -> Vec<u8> {
    fs::read(profile(name).join(file)).unwrap_or_default()
}
/// Write the profile's `/proc` and `/sys` files below `system`.
pub fn install_system(name: &str, system: &Path) {
    for (file, path) in [
        ("model", "proc/device-tree/model"),
        ("cpuinfo", "proc/cpuinfo"),
        ("meminfo", "proc/meminfo"),
    ] {
        let target = system.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, recorded(name, file)).unwrap();
    }
    for line in String::from_utf8(recorded(name, "drm")).unwrap().lines() {
        let (connector, status) = line.split_once(' ').unwrap();
        let directory = system.join("sys/class/drm").join(connector);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("status"), format!("{status}\n")).unwrap();
    }
}
/// Detection command lines (program and arguments joined by spaces) and their output.
pub fn outputs(name: &str, system: &Path) -> BTreeMap<String, Vec<u8>> {
    let drm = system.join("sys/class/drm");
    let connectors = String::from_utf8(recorded(name, "drm"))
        .unwrap()
        .lines()
        .map(|line| format!("{}\n", drm.join(line.split(' ').next().unwrap()).display()))
        .collect::<String>();
    let mut outputs = BTreeMap::from([
        ("aplay -l".to_owned(), recorded(name, "aplay")),
        ("arecord -l".into(), recorded(name, "arecord")),
        (
            "v4l2-ctl --list-devices".into(),
            recorded(name, "v4l2-list"),
        ),
        (
            "rpicam-hello --list-cameras".into(),
            recorded(name, "rpicam"),
        ),
        (
            format!(
                "find {} -mindepth 1 -maxdepth 1 -name card*-*",
                drm.display()
            ),
            connectors.into_bytes(),
        ),
        (
            "nmcli --terse --fields TYPE,STATE device".into(),
            recorded(name, "nmcli"),
        ),
    ]);
    for entry in fs::read_dir(profile(name)).unwrap() {
        let file = entry.unwrap().file_name().to_string_lossy().into_owned();
        if let Some(node) = file.strip_prefix("v4l2-video") {
            outputs.insert(
                format!("v4l2-ctl --device /dev/video{node} --info"),
                recorded(name, &file),
            );
        }
    }
    outputs
}
