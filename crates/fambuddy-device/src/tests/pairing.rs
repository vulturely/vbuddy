use crate::domain::pairing::*;

/// The fingerprint shape the parent app already compares and pins.
const FINGERPRINT: &str = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";

fn lan() -> SetupEnvelope {
    SetupEnvelope::lan(
        format!("vfp_{}", "a1b2c3d4".repeat(8)),
        Some(("fambuddy.local".into(), 5443)),
        Some(FINGERPRINT.into()),
    )
}

/// A relay code as `vulture-chat-crypto` produces it: the prefix plus URL-safe base64.
fn relay() -> SetupEnvelope {
    SetupEnvelope::relay(format!("vfb1.{}", "QWxpY2VCb2JDaGFybGll".repeat(12)))
}

#[test]
fn an_envelope_round_trips_through_its_encoding() {
    for envelope in [lan(), relay()] {
        let payload = envelope.encode().unwrap();
        let encoded = payload.strip_prefix(ENVELOPE_PREFIX).unwrap();
        use base64::Engine as _;
        let json = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(encoded)
            .unwrap();
        let parsed: SetupEnvelope = serde_json::from_slice(&json).unwrap();
        assert_eq!(parsed, envelope);
    }
}

#[test]
fn a_lan_envelope_carries_the_address_and_fingerprint_and_a_relay_one_does_not() {
    let lan = lan();
    assert_eq!(lan.kind, SetupKind::Lan);
    assert_eq!(lan.host.as_deref(), Some("fambuddy.local"));
    assert_eq!(lan.port, Some(5443));
    assert_eq!(lan.fingerprint.as_deref(), Some(FINGERPRINT));

    let relay = relay();
    assert_eq!(relay.kind, SetupKind::Relay);
    assert_eq!(relay.host, None);
    assert_eq!(relay.port, None);
    // The relay code binds the device and origin itself, so an address would be noise a
    // parent app might be tempted to trust.
    assert_eq!(relay.fingerprint, None);
}

#[test]
fn an_envelope_never_shows_its_code_and_refuses_unknown_fields() {
    let shown = format!("{:?}", lan());
    assert!(shown.contains("Lan"));
    assert!(shown.contains("fambuddy.local"));
    assert!(!shown.contains("vfp_"));
    assert!(!shown.contains("a1b2c3d4"));

    let relay_shown = format!("{:?}", relay());
    assert!(!relay_shown.contains("vfb1."));

    let unknown = serde_json::json!({"kind":"lan","code":"vfp_x","extra":true});
    assert!(serde_json::from_value::<SetupEnvelope>(unknown).is_err());
    let wrong_kind = serde_json::json!({"kind":"carrier-pigeon","code":"vfp_x"});
    assert!(serde_json::from_value::<SetupEnvelope>(wrong_kind).is_err());
}

#[test]
fn an_oversized_envelope_is_refused_rather_than_encoded() {
    let envelope = SetupEnvelope::relay("v".repeat(MAX_PAYLOAD_BYTES + 1));
    assert_eq!(envelope.encode(), Err(SetupFailure::Payload));
}

#[test]
fn a_setup_code_keeps_its_expiry_and_hands_the_code_over_only_by_name() {
    let code = SetupCode::new("vfp_secret".into(), 1_000);
    assert_eq!(code.code(), "vfp_secret");
    assert_eq!(code.expires_at(), 1_000);
    assert!(code.live_at(999));
    assert!(!code.live_at(1_000));
    assert!(!code.live_at(1_001));
}

/// Walks the PNG the way a decoder would, so the assertions are about the file and not
/// about how this module happens to build it.
struct Png {
    width: u32,
    height: u32,
    bit_depth: u8,
    colour_type: u8,
    pixels: Vec<u8>,
}

fn read_png(bytes: &[u8]) -> Png {
    assert_eq!(
        &bytes[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
    );
    let mut offset = 8;
    let mut header = None;
    let mut data = Vec::new();
    let mut ended = false;
    while offset < bytes.len() {
        let length = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let kind = &bytes[offset + 4..offset + 8];
        let body = &bytes[offset + 8..offset + 8 + length];
        let stated = u32::from_be_bytes(
            bytes[offset + 8 + length..offset + 12 + length]
                .try_into()
                .unwrap(),
        );
        assert_eq!(
            stated,
            crc(&bytes[offset + 4..offset + 8 + length]),
            "chunk CRC"
        );
        match kind {
            b"IHDR" => header = Some(body.to_vec()),
            b"IDAT" => data.extend_from_slice(body),
            b"IEND" => {
                assert!(body.is_empty());
                ended = true;
            }
            other => panic!("unexpected chunk {:?}", std::str::from_utf8(other)),
        }
        offset += 12 + length;
    }
    assert!(ended, "IEND present");
    let header = header.expect("IHDR present");
    assert_eq!(header.len(), 13);
    Png {
        width: u32::from_be_bytes(header[0..4].try_into().unwrap()),
        height: u32::from_be_bytes(header[4..8].try_into().unwrap()),
        bit_depth: header[8],
        colour_type: header[9],
        pixels: inflate_stored(&data),
    }
}

/// Undoes the stored-deflate zlib stream, checking the header and the Adler-32.
fn inflate_stored(stream: &[u8]) -> Vec<u8> {
    assert_eq!(&stream[..2], &[0x78, 0x01]);
    assert_eq!(
        u32::from(stream[0]) * 256 + u32::from(stream[1]),
        0x7801,
        "zlib header"
    );
    assert_eq!((u32::from(stream[0]) * 256 + u32::from(stream[1])) % 31, 0);
    let mut out = Vec::new();
    let mut offset = 2;
    loop {
        let last = stream[offset] & 1 == 1;
        assert_eq!(stream[offset] >> 1 & 0b11, 0, "stored block");
        let length = u16::from_le_bytes(stream[offset + 1..offset + 3].try_into().unwrap());
        let complement = u16::from_le_bytes(stream[offset + 3..offset + 5].try_into().unwrap());
        assert_eq!(!length, complement, "stored length complement");
        let start = offset + 5;
        out.extend_from_slice(&stream[start..start + usize::from(length)]);
        offset = start + usize::from(length);
        if last {
            break;
        }
    }
    let stated = u32::from_be_bytes(stream[offset..offset + 4].try_into().unwrap());
    assert_eq!(stated, adler(&out), "Adler-32");
    assert_eq!(offset + 4, stream.len(), "no trailing bytes");
    out
}

fn crc(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler(bytes: &[u8]) -> u32 {
    let mut low = 1_u32;
    let mut high = 0_u32;
    for byte in bytes {
        low = (low + u32::from(*byte)) % 65_521;
        high = (high + low) % 65_521;
    }
    (high << 16) | low
}

/// Reads one pixel, where a clear bit is black.
fn dark(png: &Png, x: u32, y: u32) -> bool {
    let row_bytes = (png.width as usize).div_ceil(8);
    let row = 1 + y as usize * (row_bytes + 1);
    assert_eq!(png.pixels[row - 1], 0, "filter byte");
    let byte = png.pixels[row + x as usize / 8];
    byte & (0x80 >> (x % 8)) == 0
}

#[test]
fn a_rendered_qr_is_a_square_one_bit_png_with_a_quiet_zone() {
    let png = read_png(&qr_png(&lan().encode().unwrap()).unwrap());
    assert_eq!(png.bit_depth, 1);
    assert_eq!(png.colour_type, 0, "greyscale");
    assert_eq!(png.width, png.height, "square");

    // Four modules of quiet zone on every side, and one pixel per module, so the border
    // is four pixels of white.
    for offset in 0..4 {
        for along in 0..png.width {
            assert!(!dark(&png, along, offset), "top quiet zone");
            assert!(!dark(&png, along, png.height - 1 - offset), "bottom");
            assert!(!dark(&png, offset, along), "left");
            assert!(!dark(&png, png.width - 1 - offset, along), "right");
        }
    }
    // The finder pattern's outer ring starts right after the quiet zone.
    assert!(dark(&png, 4, 4), "finder pattern");
    assert!(dark(&png, 10, 4));
    assert!(!dark(&png, 5, 5), "finder pattern inner ring");
}

#[test]
fn the_symbol_grows_with_the_payload_and_stays_within_the_reply_limit() {
    let short = qr_png("vfq1.aaaa").unwrap();
    let long = qr_png(&relay().encode().unwrap()).unwrap();
    let largest = qr_png(&"v".repeat(MAX_PAYLOAD_BYTES)).unwrap();
    assert!(read_png(&short).width < read_png(&long).width);
    assert!(read_png(&long).width < read_png(&largest).width);
    for png in [&short, &long, &largest] {
        assert!(
            png.len() <= MAX_IMAGE_BYTES,
            "{} bytes is over the limit",
            png.len()
        );
    }
}

#[test]
fn rendering_is_byte_for_byte_repeatable() {
    let payload = lan().encode().unwrap();
    assert_eq!(qr_png(&payload).unwrap(), qr_png(&payload).unwrap());
}

#[test]
fn an_empty_or_oversized_payload_renders_nothing() {
    assert_eq!(qr_png(""), Err(SetupFailure::Payload));
    assert_eq!(
        qr_png(&"v".repeat(MAX_PAYLOAD_BYTES + 1)),
        Err(SetupFailure::Payload)
    );
}

#[test]
fn a_rendered_qr_does_not_contain_the_code_as_bytes() {
    // The pixels encode it, but the file must not carry the text itself: a QR is the
    // out-of-band channel, not a container to read a secret back out of.
    let envelope = lan();
    let png = qr_png(&envelope.encode().unwrap()).unwrap();
    assert!(!png.windows(4).any(|window| window == b"vfp_"));
}

#[test]
fn a_screen_request_takes_four_to_eight_digits_and_never_shows_them() {
    let request = SetupRequest::new("482913", SetupKind::Lan).unwrap();
    assert_eq!(request.pin(), "482913");
    assert_eq!(request.kind(), SetupKind::Lan);
    let shown = format!("{request:?}");
    assert!(shown.contains("Lan"));
    assert!(!shown.contains("482913"));
    assert!(SetupRequest::new("1234", SetupKind::Relay).is_ok());
    assert!(SetupRequest::new("12345678", SetupKind::Lan).is_ok());
    for pin in ["", "123", "123456789", "12 34", "12a4", "१२३४", "1234\n"] {
        assert_eq!(
            SetupRequest::new(pin, SetupKind::Lan),
            Err(SetupFailure::Pin),
            "{pin:?}"
        );
    }
}

#[test]
fn an_mdns_name_gets_the_local_domain_and_a_non_name_gets_nothing() {
    assert_eq!(mdns_host("fambuddy").as_deref(), Some("fambuddy.local"));
    assert_eq!(
        mdns_host("  FamBuddy\n").as_deref(),
        Some("fambuddy.local"),
        "a hostname is case-insensitive and the reply may carry whitespace"
    );
    // Already qualified, including a Buddy renamed by Avahi after a name clash.
    assert_eq!(
        mdns_host("fambuddy-2.local").as_deref(),
        Some("fambuddy-2.local")
    );
    for name in [
        "",
        "  ",
        ".",
        "fambuddy..local",
        "-fambuddy",
        "fambuddy-",
        "fam buddy",
        "fambuddy!",
        // An address is not a name to append a domain to.
        "10.103.1.70:5443",
        "fambuddy.local/evil",
    ] {
        assert_eq!(mdns_host(name), None, "{name:?}");
    }
    assert_eq!(mdns_host(&"a".repeat(64)), None, "one label is 63 at most");
    assert!(mdns_host(&"a".repeat(63)).is_some());
}

#[test]
fn an_envelope_carries_an_address_only_when_the_device_knows_one() {
    let code = || "vfp_c0ffee".to_owned();
    let complete = envelope(
        SetupKind::Lan,
        code(),
        Some("fambuddy"),
        Some(5443),
        FINGERPRINT,
    );
    assert_eq!(complete.host.as_deref(), Some("fambuddy.local"));
    assert_eq!(complete.port, Some(5443));
    assert_eq!(complete.fingerprint.as_deref(), Some(FINGERPRINT));

    // Each missing piece drops the pair it belongs to, and never the code.
    for (hostname, port, fingerprint) in [
        (None, Some(5443), FINGERPRINT),
        (Some("fambuddy"), None, FINGERPRINT),
        (Some("not a hostname"), Some(5443), FINGERPRINT),
    ] {
        let partial = envelope(SetupKind::Lan, code(), hostname, port, fingerprint);
        assert_eq!(partial.kind, SetupKind::Lan);
        assert_eq!(partial.code, code());
        assert_eq!(partial.host, None);
        assert_eq!(partial.port, None);
        assert_eq!(
            partial.fingerprint.as_deref(),
            Some(FINGERPRINT),
            "a hub with no address to give still names its certificate"
        );
        assert!(partial.encode().is_ok());
    }
    // A hub that served no certificate names none, rather than naming an empty one.
    let unnamed = envelope(SetupKind::Lan, code(), Some("fambuddy"), Some(5443), "");
    assert_eq!(unnamed.fingerprint, None);
    assert_eq!(unnamed.host.as_deref(), Some("fambuddy.local"));

    // A relay code needs no address and is given none, whatever the device knows.
    let relay = envelope(
        SetupKind::Relay,
        code(),
        Some("fambuddy"),
        Some(5443),
        FINGERPRINT,
    );
    assert_eq!(relay.kind, SetupKind::Relay);
    assert_eq!(
        (relay.host, relay.port, relay.fingerprint),
        (None, None, None)
    );
}
