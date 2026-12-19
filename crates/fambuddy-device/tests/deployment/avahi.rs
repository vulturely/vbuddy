//! mDNS must publish only the IPv4 address the gateway serves.
use super::*;
use fambuddy_device::application::services::deployment::avahi::{
    ipv4_only, is_ipv4_only, CONFIG, SERVICE, SERVICE_FILE,
};

/// Avahi ships its defaults commented out, with IPv6 enabled.
const DEBIAN_DEFAULT: &str = "\
[server]
#host-name=foo
use-ipv4=yes
use-ipv6=yes
#allow-interfaces=eth0
ratelimit-burst=1000

[wide-area]
enable-wide-area=yes

[publish]
#publish-aaaa-on-ipv4=yes
publish-hinfo=no

[reflector]
#enable-reflector=no
";

fn setting(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            current = Some(name.to_string());
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some((found, value)) = trimmed.split_once('=') {
            if current.as_deref() == Some(section) && found.trim() == key {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

#[test]
fn ipv6_publishing_is_turned_off_without_disturbing_other_settings() {
    let pinned = ipv4_only(DEBIAN_DEFAULT);
    assert_eq!(
        setting(&pinned, "server", "use-ipv6").as_deref(),
        Some("no")
    );
    assert_eq!(
        setting(&pinned, "server", "use-ipv4").as_deref(),
        Some("yes")
    );
    assert_eq!(
        setting(&pinned, "publish", "publish-aaaa-on-ipv4").as_deref(),
        Some("no")
    );
    // Every unrelated setting, comment and section survives.
    assert_eq!(
        setting(&pinned, "server", "ratelimit-burst").as_deref(),
        Some("1000")
    );
    assert_eq!(
        setting(&pinned, "wide-area", "enable-wide-area").as_deref(),
        Some("yes")
    );
    assert_eq!(
        setting(&pinned, "publish", "publish-hinfo").as_deref(),
        Some("no")
    );
    assert!(pinned.contains("#host-name=foo"));
    assert!(pinned.contains("#allow-interfaces=eth0"));
    assert!(pinned.contains("[reflector]"));
    assert!(is_ipv4_only(&pinned));
}

#[test]
fn pinning_an_already_pinned_configuration_changes_nothing() {
    let once = ipv4_only(DEBIAN_DEFAULT);
    assert_eq!(ipv4_only(&once), once);
}

#[test]
fn a_commented_default_is_rewritten_rather_than_left_contradicting() {
    // `#use-ipv6=yes` left in place would read as the opposite of the live value.
    let pinned = ipv4_only(DEBIAN_DEFAULT);
    assert!(!pinned.contains("use-ipv6=yes"));
    assert!(!pinned.contains("publish-aaaa-on-ipv4=yes"));
}

#[test]
fn missing_sections_are_added_so_an_empty_file_is_still_pinned() {
    let pinned = ipv4_only("");
    assert!(is_ipv4_only(&pinned));
    assert!(pinned.contains("[server]"));
    assert!(pinned.contains("[publish]"));
}

#[test]
fn a_section_present_without_the_settings_gains_them() {
    let pinned = ipv4_only("[server]\nratelimit-burst=1000\n");
    assert_eq!(
        setting(&pinned, "server", "use-ipv6").as_deref(),
        Some("no")
    );
    assert_eq!(
        setting(&pinned, "server", "ratelimit-burst").as_deref(),
        Some("1000")
    );
    assert!(is_ipv4_only(&pinned));
}

#[test]
fn the_distribution_default_is_recognized_as_not_pinned() {
    assert!(!is_ipv4_only(DEBIAN_DEFAULT));
    // A value in the wrong section does not satisfy the requirement.
    assert!(!is_ipv4_only("[wide-area]\nuse-ipv6=no\n"));
}

#[test]
fn the_configuration_path_is_relative_so_it_joins_onto_the_system_tree() {
    assert!(!CONFIG.starts_with('/'));
    assert!(CONFIG.ends_with("avahi-daemon.conf"));
}

/// Pinning only on a fresh install would leave every device installed before this
/// change publishing an AAAA record the IPv4-only gateway cannot serve - and, with
/// the check in `verify_services`, failing its own upgrade verification with no code
/// path to put it right.
#[test]
fn an_upgrade_pins_mdns_on_a_device_installed_before_the_fix() {
    use fambuddy_device::domain::local_ai::UNIT_SOURCE;
    let f = fixture();
    fs::write(f.options.repo.join(UNIT_SOURCE), "ai unit").unwrap();
    let conf = f.repository.paths().system.join(CONFIG);
    fs::create_dir_all(conf.parent().unwrap()).unwrap();
    fs::write(&conf, DEBIAN_DEFAULT).unwrap();
    assert!(!is_ipv4_only(&fs::read_to_string(&conf).unwrap()));

    upgrade::upgrade(&f.repository, &f.host, &f.options).unwrap();

    let pinned = fs::read_to_string(&conf).unwrap();
    assert!(is_ipv4_only(&pinned));
    // The distribution's unrelated settings are still there afterwards.
    assert!(pinned.contains("ratelimit-burst=1000"));
}

#[test]
fn the_advertisement_names_the_gateway_and_tells_nobody_anything_else() {
    assert!(!SERVICE.starts_with('/'));
    assert!(SERVICE.starts_with("etc/avahi/services/"));
    assert!(SERVICE_FILE.contains("<type>_fambuddy._tcp</type>"));
    assert!(SERVICE_FILE.contains("<port>5443</port>"));
    // IPv4 only, for the same reason the daemon is pinned.
    assert!(SERVICE_FILE.contains("protocol=\"ipv4\""));
    assert!(!SERVICE_FILE.contains("ipv6"));
    // Anyone on the network can read this, so it carries a version and nothing else.
    assert_eq!(SERVICE_FILE.matches("<txt-record>").count(), 1);
    assert!(SERVICE_FILE.contains("<txt-record>v=1</txt-record>"));
    for secret in ["vfp_", "vfb1.", "fingerprint", "family", "device", "uuid"] {
        assert!(!SERVICE_FILE.contains(secret), "{secret}");
    }
    // The hostname is Avahi's to fill in, so a renamed device still advertises.
    assert!(SERVICE_FILE.contains("replace-wildcards=\"yes\""));
    assert!(SERVICE_FILE.contains("%h"));
}

/// Advertising has to converge on devices installed before it existed, for the same
/// reason pinning does: otherwise a parent's app can never discover them.
#[test]
fn an_upgrade_advertises_the_gateway_on_a_device_installed_before_discovery() {
    use fambuddy_device::domain::local_ai::UNIT_SOURCE;
    let f = fixture();
    fs::write(f.options.repo.join(UNIT_SOURCE), "ai unit").unwrap();
    let conf = f.repository.paths().system.join(CONFIG);
    fs::create_dir_all(conf.parent().unwrap()).unwrap();
    fs::write(&conf, DEBIAN_DEFAULT).unwrap();
    let service = f.repository.paths().system.join(SERVICE);
    assert!(!service.exists());

    upgrade::upgrade(&f.repository, &f.host, &f.options).unwrap();

    assert_eq!(fs::read_to_string(&service).unwrap(), SERVICE_FILE);
    // Avahi reads it as its own uid, so it must be readable beyond root.
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&service).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o644);

    // Writing it again changes nothing, so an upgrade does not churn the daemon.
    let before = fs::metadata(&service).unwrap().modified().unwrap();
    upgrade::upgrade(&f.repository, &f.host, &f.options).unwrap();
    assert_eq!(fs::read_to_string(&service).unwrap(), SERVICE_FILE);
    assert_eq!(fs::metadata(&service).unwrap().modified().unwrap(), before);
}
