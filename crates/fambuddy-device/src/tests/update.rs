//! Signed-update policy: versions, the signed checksum list, the exchanged files and the
//! agent's reporting and requests.
use crate::{
    application::services::updates::{UpdateAgent, UpdateStep, QUIET},
    domain::update::*,
};
use std::time::{Duration, Instant};

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn version(tag: &str) -> Version {
    Version::parse(tag).unwrap()
}

#[test]
fn versions_are_release_tags_compared_numerically() {
    for tag in ["v1", "v0.1.57", "v1.2.3.4", "v999999999"] {
        assert_eq!(version(tag).tag(), tag);
        assert_eq!(version(tag).to_string(), tag);
    }
    for tag in [
        "",
        "v",
        "0.1.2",
        "V0.1",
        "v0..1",
        "v0.1.",
        "v1.2.3.4.5",
        "v0.1-rc1",
        "v1234567890",
        "v0.1 ",
        "v-1",
    ] {
        assert!(Version::parse(tag).is_err(), "{tag}");
    }
    assert!(version("v0.1.10") > version("v0.1.9"));
    assert!(version("v0.2") > version("v0.1.99"));
    assert_eq!(version("v1.0"), version("v1.0.0"));
    assert!(version("v1.0") <= version("v1.0.0"));
    assert_eq!(
        version("v0.1.9").partial_cmp(&version("v0.1.9")),
        Some(std::cmp::Ordering::Equal)
    );
}

#[test]
fn the_signed_message_binds_the_tag_to_the_checksum_list() {
    let sums = format!("{DIGEST}  {ARCHIVE}\n");
    let message = signed_message(&version("v0.1.5"), sums.as_bytes());
    assert_eq!(
        message,
        format!("vbuddy-release v0.1.5\n{sums}").into_bytes()
    );
    assert_ne!(message, signed_message(&version("v0.1.6"), sums.as_bytes()));
}

#[test]
fn the_archive_checksum_comes_only_from_a_well_formed_list() {
    let other = "f".repeat(64);
    let listing = format!("{other}  notes.txt\n{DIGEST}  {ARCHIVE}\n");
    assert_eq!(archive_digest(listing.as_bytes()).unwrap(), DIGEST);
    assert_eq!(
        archive_digest(format!("{DIGEST} *{ARCHIVE}").as_bytes()).unwrap(),
        DIGEST
    );
    for bad in [
        String::new(),
        format!("{other}  notes.txt\n"),
        format!("{DIGEST}  {ARCHIVE}\n{other}  {ARCHIVE}\n"),
        format!("{}  {ARCHIVE}\n", &DIGEST[1..]),
        format!("{}  {ARCHIVE}\n", DIGEST.to_uppercase()),
        format!("{DIGEST} {ARCHIVE}\n"),
        format!("{DIGEST}  {ARCHIVE}.old\n"),
        format!("{DIGEST}  {ARCHIVE}\n{}", "x".repeat(MAX_SUMS as usize)),
    ] {
        assert!(archive_digest(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert!(archive_digest(&[0xff, 0xfe]).is_err());
}

#[test]
fn the_placeholder_key_and_malformed_keys_refuse_every_update() {
    // The built-in release key is a real Ed25519 public key, not the placeholder.
    assert_ne!(RELEASE_PUBLIC_KEY, PLACEHOLDER_KEY);
    assert_eq!(public_key(RELEASE_PUBLIC_KEY).unwrap().len(), 32);
    assert!(public_key(PLACEHOLDER_KEY)
        .unwrap_err()
        .to_string()
        .contains("No release key"));
    use base64::Engine;
    let engine = base64::engine::general_purpose::STANDARD;
    assert!(public_key(&engine.encode([1; 31])).is_err());
    assert!(public_key("not base64!").is_err());
    assert_eq!(public_key(&engine.encode([7; 32])).unwrap(), [7; 32]);
}

#[test]
fn status_and_request_files_are_bounded_and_strict() {
    let status = UpdateStatus {
        installed: "v0.1.1".into(),
        available: "v0.1.2".into(),
        state: UpdateState::Available,
    };
    let body = serde_json::to_vec(&status).unwrap();
    assert_eq!(UpdateStatus::parse(&body).unwrap(), status);
    assert_eq!(
        UpdateStatus::parse(br#"{"installed":"","available":"","state":"unknown"}"#).unwrap(),
        UpdateStatus::default()
    );
    for bad in [
        br#"{"installed":"latest","available":"","state":"current"}"#.as_slice(),
        br#"{"installed":"","available":"1.0","state":"current"}"#,
        br#"{"installed":"","available":"","state":"bogus"}"#,
        br#"{"installed":"","available":"","state":"current","url":"x"}"#,
        b"not json",
    ] {
        assert!(UpdateStatus::parse(bad).is_err());
    }
    assert!(UpdateStatus::parse(&vec![b' '; MAX_EXCHANGE as usize + 1]).is_err());
    let request = UpdateRequest::parse(br#"{"apply":true,"automatic":false,"idle":true}"#).unwrap();
    assert!(request.apply && request.idle && !request.automatic);
    // The agent can never name a version or a source.
    for bad in [
        br#"{"apply":true,"automatic":false,"idle":true,"version":"v9"}"#.as_slice(),
        br#"{"apply":true,"automatic":false,"idle":true,"url":"https://x"}"#,
        br#"{"apply":true}"#,
    ] {
        assert!(UpdateRequest::parse(bad).is_err());
    }
    assert!(UpdateRequest::parse(&vec![b' '; MAX_EXCHANGE as usize + 1]).is_err());
}

#[test]
fn installs_need_a_newer_release_and_failed_releases_retry_only_on_request() {
    let latest = version("v0.1.5");
    assert_eq!(assess(None, &latest, None), UpdateState::Unknown);
    assert_eq!(
        assess(Some(&version("v0.1.5")), &latest, None),
        UpdateState::Current
    );
    // No downgrades: an older "latest" is never installed.
    assert_eq!(
        assess(Some(&version("v0.1.6")), &latest, None),
        UpdateState::Current
    );
    assert_eq!(
        assess(Some(&version("v0.1.4")), &latest, None),
        UpdateState::Available
    );
    assert_eq!(
        assess(Some(&version("v0.1.4")), &latest, Some("v0.1.5")),
        UpdateState::Failed
    );
    assert_eq!(
        assess(Some(&version("v0.1.4")), &latest, Some("v0.1.3")),
        UpdateState::Available
    );
    let automatic = UpdateRequest {
        apply: true,
        automatic: true,
        idle: true,
    };
    let now = UpdateRequest {
        automatic: false,
        ..automatic
    };
    assert!(may_apply(UpdateState::Available, &automatic));
    assert!(!may_apply(UpdateState::Failed, &automatic));
    assert!(may_apply(UpdateState::Failed, &now));
    for state in [
        UpdateState::Unknown,
        UpdateState::Current,
        UpdateState::Installing,
    ] {
        assert!(!may_apply(state, &now));
    }
    assert!(!may_apply(
        UpdateState::Available,
        &UpdateRequest {
            apply: false,
            ..now
        }
    ));
}

#[test]
fn only_speech_and_live_sessions_are_busy() {
    for state in ["speaking", "live-talk", "live-view", "reading"] {
        assert!(busy(Some(state)));
    }
    for state in [
        None,
        Some("local-listening"),
        Some("muted"),
        Some("offline-muted"),
    ] {
        assert!(!busy(state));
    }
    let paths = UpdatePaths::default();
    assert!(paths.request.starts_with("/run/fambuddy"));
    assert!(paths.status.starts_with("/run/fambuddy-updater"));
    assert!(paths.state.starts_with("/var/lib/fambuddy-updater"));
    assert_eq!(
        paths.installed,
        std::path::Path::new("/opt/fambuddy/VERSION")
    );
    assert_eq!(paths.indicator, std::path::Path::new("/run/fambuddy/state"));
}

fn status(state: UpdateState) -> UpdateStatus {
    UpdateStatus {
        installed: "v0.1.1".into(),
        available: "v0.1.2".into(),
        state,
    }
}

#[test]
fn parents_choose_when_the_agent_asks_for_an_update() {
    let off = UpdateSettings::default();
    let automatic = UpdateSettings {
        automatic: true,
        ..off.clone()
    };
    let asked = UpdateSettings {
        requested: true,
        ..off.clone()
    };
    // Automatic updates are off by default.
    assert!(!request_for(&off, &status(UpdateState::Available), true).apply);
    let auto = request_for(&automatic, &status(UpdateState::Available), false);
    assert!(auto.apply && auto.automatic && !auto.idle);
    assert!(!request_for(&automatic, &status(UpdateState::Failed), true).apply);
    for state in [UpdateState::Available, UpdateState::Failed] {
        let now = request_for(&asked, &status(state), true);
        assert!(now.apply && !now.automatic && now.idle);
    }
    for state in [
        UpdateState::Unknown,
        UpdateState::Current,
        UpdateState::Installing,
    ] {
        assert!(!request_for(&asked, &status(state), true).apply);
        assert!(!request_for(&automatic, &status(state), true).apply);
    }
}

#[test]
fn the_agent_reports_changes_and_writes_only_changed_requests() {
    let mut agent = UpdateAgent::default();
    let settings = UpdateSettings {
        automatic: true,
        ..UpdateSettings::default()
    };
    // Without an updater status there is nothing to report or ask.
    assert_eq!(agent.step(&settings, None, true), UpdateStep::default());
    // The first look replaces any request an earlier agent run left behind.
    let current = status(UpdateState::Current);
    let step = agent.step(&settings, Some(&current), true);
    assert_eq!(step.report, Some(current.clone()));
    let first = step.request.unwrap();
    assert!(!first.apply);
    agent.written(first);
    // Reported already: nothing to send.
    let reported = UpdateSettings {
        reported: current.clone(),
        ..settings.clone()
    };
    assert_eq!(
        agent.step(&reported, Some(&current), true),
        UpdateStep::default()
    );
    // A newer release: ask, and only again when something changes.
    let available = status(UpdateState::Available);
    let step = agent.step(&reported, Some(&available), false);
    let request = step.request.unwrap();
    assert!(request.apply && request.automatic && !request.idle);
    // Not yet written (a failed write): asked again.
    assert_eq!(
        agent.step(&reported, Some(&available), false).request,
        Some(request)
    );
    agent.written(request);
    assert_eq!(agent.step(&reported, Some(&available), false).request, None);
    let idle = agent
        .step(&reported, Some(&available), true)
        .request
        .unwrap();
    assert!(idle.idle);
    agent.written(idle);
    // Turning automatic updates off withdraws the request.
    let withdrawn = agent
        .step(&UpdateSettings::default(), Some(&available), true)
        .request
        .unwrap();
    assert!(!withdrawn.apply);
}

#[test]
fn the_buddy_is_idle_only_after_a_quiet_period() {
    let mut agent = UpdateAgent::default();
    let start = Instant::now();
    assert!(agent.idle(false, start));
    assert!(!agent.idle(true, start));
    assert!(!agent.idle(false, start + QUIET - Duration::from_secs(1)));
    assert!(agent.idle(false, start + QUIET));
}

#[test]
fn activity_withdraws_an_idle_request_at_once() {
    let mut agent = UpdateAgent::default();
    assert_eq!(agent.interrupted(), None);
    let idle = UpdateRequest {
        apply: true,
        automatic: false,
        idle: true,
    };
    agent.written(idle);
    assert_eq!(
        agent.interrupted(),
        Some(UpdateRequest {
            idle: false,
            ..idle
        })
    );
    agent.written(UpdateRequest {
        idle: false,
        ..idle
    });
    assert_eq!(agent.interrupted(), None);
}

#[cfg(all(feature = "linux", target_os = "linux"))]
mod signature {
    use super::*;
    use base64::Engine;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn key_pair() -> Ed25519KeyPair {
        let rng = ring::rand::SystemRandom::new();
        let document = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        Ed25519KeyPair::from_pkcs8(document.as_ref()).unwrap()
    }
    fn encoded(pair: &Ed25519KeyPair) -> String {
        base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref())
    }

    #[test]
    fn only_releases_signed_for_their_own_tag_by_the_release_key_verify() {
        let pair = key_pair();
        let key = encoded(&pair);
        let tag = version("v0.1.5");
        let sums = format!("{DIGEST}  {ARCHIVE}\n").into_bytes();
        let signature = pair.sign(&signed_message(&tag, &sums));
        assert_eq!(
            verify_release(&key, &tag, &sums, signature.as_ref()).unwrap(),
            DIGEST
        );
        // Tampered checksums.
        let mut tampered = sums.clone();
        tampered[0] = b'f';
        assert!(verify_release(&key, &tag, &tampered, signature.as_ref()).is_err());
        // An old signed release replayed under a newer tag.
        assert!(verify_release(&key, &version("v0.1.6"), &sums, signature.as_ref()).is_err());
        // Another key.
        assert!(verify_release(&encoded(&key_pair()), &tag, &sums, signature.as_ref()).is_err());
        // Truncated or altered signatures.
        assert!(verify_release(&key, &tag, &sums, &signature.as_ref()[..63]).is_err());
        let mut altered = signature.as_ref().to_vec();
        altered[10] ^= 1;
        assert!(verify_release(&key, &tag, &sums, &altered).is_err());
        // The placeholder key refuses even a correctly signed release.
        assert!(verify_release(PLACEHOLDER_KEY, &tag, &sums, signature.as_ref()).is_err());
        // A signed list without the archive is still refused.
        let other = format!("{DIGEST}  other.tar.gz\n").into_bytes();
        let signed = pair.sign(&signed_message(&tag, &other));
        assert!(verify_release(&key, &tag, &other, signed.as_ref()).is_err());
    }
}
