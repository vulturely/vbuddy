//! The fingerprint a parent app pins, read out of the PEM the transport serves.
use crate::domain::certificate::fingerprint;

/// A PEM block around `body`, wrapped at 64 columns the way OpenSSL writes one.
fn block(body: &str) -> String {
    let wrapped: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|chunk| std::str::from_utf8(chunk).unwrap())
        .collect();
    format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        wrapped.join("\n")
    )
}

/// `YWJj` is `abc`, whose SHA-256 is a published test vector, so this checks the digest
/// is taken over the decoded DER and not over the text around it — the mistake that
/// would produce a fingerprint no `openssl x509 -fingerprint -sha256` ever matches.
const ABC: &str = "YWJj";
const ABC_FINGERPRINT: &str = "BA:78:16:BF:8F:01:CF:EA:41:41:40:DE:5D:AE:22:23:B0:03:61:A3:96:17:7A:9C:B4:10:FF:61:F2:00:15:AD";

#[test]
fn a_fingerprint_is_the_digest_of_the_decoded_certificate() {
    assert_eq!(
        fingerprint(block(ABC).as_bytes()).as_deref(),
        Some(ABC_FINGERPRINT)
    );
    // Line wrapping is PEM's, not the certificate's: a body split across lines, or
    // carrying Windows line endings, is the same certificate.
    let long = "QUJDRA".repeat(40);
    let one_line = format!("-----BEGIN CERTIFICATE-----\n{long}\n-----END CERTIFICATE-----\n");
    assert_eq!(
        fingerprint(block(&long).as_bytes()),
        fingerprint(one_line.as_bytes())
    );
    assert_eq!(
        fingerprint(block(ABC).replace('\n', "\r\n").as_bytes()).as_deref(),
        Some(ABC_FINGERPRINT)
    );
}

#[test]
fn a_chain_is_fingerprinted_by_its_leaf_and_not_by_its_issuer() {
    // The end entity comes first in a chain file, and a parent pins what the handshake
    // presents as the end entity.
    let chain = format!("{}{}", block(ABC), block(&"QUJDRA".repeat(40)));
    assert_eq!(
        fingerprint(chain.as_bytes()).as_deref(),
        Some(ABC_FINGERPRINT)
    );
    // Leading commentary, as some tools emit above the block.
    let annotated = format!(
        "subject=CN = FamBuddy\nissuer=CN = FamBuddy Home CA\n{}",
        block(ABC)
    );
    assert_eq!(
        fingerprint(annotated.as_bytes()).as_deref(),
        Some(ABC_FINGERPRINT)
    );
}

#[test]
fn bytes_holding_no_certificate_yield_no_fingerprint() {
    for bytes in [
        b"".as_slice(),
        b"not a certificate".as_slice(),
        // A key file, which is what a swapped pair of paths would hand this.
        b"-----BEGIN PRIVATE KEY-----\nYWJj\n-----END PRIVATE KEY-----\n".as_slice(),
        // Opened but never closed, so the body's extent is unknown.
        b"-----BEGIN CERTIFICATE-----\nYWJj\n".as_slice(),
        // Not base64 at all.
        b"-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n".as_slice(),
        // Not UTF-8.
        &[0x89, 0xFF, 0xFE],
    ] {
        assert_eq!(
            fingerprint(bytes),
            None,
            "{:?}",
            String::from_utf8_lossy(bytes)
        );
    }
}

#[tokio::test]
async fn a_hub_offers_the_fingerprint_of_the_certificate_it_was_given() {
    let f = super::fixture().await;
    // The test fixture configures no transport, and a hub without one has nothing to
    // offer rather than something wrong to offer.
    assert_eq!(f.hub.certificate_fingerprint(), None);
    assert_eq!(
        f.hub
            .clone()
            .with_certificate(block(ABC).as_bytes())
            .certificate_fingerprint(),
        Some(ABC_FINGERPRINT)
    );
    assert_eq!(
        f.hub
            .clone()
            .with_certificate(b"-----BEGIN PRIVATE KEY-----\nYWJj\n-----END PRIVATE KEY-----\n")
            .certificate_fingerprint(),
        None
    );
}
