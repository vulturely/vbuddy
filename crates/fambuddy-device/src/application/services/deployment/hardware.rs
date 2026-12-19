//! Detect a Raspberry Pi's board, memory, audio, cameras, displays and Wi-Fi manager
//! through the host-command and configuration ports; `domain::hardware` decides.
use crate::{
    application::ports::deployment::{ConfigurationRepository, DeploymentHost},
    domain::{deployment::CommandSpec, hardware::*},
    Result,
};
use std::path::Path;

fn output<H: DeploymentHost>(host: &H, command: CommandSpec) -> String {
    host.run(&command.unchecked().with_timeout(20))
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}
fn cameras<H: DeploymentHost>(host: &H) -> Vec<Camera> {
    if !host.available("v4l2-ctl") {
        return vec![];
    }
    let listing = output(host, CommandSpec::new("v4l2-ctl").arg("--list-devices"));
    usb_video_groups(&listing)
        .into_iter()
        .filter_map(|(name, nodes)| {
            nodes.into_iter().find_map(|device| {
                let info = output(
                    host,
                    CommandSpec::new("v4l2-ctl")
                        .arg("--device")
                        .arg(device.as_str())
                        .arg("--info"),
                );
                captures_video(&info).then(|| Camera {
                    device,
                    name: name.clone(),
                })
            })
        })
        .collect()
}
fn pi_cameras<H: DeploymentHost>(host: &H) -> Vec<String> {
    ["rpicam-hello", "libcamera-hello"]
        .into_iter()
        .find(|program| host.available(program))
        .map(|program| {
            libcamera_cameras(&output(
                host,
                CommandSpec::new(program).arg("--list-cameras"),
            ))
        })
        .unwrap_or_default()
}
fn displays<R: ConfigurationRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    system: &Path,
) -> Vec<String> {
    let drm = system.join("sys/class/drm");
    let listing = output(
        host,
        CommandSpec::new("find")
            .arg(drm.to_string_lossy())
            .arg("-mindepth")
            .arg("1")
            .arg("-maxdepth")
            .arg("1")
            .arg("-name")
            .arg("card*-*"),
    );
    let mut connected = listing
        .lines()
        .filter_map(|line| {
            let name = Path::new(line.trim()).file_name()?.to_str()?.to_owned();
            let status = repository.text(&drm.join(&name).join("status")).ok()?;
            let connector = name.split_once('-')?.1.to_owned();
            (status.trim() == "connected").then_some(connector)
        })
        .collect::<Vec<_>>();
    connected.sort();
    connected
}
/// NetworkManager is running and manages at least one Wi-Fi device.
pub fn network_manager<H: DeploymentHost>(host: &H) -> bool {
    host.available("nmcli")
        && host
            .run(
                &CommandSpec::new("systemctl")
                    .arg("is-active")
                    .arg("--quiet")
                    .arg("NetworkManager.service")
                    .unchecked()
                    .with_timeout(10),
            )
            .is_ok_and(|output| output.success)
        && output(
            host,
            CommandSpec::new("nmcli")
                .arg("--terse")
                .arg("--fields")
                .arg("TYPE,STATE")
                .arg("device"),
        )
        .lines()
        .any(|line| line.starts_with("wifi:") && line != "wifi:unmanaged")
}
pub fn detect<R: ConfigurationRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    system: &Path,
    screen_assets: bool,
) -> Result<HardwareFacts> {
    let read = |path: &str| repository.text(&system.join(path)).unwrap_or_default();
    let memory_mib = memory_mib(&read("proc/cpuinfo"), &read("proc/meminfo"))
        .ok_or("Cannot read the memory size from /proc")?;
    Ok(HardwareFacts {
        model: board_model(&read("proc/device-tree/model")),
        memory_mib,
        playback: sound_cards(&output(host, CommandSpec::new("aplay").arg("-l"))),
        capture: sound_cards(&output(host, CommandSpec::new("arecord").arg("-l"))),
        cameras: cameras(host),
        pi_cameras: pi_cameras(host),
        displays: displays(repository, host, system),
        network_manager: network_manager(host),
        dot_product: crate::domain::local_ai::dot_product(&read("proc/cpuinfo")),
        screen_assets,
    })
}
/// The agent's speaker and the capture service's microphone as systemd drop-ins that
/// allow only the detected card's PCM and control nodes. Card numbers come from the
/// current `aplay -l` / `arecord -l`, so every install and upgrade follows the
/// hardware. Without a capture configuration there is no capture drop-in.
pub fn audio_dropins<H: DeploymentHost>(
    host: &H,
    units: &Path,
    speaker: &str,
    microphone: Option<&str>,
) -> Vec<(std::path::PathBuf, String)> {
    let mut dropins = vec![(
        units.join(AGENT_AUDIO),
        audio_sandbox(
            speaker,
            &sound_cards(&output(host, CommandSpec::new("aplay").arg("-l"))),
            Direction::Playback,
        ),
    )];
    if let Some(microphone) = microphone {
        dropins.push((
            units.join(CAPTURE_AUDIO),
            audio_sandbox(
                microphone,
                &sound_cards(&output(host, CommandSpec::new("arecord").arg("-l"))),
                Direction::Capture,
            ),
        ));
    }
    dropins
}
/// The sound cards listed for playback (`aplay -l`) or capture (`arecord -l`).
pub fn listed_cards<H: DeploymentHost>(host: &H, direction: Direction) -> Vec<SoundCard> {
    let program = match direction {
        Direction::Playback => "aplay",
        Direction::Capture => "arecord",
    };
    sound_cards(&output(host, CommandSpec::new(program).arg("-l")))
}
pub const AGENT_AUDIO: &str = "fambuddy-agent.service.d/audio.conf";
pub const CAPTURE_AUDIO: &str = "fambuddy-capture.service.d/audio.conf";
