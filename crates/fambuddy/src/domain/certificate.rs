//! The fingerprint of the certificate this hub serves.
//!
//! A parent app on the home network trusts the hub by pinning this value, because the
//! certificate is signed by a per-home authority no public root knows. Until now nothing
//! here produced it and the documentation asked the parent to run `openssl` by hand; a
//! QR can carry it instead, which is most of why the QR is worth having.

/// SHA-256 of the leaf certificate's DER, uppercase and colon-separated, exactly as
/// `openssl x509 -fingerprint -sha256` prints it and as the parent app compares it.
///
/// The leaf is the first certificate in the file: a chain lists the end entity before
/// its issuers, and what a parent pins is what the handshake presents as the end entity.
/// `None` means the bytes held no certificate, which is for the caller to decide about —
/// a hub with no fingerprint to offer still serves everything else.
pub fn fingerprint(pem: &[u8]) -> Option<String> {
    use sha2::Digest as _;
    let der = leaf(pem)?;
    Some(
        sha2::Sha256::digest(&der)
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

/// The DER of the first certificate block, with the line wrapping PEM adds removed.
fn leaf(pem: &[u8]) -> Option<Vec<u8>> {
    use base64::Engine as _;
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let text = std::str::from_utf8(pem).ok()?;
    let start = text.find(BEGIN)? + BEGIN.len();
    let body = &text[start..];
    let body = &body[..body.find(END)?];
    let encoded: String = body.split_whitespace().collect();
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()
}
