//! The QR a parent scans at the Buddy's screen: the versioned envelope carrying a
//! one-use setup code, and the PNG the screen renders.
//!
//! Portable on purpose. The screen's transport and the kiosk live behind
//! `target_os = "linux"`, so keeping the envelope and the encoding here is what makes
//! them testable on any development machine.
use serde::{Deserialize, Serialize};

/// Refuse a longer payload before encoding. `vulture-chat-crypto` caps a setup code at
/// the same size, and a symbol too dense to scan is not worth rendering.
pub const MAX_PAYLOAD_BYTES: usize = 1024;

/// A rendered QR has to cross the display socket in one reply.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024;

/// White modules around the symbol, as the QR standard asks for.
const QUIET_MODULES: usize = 4;

/// The envelope prefix, so a parent app can refuse a payload it does not understand
/// before trying to parse it.
pub const ENVELOPE_PREFIX: &str = "vfq1.";

/// Which way a scanned code is redeemed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupKind {
    /// On the home network: the app dials this hub directly and pins its certificate.
    Lan,
    /// Through the family server, on or off the home network.
    Relay,
}

/// What the QR carries. One envelope for both kinds so a parent app has one parser and
/// one version to check.
///
/// The `Lan` fields are what a parent would otherwise have to gather by hand: the
/// address, and the certificate fingerprint the docs ask them to read out of
/// `openssl x509`. Carrying them here is the point of the feature.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SetupEnvelope {
    pub kind: SetupKind,
    /// The one-use code: `vfp_…` for [`SetupKind::Lan`], `vfb1.…` for
    /// [`SetupKind::Relay`].
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Uppercase `AA:BB:…` SHA-256 of the hub's leaf certificate, in the same shape the
    /// parent app already compares and pins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// The code is a bearer secret, so it never reaches a log through `Debug`. Same reason
/// `WifiJoin` hides its password and PIN.
impl std::fmt::Debug for SetupEnvelope {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SetupEnvelope")
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl SetupEnvelope {
    /// A code redeemed on the home network, with what is known about reaching and
    /// trusting this hub.
    ///
    /// Both parts are optional because either can be missing on a given device, and a
    /// wrong address or fingerprint is worse than none: the parent's app then discovers
    /// the address, or asks for it, exactly as it does today.
    pub fn lan(code: String, address: Option<(String, u16)>, fingerprint: Option<String>) -> Self {
        let (host, port) = match address {
            Some((host, port)) => (Some(host), Some(port)),
            None => (None, None),
        };
        Self {
            kind: SetupKind::Lan,
            code,
            host,
            port,
            fingerprint,
        }
    }

    /// A code redeemed through the family server. It needs no address: the code itself
    /// binds the device and the relay origin.
    pub fn relay(code: String) -> Self {
        Self {
            kind: SetupKind::Relay,
            code,
            host: None,
            port: None,
            fingerprint: None,
        }
    }

    /// The text a QR carries: the prefix, then URL-safe base64 of the JSON, matching how
    /// `vulture-chat-crypto` encodes a setup code.
    pub fn encode(&self) -> Result<String, SetupFailure> {
        use base64::Engine as _;
        let json = serde_json::to_vec(self).map_err(|_| SetupFailure::Failed)?;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
        let payload = format!("{ENVELOPE_PREFIX}{encoded}");
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(SetupFailure::Payload);
        }
        Ok(payload)
    }
}

/// Why a setup code could not be shown. Each one is a different thing for the parent to
/// do, which is why they are not collapsed into one message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupFailure {
    /// The screen PIN was wrong, or none is set.
    Pin,
    /// Too many wrong PINs; the screen is locked for a while.
    Locked,
    /// Not ready: the clock is still being corrected, so a code would carry a wrong
    /// expiry, or the hub could not be reached at all. Both are answered by waiting,
    /// which is why the screen says one thing for them.
    Clock,
    /// The hub refused: unlicensed, a Sibling, or not built for away-from-home setup.
    Unavailable,
    /// The payload was empty, too long, or too dense for a QR.
    Payload,
    /// Anything else.
    Failed,
}

/// A code and when it stops working, kept together so nothing has to re-parse the code
/// to learn its expiry.
///
/// No `Debug`, `Display` or `Serialize`: the only ways out are [`Self::code`] and
/// [`Self::expires_at`], both of which a caller has to ask for by name.
#[derive(Clone, PartialEq, Eq)]
pub struct SetupCode {
    code: String,
    expires_at: i64,
}

impl SetupCode {
    pub const fn new(code: String, expires_at: i64) -> Self {
        Self { code, expires_at }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub const fn expires_at(&self) -> i64 {
        self.expires_at
    }

    /// Whether the code is still worth showing, judged against the device's clock.
    pub const fn live_at(&self, now: i64) -> bool {
        now < self.expires_at
    }
}

/// What the screen sends to ask for a setup code, checked before anything runs.
///
/// The PIN is checked for shape here and for truth at the hub, which owns the lockout.
/// Mirrors [`crate::domain::network::WifiJoin`], the other screen request that carries a
/// secret.
#[derive(Clone, PartialEq, Eq)]
pub struct SetupRequest {
    pin: String,
    kind: SetupKind,
}

/// The PIN never reaches a log, for the same reason `WifiJoin` hides its password: a
/// screen request is the one place a household secret is typed.
impl std::fmt::Debug for SetupRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SetupRequest")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl SetupRequest {
    /// Four to eight digits, the shape `ConfigureScreenPin` accepts.
    pub fn new(pin: &str, kind: SetupKind) -> Result<Self, SetupFailure> {
        if !(4..=8).contains(&pin.len()) || !pin.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(SetupFailure::Pin);
        }
        Ok(Self {
            pin: pin.to_owned(),
            kind,
        })
    }

    pub fn pin(&self) -> &str {
        &self.pin
    }

    pub const fn kind(&self) -> SetupKind {
        self.kind
    }
}

/// What the screen is given: the QR and when it stops working.
///
/// The code is not here. It is encoded into the pixels and dropped, so the only copy
/// that outlives the request is the one a parent is looking at.
pub struct SetupDisplay {
    pub image: Vec<u8>,
    pub expires_at: i64,
}

/// The envelope for a minted code, from what the device knows about itself.
///
/// This lives beside the envelope rather than in the screen's transport because it is
/// the one part of assembling a QR that makes a decision, and because the transport is
/// `target_os = "linux"` and so cannot be tested off a Buddy.
pub fn envelope(
    kind: SetupKind,
    code: String,
    hostname: Option<&str>,
    port: Option<u16>,
    fingerprint: &str,
) -> SetupEnvelope {
    match kind {
        // A relay code binds the device and the relay origin itself, so an address here
        // would be noise a parent's app might be tempted to trust.
        SetupKind::Relay => SetupEnvelope::relay(code),
        SetupKind::Lan => SetupEnvelope::lan(
            code,
            hostname.and_then(mdns_host).zip(port),
            Some(fingerprint.to_owned()).filter(|value| !value.is_empty()),
        ),
    }
}

/// The name a parent's app should dial, from the name this device answers to.
///
/// Avahi publishes the system hostname in the `.local` domain, so a bare `fambuddy`
/// becomes `fambuddy.local` and a name already carrying a domain is left alone. `None`
/// for anything that is not a hostname, in which case the QR carries no address and the
/// parent's app discovers or is told one — a wrong address would be worse than none.
pub fn mdns_host(hostname: &str) -> Option<String> {
    let name = hostname.trim();
    let labels: Vec<&str> = name.split('.').collect();
    if name.is_empty()
        || name.len() > 253
        || labels.iter().any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return None;
    }
    Some(if labels.len() > 1 {
        name.to_ascii_lowercase()
    } else {
        format!("{}.local", name.to_ascii_lowercase())
    })
}

/// Renders `payload` as a 1-bit PNG, one pixel per QR module.
///
/// One pixel per module on purpose: the kiosk scales the image with CSS, so a symbol
/// stays a couple of kilobytes instead of tens, and every edge lands exactly on a pixel
/// boundary rather than on a resampled one. The stylesheet pairs this with
/// `image-rendering: pixelated`.
///
/// The PNG is written here rather than with an image crate because the output is then
/// byte-for-byte deterministic, which makes it assertable in a test, and because this
/// file has to compile for every supported device platform.
pub fn qr_png(payload: &str) -> Result<Vec<u8>, SetupFailure> {
    if payload.is_empty() || payload.len() > MAX_PAYLOAD_BYTES {
        return Err(SetupFailure::Payload);
    }
    let code = qrcodegen::QrCode::encode_binary(payload.as_bytes(), qrcodegen::QrCodeEcc::Medium)
        .map_err(|_| SetupFailure::Payload)?;
    let modules = usize::try_from(code.size()).map_err(|_| SetupFailure::Failed)?;
    let span = modules + QUIET_MODULES * 2;
    let row_bytes = span.div_ceil(8);
    // One filter byte per row, then the packed pixels.
    let mut raw = Vec::with_capacity((row_bytes + 1) * span);
    for y in 0..span {
        raw.push(0);
        let mut row = vec![0xFF_u8; row_bytes];
        if let Some(module_y) = inside(y, modules) {
            for x in 0..span {
                let Some(module_x) = inside(x, modules) else {
                    continue;
                };
                if code.get_module(module_x, module_y) {
                    // 1-bit greyscale: a clear bit is black, so a dark module clears one.
                    row[x / 8] &= !(0x80_u8 >> (x % 8));
                }
            }
        }
        raw.extend_from_slice(&row);
    }
    let png = encode_png(span, &raw)?;
    if png.len() > MAX_IMAGE_BYTES {
        return Err(SetupFailure::Payload);
    }
    Ok(png)
}

/// Maps a pixel back to its QR module, or `None` inside the quiet zone.
fn inside(pixel: usize, modules: usize) -> Option<i32> {
    let module = pixel.checked_sub(QUIET_MODULES)?;
    if module >= modules {
        return None;
    }
    i32::try_from(module).ok()
}

/// A square 1-bit greyscale PNG around already-packed scanlines.
fn encode_png(dimension: usize, raw: &[u8]) -> Result<Vec<u8>, SetupFailure> {
    let side = u32::try_from(dimension).map_err(|_| SetupFailure::Failed)?;
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&side.to_be_bytes());
    header.extend_from_slice(&side.to_be_bytes());
    // 1 bit per sample, colour type 0 (greyscale), deflate, no filtering, no interlace.
    header.extend_from_slice(&[1, 0, 0, 0, 0]);

    let mut png = Vec::with_capacity(raw.len() + 64);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    chunk(&mut png, b"IHDR", &header)?;
    chunk(&mut png, b"IDAT", &deflate_stored(raw)?)?;
    chunk(&mut png, b"IEND", &[])?;
    Ok(png)
}

/// A zlib stream of stored (uncompressed) deflate blocks.
///
/// A QR would compress well, but a compressor is a dependency and a source of
/// non-determinism, and a symbol is only a few kilobytes uncompressed. Deterministic
/// bytes are worth more here than a smaller file.
fn deflate_stored(raw: &[u8]) -> Result<Vec<u8>, SetupFailure> {
    // 0x78 0x01: deflate, 32 KiB window, no preset dictionary. The pair is divisible by
    // 31, which is the header check zlib applies.
    let mut out = vec![0x78, 0x01];
    let blocks = raw.chunks(0xFFFF).count();
    for (index, block) in raw.chunks(0xFFFF).enumerate() {
        let last = index + 1 == blocks;
        // Three bits of block header, then padding to the byte boundary: BFINAL and
        // BTYPE 00 for a stored block.
        out.push(u8::from(last));
        let length = u16::try_from(block.len()).map_err(|_| SetupFailure::Failed)?;
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(!length).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&adler32(raw).to_be_bytes());
    Ok(out)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) -> Result<(), SetupFailure> {
    let length = u32::try_from(body.len()).map_err(|_| SetupFailure::Failed)?;
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    let mut checked = Vec::with_capacity(kind.len() + body.len());
    checked.extend_from_slice(kind);
    checked.extend_from_slice(body);
    out.extend_from_slice(&crc32(&checked).to_be_bytes());
    Ok(())
}

fn crc32(bytes: &[u8]) -> u32 {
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

fn adler32(bytes: &[u8]) -> u32 {
    let mut low = 1_u32;
    let mut high = 0_u32;
    for byte in bytes {
        low = (low + u32::from(*byte)) % 65_521;
        high = (high + low) % 65_521;
    }
    (high << 16) | low
}
