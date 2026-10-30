//! The Buddy screen as a kiosk on a Pi without a desktop (docs/buddy-display.md): a
//! dedicated screen-only login auto-logs in on tty1 and runs the screen in cage, so
//! nothing else can be opened on the monitor. Optionally lets the agent change Wi-Fi
//! through NetworkManager (each change still needs the parent's screen PIN).
use super::hardware;
use crate::{
    application::ports::deployment::{
        ConfigurationRepository, DeploymentHost, DeploymentRepository,
    },
    domain::deployment::*,
    Result,
};
use std::path::PathBuf;

/// The screen-only login: no password, no sudo, only the display socket.
pub const VIEWER: &str = "buddyscreen";
pub const LOGIN: &str = "getty@tty1.service";
pub const LOGIN_DROPIN: &str = "getty@tty1.service.d/buddy-screen.conf";
pub const WIFI_RULE: &str = "etc/polkit-1/rules.d/50-fambuddy-agent-network.rules";
const PACKAGES: [&str; 3] = ["cage", "chromium", "fonts-dejavu-core"];
const PROFILE: &str = r#"# Show the Buddy screen on the HDMI console only; when it closes, the session ends.
if [ "$(tty)" = /dev/tty1 ] && [ -z "${WAYLAND_DISPLAY:-}" ]; then
  cd /opt/fambuddy && exec cage -- /opt/fambuddy/bin/fambuddy-device display \
    --socket /run/fambuddy/display.sock --assets /opt/fambuddy/display
fi
"#;
const RULE: &str = r#"// Wi-Fi from the Buddy screen: only the agent may scan, add a system Wi-Fi connection
// and activate it. Every change also needs the parent's screen PIN, checked by the hub.
polkit.addRule(function (action, subject) {
  if (
    subject.user == "fambuddy-agent" &&
    (action.id == "org.freedesktop.NetworkManager.wifi.scan" ||
      action.id == "org.freedesktop.NetworkManager.network-control" ||
      action.id == "org.freedesktop.NetworkManager.settings.modify.system")
  ) {
    return polkit.Result.YES;
  }
});
"#;

fn home<H: DeploymentHost>(host: &H) -> Result<PathBuf> {
    let output = host.run(&CommandSpec::new("getent").arg("passwd").arg(VIEWER))?;
    let record = String::from_utf8(output.stdout)?;
    let fields = record.trim().split(':').collect::<Vec<_>>();
    match fields.as_slice() {
        [name, _, _, _, _, home, _] if *name == VIEWER && home.starts_with('/') => {
            Ok(PathBuf::from(home))
        }
        _ => Err("Invalid screen account record".into()),
    }
}
/// Install the kiosk packages, the screen login and its autologin; with `wifi`, the
/// agent's NetworkManager rule. Safe to repeat. Returns the screen account's UID.
pub fn prepare<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    wifi: bool,
) -> Result<u32> {
    let apt = |action: &str| {
        let mut command = CommandSpec::new("env")
            .arg("DEBIAN_FRONTEND=noninteractive")
            .arg("apt-get")
            .arg("-qq")
            .arg(action)
            .with_timeout(1800);
        if action == "install" {
            command = command.arg("-y").arg("--no-install-recommends");
            for package in PACKAGES {
                command = command.arg(package);
            }
        }
        host.run(&command)
    };
    apt("update")?;
    apt("install")?;
    let exists = host
        .run(
            &CommandSpec::new("id")
                .arg("-u")
                .arg(VIEWER)
                .unchecked()
                .with_timeout(5),
        )?
        .success;
    if !exists {
        host.run(
            &CommandSpec::new("useradd")
                .arg("--create-home")
                .arg("--shell")
                .arg("/bin/bash")
                .arg("--groups")
                .arg("video,render,input")
                .arg(VIEWER),
        )?;
        host.run(&CommandSpec::new("passwd").arg("--lock").arg(VIEWER))?;
    }
    host.run(
        &CommandSpec::new("usermod")
            .arg("-aG")
            .arg("fambuddy-ipc")
            .arg(VIEWER),
    )?;
    let viewer = host.account(VIEWER)?;
    let root = host.account("root")?;
    repository.write_file(&PrivateFile {
        path: home(host)?.join(".bash_profile"),
        body: PROFILE.as_bytes().to_vec(),
        owner: viewer,
        mode: 0o644,
    })?;
    repository.write_file(&PrivateFile {
        path: repository.paths().units.join(LOGIN_DROPIN),
        body: format!(
            "[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin {VIEWER} --noclear %I $TERM\n"
        )
        .into_bytes(),
        owner: root,
        mode: 0o644,
    })?;
    let rule = repository.paths().system.join(WIFI_RULE);
    if wifi {
        repository.write_file(&PrivateFile {
            path: rule,
            body: RULE.as_bytes().to_vec(),
            owner: root,
            mode: 0o644,
        })?;
    } else {
        repository.remove_file(&rule)?;
    }
    Ok(viewer.uid)
}
/// Stop showing the screen: no autologin, no kiosk profile, no Wi-Fi rule. The account
/// and packages stay, so turning it on again is quick.
pub fn remove<R: DeploymentRepository, H: DeploymentHost>(repository: &R, host: &H) -> Result<()> {
    repository.remove_file(&repository.paths().units.join(LOGIN_DROPIN))?;
    repository.remove_file(&repository.paths().system.join(WIFI_RULE))?;
    if let Ok(home) = home(host) {
        repository.remove_file(&home.join(".bash_profile"))?;
    }
    Ok(())
}
/// Reload units and restart the tty1 login so it shows (or stops showing) the screen.
pub fn restart_login<H: DeploymentHost>(host: &H) -> Result<()> {
    host.run(&CommandSpec::new("systemctl").arg("daemon-reload"))?;
    host.run(&CommandSpec::new("systemctl").arg("restart").arg(LOGIN))?;
    Ok(())
}
/// `fambuddy-device screen --on|--off` on an installed Buddy: the kiosk, the agent's
/// display settings (every other field kept), and restarts.
pub fn set<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    enable: bool,
) -> Result<String> {
    if host.effective_uid() != 0 {
        return Err("Run with sudo".into());
    }
    let paths = repository.paths();
    if !ConfigurationRepository::exists(repository, &paths.application.join("bin/fambuddy-device"))
    {
        return Err("Install FamBuddy first".into());
    }
    if enable
        && !ConfigurationRepository::exists(
            repository,
            &paths.application.join("display/index.html"),
        )
    {
        return Err("The installed release has no screen files".into());
    }
    let path = paths.root.join("agent.json");
    let mut agent = repository.json(&path)?;
    let settings = agent.as_object_mut().ok_or("Invalid agent configuration")?;
    let message = if enable {
        let wifi = hardware::network_manager(host);
        let uid = prepare(repository, host, wifi)?;
        settings.insert("display_enabled".into(), true.into());
        settings.insert("display_uid".into(), uid.into());
        format!(
            "Buddy screen on for {VIEWER} (uid {uid}); Wi-Fi from the screen {}.",
            if wifi {
                "on"
            } else {
                "off (NetworkManager does not manage Wi-Fi)"
            }
        )
    } else {
        remove(repository, host)?;
        settings.insert("display_enabled".into(), false.into());
        settings.remove("display_uid");
        "Buddy screen off.".to_owned()
    };
    repository.replace_private(&path, &serde_json::to_vec(&agent)?)?;
    host.run(
        &CommandSpec::new("systemctl")
            .arg("restart")
            .arg("fambuddy-agent.service"),
    )?;
    restart_login(host)?;
    Ok(message)
}
