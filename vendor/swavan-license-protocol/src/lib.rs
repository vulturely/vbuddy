//! Offline, purpose-bound Ed25519 licensing documents. Keys are always caller-pinned.
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub const MAX_TOKEN_BYTES: usize = 65_536;
pub const MAX_REVOCATION_IDS: usize = 1024;
pub const MAX_REVOCATION_PAGES: usize = 64;
pub const MAX_REVOCATION_BUNDLE_BYTES: usize = MAX_TOKEN_BYTES * MAX_REVOCATION_PAGES;
pub const ISSUER: &str = "swavan";
pub const MAX_FEATURES: usize = 128;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    License,
    Policy,
    Revocation,
    Activation,
}
impl DocumentKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::License => "swavan-license+jwt",
            Self::Policy => "swavan-policy+jwt",
            Self::Revocation => "swavan-revocation+jwt",
            Self::Activation => "swavan-activation+jwt",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    TooLarge,
    Malformed,
    InvalidHeader,
    UnknownKey,
    InvalidKey,
    InvalidSignature,
    InvalidClaims,
    InvalidTime,
    InvalidSelector,
}
impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "document exceeds size limit",
            Self::Malformed => "malformed document",
            Self::InvalidHeader => "invalid document header",
            Self::UnknownKey => "untrusted signing key",
            Self::InvalidKey => "invalid signing key",
            Self::InvalidSignature => "invalid signature",
            Self::InvalidClaims => "invalid document claims",
            Self::InvalidTime => "document is outside its validity interval",
            Self::InvalidSelector => "invalid feature selector",
        })
    }
}
impl std::error::Error for ProtocolError {}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    alg: String,
    typ: String,
    kid: String,
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'@'))
}
fn feature_identifier(s: &str) -> bool {
    identifier(s) && s.split('.').all(|segment| !segment.is_empty())
}
fn features_valid(features: &[String]) -> bool {
    features.len() <= MAX_FEATURES
        && features.iter().all(|feature| feature_identifier(feature))
        && features
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            .len()
            == features.len()
}
pub fn validate_feature_ids(features: &[String]) -> Result<(), ProtocolError> {
    if features_valid(features) {
        Ok(())
    } else {
        Err(ProtocolError::InvalidClaims)
    }
}
pub fn validate_audience(audience: &str) -> Result<(), ProtocolError> {
    if identifier(audience) {
        Ok(())
    } else {
        Err(ProtocolError::InvalidClaims)
    }
}
fn selector_valid(selector: &str) -> bool {
    selector.len() <= 128
        && selector
            .strip_suffix(".*")
            .map_or_else(|| feature_identifier(selector), feature_identifier)
}
fn audience_matches(actual: &str, expected: &str) -> Result<(), ProtocolError> {
    if !identifier(expected) || actual != expected {
        Err(ProtocolError::InvalidClaims)
    } else {
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyDelegation {
    pub kid: String,
    pub public_key: String,
}
impl PolicyDelegation {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if !identifier(&self.kid) {
            return Err(ProtocolError::InvalidClaims);
        }
        decode_key(&self.public_key).map(|_| ())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeatIdentity {
    pub pool_id: String,
    pub user_id: String,
    pub renewal_url: String,
}
impl SeatIdentity {
    fn validate(&self) -> Result<(), ProtocolError> {
        if !identifier(&self.pool_id)
            || !identifier(&self.user_id)
            || self.renewal_url.is_empty()
            || self.renewal_url.len() > 2048
            || self.renewal_url.bytes().any(|byte| byte.is_ascii_control())
        {
            return Err(ProtocolError::InvalidClaims);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LicenseClaims {
    pub schema_version: u32,
    pub iss: String,
    pub aud: String,
    pub license_id: String,
    pub organization_id: String,
    pub edition: String,
    pub features: Vec<String>,
    pub iat: i64,
    pub nbf: Option<i64>,
    pub exp: Option<i64>,
    pub revision: u64,
    pub policy_key: Option<PolicyDelegation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_public_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<SeatIdentity>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PolicyMode {
    Managed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyClaims {
    pub schema_version: u32,
    pub iss: String,
    pub aud: String,
    pub organization_id: String,
    pub revision: u64,
    pub iat: i64,
    pub nbf: Option<i64>,
    pub exp: Option<i64>,
    pub mode: PolicyMode,
    pub denied: Vec<String>,
    pub allowed: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_license_pool: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationClaims {
    pub schema_version: u32,
    pub iss: String,
    pub aud: String,
    pub revision: u64,
    pub iat: i64,
    pub revoked_license_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<RevocationBatch>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationBatch {
    pub id: String,
    pub index: usize,
    pub total: usize,
}
fn common(version: u32, iss: &str, aud: &str, revision: u64) -> Result<(), ProtocolError> {
    if version != 1 || iss != ISSUER || !identifier(aud) || revision == 0 {
        Err(ProtocolError::InvalidClaims)
    } else {
        Ok(())
    }
}
fn temporal(iat: i64, nbf: Option<i64>, exp: Option<i64>, now: i64) -> Result<(), ProtocolError> {
    if iat < 0
        || iat > now
        || nbf.is_some_and(|n| n < iat || n > now)
        || exp.is_some_and(|e| e <= iat || e <= now || nbf.is_some_and(|n| e <= n))
    {
        Err(ProtocolError::InvalidTime)
    } else {
        Ok(())
    }
}
impl LicenseClaims {
    pub fn validate_for_audience(&self, expected: &str, now: i64) -> Result<(), ProtocolError> {
        audience_matches(&self.aud, expected)?;
        self.validate(now)
    }
    pub fn validate(&self, now: i64) -> Result<(), ProtocolError> {
        common(self.schema_version, &self.iss, &self.aud, self.revision)?;
        if !identifier(&self.license_id)
            || !identifier(&self.organization_id)
            || !identifier(&self.edition)
            || !features_valid(&self.features)
        {
            return Err(ProtocolError::InvalidClaims);
        }
        if let Some(seat) = &self.seat {
            seat.validate()?;
            if self.device_public_key.is_none() || self.exp.is_none() {
                return Err(ProtocolError::InvalidClaims);
            }
        }
        if let Some(key) = &self.device_public_key {
            decode_key(key)?;
        }
        if let Some(key) = &self.policy_key {
            key.validate()?;
        }
        temporal(self.iat, self.nbf, self.exp, now)
    }
}
impl PolicyClaims {
    pub fn validate(&self, now: i64) -> Result<(), ProtocolError> {
        common(self.schema_version, &self.iss, &self.aud, self.revision)?;
        if self
            .required_license_pool
            .as_ref()
            .is_some_and(|pool| !identifier(pool))
            || !identifier(&self.organization_id)
            || self.denied.len() > MAX_FEATURES + 1
            || self
                .allowed
                .as_ref()
                .is_some_and(|allowed| !features_valid(allowed))
        {
            return Err(ProtocolError::InvalidClaims);
        }
        if self.denied.iter().any(|selector| !selector_valid(selector))
            || self
                .denied
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>()
                .len()
                != self.denied.len()
        {
            return Err(ProtocolError::InvalidSelector);
        }
        temporal(self.iat, self.nbf, self.exp, now)
    }
    pub fn validate_for_audience(&self, expected: &str, now: i64) -> Result<(), ProtocolError> {
        audience_matches(&self.aud, expected)?;
        self.validate(now)
    }
    pub fn allows(&self, feature: &str) -> bool {
        feature_identifier(feature)
            && !self.denied.iter().any(|selector| {
                selector == feature
                    || selector
                        .strip_suffix('*')
                        .is_some_and(|prefix| feature.starts_with(prefix))
            })
            && self
                .allowed
                .as_ref()
                .is_none_or(|allowed| allowed.iter().any(|allowed| allowed == feature))
    }
}
impl RevocationClaims {
    pub fn validate_for_audience(&self, expected: &str, now: i64) -> Result<(), ProtocolError> {
        audience_matches(&self.aud, expected)?;
        self.validate(now)
    }
    pub fn validate(&self, now: i64) -> Result<(), ProtocolError> {
        common(self.schema_version, &self.iss, &self.aud, self.revision)?;
        if self.revoked_license_ids.len() > MAX_REVOCATION_IDS
            || self.revoked_license_ids.iter().any(|s| !identifier(s))
        {
            return Err(ProtocolError::InvalidClaims);
        }
        if self.batch.as_ref().is_some_and(|batch| {
            !identifier(&batch.id)
                || batch.total < 2
                || batch.total > MAX_REVOCATION_PAGES
                || batch.index >= batch.total
        }) {
            return Err(ProtocolError::InvalidClaims);
        }
        temporal(self.iat, None, None, now)
    }
}
/// A multi-page file is newline-separated JWS documents. Signed batch metadata
/// makes missing, reordered, mixed or duplicate pages invalid before any import.
pub fn verify_revocation_bundle(
    document: &str,
    keys: &BTreeMap<String, String>,
    now: i64,
) -> Result<(Vec<RevocationClaims>, String), ProtocolError> {
    if document.len() > MAX_REVOCATION_BUNDLE_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    let tokens: Vec<_> = document
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if tokens.is_empty() || tokens.len() > MAX_REVOCATION_PAGES {
        return Err(ProtocolError::InvalidClaims);
    }
    let mut pages: Vec<RevocationClaims> = Vec::new();
    let mut issuer = String::new();
    for (index, token) in tokens.iter().enumerate() {
        let (claims, kid) =
            verify_with_key_id::<RevocationClaims>(token, keys, DocumentKind::Revocation)?;
        claims.validate(now)?;
        if index == 0 {
            issuer = kid;
        } else if kid != issuer {
            return Err(ProtocolError::InvalidClaims);
        }
        match (&claims.batch, tokens.len()) {
            (None, 1) => {}
            (Some(batch), count) if batch.index == index && batch.total == count => {
                if let Some(first) = pages.first() {
                    if first.batch.as_ref().map(|first| &first.id) != Some(&batch.id)
                        || first.revision.checked_add(index as u64) != Some(claims.revision)
                        || first.iat != claims.iat
                        || first.aud != claims.aud
                    {
                        return Err(ProtocolError::InvalidClaims);
                    }
                }
            }
            _ => return Err(ProtocolError::InvalidClaims),
        }
        pages.push(claims);
    }
    Ok((pages, issuer))
}
pub fn verify_revocation_bundle_for_audience(
    document: &str,
    keys: &BTreeMap<String, String>,
    expected: &str,
    now: i64,
) -> Result<(Vec<RevocationClaims>, String), ProtocolError> {
    let (pages, kid) = verify_revocation_bundle(document, keys, now)?;
    for page in &pages {
        page.validate_for_audience(expected, now)?;
    }
    Ok((pages, kid))
}
fn decode_key(encoded: &str) -> Result<VerifyingKey, ProtocolError> {
    let bytes: [u8; 32] = STANDARD
        .decode(encoded)
        .map_err(|_| ProtocolError::InvalidKey)?
        .try_into()
        .map_err(|_| ProtocolError::InvalidKey)?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| ProtocolError::InvalidKey)
}
pub fn sign<T: Serialize>(
    claims: &T,
    secret: &[u8],
    kid: &str,
    kind: DocumentKind,
) -> Result<String, ProtocolError> {
    if !identifier(kid) {
        return Err(ProtocolError::InvalidHeader);
    }
    let secret: &[u8; 32] = secret.try_into().map_err(|_| ProtocolError::InvalidKey)?;
    let header = Header {
        alg: "EdDSA".into(),
        typ: kind.as_str().into(),
        kid: kid.into(),
    };
    let header =
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).map_err(|_| ProtocolError::Malformed)?);
    let payload =
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).map_err(|_| ProtocolError::Malformed)?);
    let input = format!("{header}.{payload}");
    let token = format!(
        "{input}.{}",
        URL_SAFE_NO_PAD.encode(
            SigningKey::from_bytes(secret)
                .sign(input.as_bytes())
                .to_bytes()
        )
    );
    if token.len() > MAX_TOKEN_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    Ok(token)
}
pub fn verify<T: DeserializeOwned>(
    token: &str,
    keys: &BTreeMap<String, String>,
    kind: DocumentKind,
) -> Result<T, ProtocolError> {
    verify_with_key_id(token, keys, kind).map(|(claims, _)| claims)
}
pub fn verify_with_key_id<T: DeserializeOwned>(
    token: &str,
    keys: &BTreeMap<String, String>,
    kind: DocumentKind,
) -> Result<(T, String), ProtocolError> {
    if token.len() > MAX_TOKEN_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    let parts: Vec<_> = token.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
        return Err(ProtocolError::Malformed);
    }
    let header: Header = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[0])
            .map_err(|_| ProtocolError::Malformed)?,
    )
    .map_err(|_| ProtocolError::InvalidHeader)?;
    if header.alg != "EdDSA" || header.typ != kind.as_str() || !identifier(&header.kid) {
        return Err(ProtocolError::InvalidHeader);
    }
    let key = decode_key(keys.get(&header.kid).ok_or(ProtocolError::UnknownKey)?)?;
    let signature = Signature::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[2])
            .map_err(|_| ProtocolError::Malformed)?,
    )
    .map_err(|_| ProtocolError::InvalidSignature)?;
    key.verify_strict(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
        .map_err(|_| ProtocolError::InvalidSignature)?;
    serde_json::from_slice::<T>(
        &URL_SAFE_NO_PAD
            .decode(parts[1])
            .map_err(|_| ProtocolError::Malformed)?,
    )
    .map_err(|_| ProtocolError::InvalidClaims)
    .map(|claims| (claims, header.kid))
}
/// A self-signed proof of device-key possession, never a vendor access grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivationClaims {
    pub schema_version: u32,
    pub aud: String,
    pub application_id: String,
    pub request_id: String,
    pub device_public_key: String,
    pub iat: i64,
}
impl ActivationClaims {
    pub fn validate_for_audience(&self, expected: &str, now: i64) -> Result<(), ProtocolError> {
        audience_matches(&self.aud, expected)?;
        self.validate(now)
    }
    pub fn validate(&self, now: i64) -> Result<(), ProtocolError> {
        if self.schema_version != 1
            || !identifier(&self.aud)
            || !identifier(&self.application_id)
            || !identifier(&self.request_id)
        {
            return Err(ProtocolError::InvalidClaims);
        }
        decode_key(&self.device_public_key)?;
        temporal(self.iat, None, None, now)
    }
}
pub fn public_key(seed: &[u8]) -> Result<String, ProtocolError> {
    let seed: &[u8; 32] = seed.try_into().map_err(|_| ProtocolError::InvalidKey)?;
    Ok(STANDARD.encode(SigningKey::from_bytes(seed).verifying_key().to_bytes()))
}
pub fn sign_activation(
    seed: &[u8],
    application_id: &str,
    request_id: &str,
    now: i64,
) -> Result<String, ProtocolError> {
    sign_activation_for_audience(seed, application_id, application_id, request_id, now)
}
pub fn sign_activation_for_audience(
    seed: &[u8],
    application_id: &str,
    audience: &str,
    request_id: &str,
    now: i64,
) -> Result<String, ProtocolError> {
    let claims = ActivationClaims {
        schema_version: 1,
        aud: audience.into(),
        application_id: application_id.into(),
        request_id: request_id.into(),
        device_public_key: public_key(seed)?,
        iat: now,
    };
    claims.validate(now)?;
    sign(&claims, seed, "device", DocumentKind::Activation)
}
pub fn verify_activation(token: &str, now: i64) -> Result<ActivationClaims, ProtocolError> {
    if token.len() > MAX_TOKEN_BYTES {
        return Err(ProtocolError::TooLarge);
    }
    let parts: Vec<_> = token.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|part| part.is_empty()) {
        return Err(ProtocolError::Malformed);
    }
    // This untrusted decode chooses only the device verification key. Claims are
    // used only after proof of possession and strict purpose/header validation.
    let untrusted: ActivationClaims = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[1])
            .map_err(|_| ProtocolError::Malformed)?,
    )
    .map_err(|_| ProtocolError::InvalidClaims)?;
    let keys = BTreeMap::from([("device".into(), untrusted.device_public_key)]);
    let claims: ActivationClaims = verify(token, &keys, DocumentKind::Activation)?;
    claims.validate(now)?;
    Ok(claims)
}
#[cfg(test)]
mod tests {
    use super::*;
    const TEST_AUDIENCE: &str = "report-engine";
    fn claims() -> LicenseClaims {
        LicenseClaims {
            schema_version: 1,
            iss: ISSUER.into(),
            aud: TEST_AUDIENCE.into(),
            license_id: "license-1".into(),
            organization_id: "org-1".into(),
            edition: "enterprise".into(),
            features: vec!["reports.export".into(), "analytics.compute".into()],
            iat: 100,
            nbf: Some(100),
            exp: Some(200),
            revision: 1,
            policy_key: None,
            device_public_key: None,
            seat: None,
        }
    }
    fn keys(seed: u8) -> BTreeMap<String, String> {
        BTreeMap::from([(
            "root".into(),
            STANDARD.encode(
                SigningKey::from_bytes(&[seed; 32])
                    .verifying_key()
                    .to_bytes(),
            ),
        )])
    }
    #[test]
    fn seat_claims_require_binding_expiry_and_valid_identity() {
        let mut license = claims();
        license.seat = Some(SeatIdentity {
            pool_id: "pool-1".into(),
            user_id: "user-1".into(),
            renewal_url: "https://licenses.example/renew".into(),
        });
        assert_eq!(license.validate(100), Err(ProtocolError::InvalidClaims));
        license.device_public_key =
            Some(STANDARD.encode(SigningKey::from_bytes(&[7; 32]).verifying_key().to_bytes()));
        license.validate(100).unwrap();
        license.exp = None;
        assert_eq!(license.validate(100), Err(ProtocolError::InvalidClaims));
        license.exp = Some(200);
        for invalid in ["", "bad id"] {
            license.seat.as_mut().unwrap().pool_id = invalid.into();
            assert_eq!(license.validate(100), Err(ProtocolError::InvalidClaims));
        }
        license.seat.as_mut().unwrap().pool_id = "pool-1".into();
        license.seat.as_mut().unwrap().user_id = "bad id".into();
        assert_eq!(license.validate(100), Err(ProtocolError::InvalidClaims));
        license.seat.as_mut().unwrap().user_id = "user-1".into();
        for invalid in [String::new(), "https://example/\n".into(), "x".repeat(2049)] {
            license.seat.as_mut().unwrap().renewal_url = invalid;
            assert_eq!(license.validate(100), Err(ProtocolError::InvalidClaims));
        }
    }
    #[test]
    fn optional_seat_fields_preserve_legacy_wire_shape() {
        let license = claims();
        let value = serde_json::to_value(&license).unwrap();
        assert!(value.get("seat").is_none());
        assert_eq!(
            serde_json::from_value::<LicenseClaims>(value).unwrap(),
            license
        );
        let mut policy = PolicyClaims {
            schema_version: 1,
            iss: ISSUER.into(),
            aud: license.aud.clone(),
            organization_id: "org".into(),
            revision: 1,
            iat: 100,
            nbf: None,
            exp: None,
            mode: PolicyMode::Managed,
            denied: vec![],
            allowed: None,
            required_license_pool: None,
        };
        let value = serde_json::to_value(&policy).unwrap();
        assert!(value.get("required_license_pool").is_none());
        assert_eq!(
            serde_json::from_value::<PolicyClaims>(value).unwrap(),
            policy
        );
        policy.required_license_pool = Some("pool-1".into());
        policy.validate(100).unwrap();
        policy.required_license_pool = Some("bad id".into());
        assert_eq!(policy.validate(100), Err(ProtocolError::InvalidClaims));
    }
    #[test]
    fn crypto_and_purpose() {
        let token = sign(&claims(), &[7; 32], "root", DocumentKind::License).unwrap();
        verify::<LicenseClaims>(&token, &keys(7), DocumentKind::License)
            .unwrap()
            .validate(100)
            .unwrap();
        assert_eq!(
            verify::<LicenseClaims>(&token, &keys(8), DocumentKind::License).unwrap_err(),
            ProtocolError::InvalidSignature
        );
        assert_eq!(
            verify::<LicenseClaims>(&token, &keys(7), DocumentKind::Policy).unwrap_err(),
            ProtocolError::InvalidHeader
        );
        let mut parts: Vec<String> = token.split('.').map(str::to_string).collect();
        parts[1] = URL_SAFE_NO_PAD.encode(b"{}");
        assert_eq!(
            verify::<LicenseClaims>(&parts.join("."), &keys(7), DocumentKind::License).unwrap_err(),
            ProtocolError::InvalidSignature
        );
    }
    #[test]
    fn strict_headers_and_claims() {
        for header in [
            r#"{"alg":"none","typ":"swavan-license+jwt","kid":"root"}"#,
            r#"{"alg":"EdDSA","typ":"swavan-license+jwt","kid":"root","jku":"https://example.com"}"#,
        ] {
            let token = format!("{}.e30.AA", URL_SAFE_NO_PAD.encode(header));
            assert_eq!(
                verify::<LicenseClaims>(&token, &keys(7), DocumentKind::License).unwrap_err(),
                ProtocolError::InvalidHeader
            );
        }
        let mut value = serde_json::to_value(claims()).unwrap();
        value["unknown"] = true.into();
        let token = sign(&value, &[7; 32], "root", DocumentKind::License).unwrap();
        assert_eq!(
            verify::<LicenseClaims>(&token, &keys(7), DocumentKind::License).unwrap_err(),
            ProtocolError::InvalidClaims
        );
    }
    #[test]
    fn time_boundaries_and_identifiers() {
        let mut c = claims();
        assert!(c.validate(99).is_err());
        assert!(c.validate(100).is_ok());
        assert!(c.validate(199).is_ok());
        assert!(c.validate(200).is_err());
        c.nbf = Some(101);
        assert!(c.validate(100).is_err());
        c.nbf = Some(99);
        assert!(c.validate(100).is_err());
        c.nbf = None;
        c.exp = Some(100);
        assert!(c.validate(100).is_err());
        c.exp = None;
        assert!(c.validate(100).is_ok());
        c.revision = 0;
        assert!(c.validate(100).is_err());
        c.revision = 1;
        c.license_id = "x".repeat(129);
        assert!(c.validate(100).is_err());
        assert_eq!(
            verify::<LicenseClaims>(
                &"x".repeat(MAX_TOKEN_BYTES + 1),
                &keys(7),
                DocumentKind::License
            )
            .unwrap_err(),
            ProtocolError::TooLarge
        );
    }
    #[test]
    fn policy_selectors_and_allowlist() {
        let mut p = PolicyClaims {
            schema_version: 1,
            iss: ISSUER.into(),
            aud: TEST_AUDIENCE.into(),
            organization_id: "org".into(),
            revision: 1,
            iat: 100,
            nbf: None,
            exp: None,
            mode: PolicyMode::Managed,
            required_license_pool: None,
            denied: vec!["reports.*".into()],
            allowed: None,
        };
        p.validate(100).unwrap();
        assert!(p.allows("analytics.compute"));
        assert!(!p.allows("reports.export"));
        p.denied = vec!["reports.**".into()];
        assert_eq!(p.validate(100), Err(ProtocolError::InvalidSelector));
        p.denied.clear();
        p.allowed = Some(vec![]);
        assert!(!p.allows("analytics.compute"));
    }
    #[test]
    fn legacy_binding_is_optional_and_omitted() {
        let value = serde_json::to_value(claims()).unwrap();
        assert!(value.get("device_public_key").is_none());
        let legacy: LicenseClaims = serde_json::from_value(value).unwrap();
        assert!(legacy.device_public_key.is_none());
        legacy.validate(100).unwrap();
        let mut bound = legacy;
        bound.device_public_key = Some(public_key(&[7; 32]).unwrap());
        bound.validate(100).unwrap();
        bound.device_public_key = Some("not-a-key".into());
        assert_eq!(bound.validate(100), Err(ProtocolError::InvalidKey));
    }
    #[test]
    fn activation_proves_device_possession_without_private_material() {
        let seed = [7; 32];
        let signed = sign_activation(&seed, "application", "request-1", 100).unwrap();
        let claims = verify_activation(&signed, 100).unwrap();
        assert_eq!(claims.application_id, "application");
        assert_eq!(claims.request_id, "request-1");
        assert_eq!(claims.device_public_key, public_key(&seed).unwrap());
        let payload = URL_SAFE_NO_PAD
            .decode(signed.split('.').nth(1).unwrap())
            .unwrap();
        assert!(!payload.windows(seed.len()).any(|window| window == seed));
        assert!(!String::from_utf8(payload)
            .unwrap()
            .contains(&STANDARD.encode(seed)));
        assert_eq!(
            verify_activation(&signed, 99),
            Err(ProtocolError::InvalidTime)
        );
        let mut parts: Vec<String> = signed.split('.').map(str::to_string).collect();
        let mut substituted = claims.clone();
        substituted.device_public_key = public_key(&[8; 32]).unwrap();
        parts[1] = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&substituted).unwrap());
        assert_eq!(
            verify_activation(&parts.join("."), 100),
            Err(ProtocolError::InvalidSignature)
        );
        parts[1] = URL_SAFE_NO_PAD.encode(b"{}");
        assert!(verify_activation(&parts.join("."), 100).is_err());
    }
    #[test]
    fn activation_is_strict_and_purpose_bound() {
        let signed = sign_activation(&[7; 32], "application", "request", 100).unwrap();
        let mut claims = verify_activation(&signed, 100).unwrap();
        claims.aud = "bad audience".into();
        let wrong_aud = sign(&claims, &[7; 32], "device", DocumentKind::Activation).unwrap();
        assert_eq!(
            verify_activation(&wrong_aud, 100),
            Err(ProtocolError::InvalidClaims)
        );
        claims.aud = "application".into();
        let wrong_type = sign(&claims, &[7; 32], "device", DocumentKind::License).unwrap();
        assert_eq!(
            verify_activation(&wrong_type, 100),
            Err(ProtocolError::InvalidHeader)
        );
        let wrong_kid = sign(&claims, &[7; 32], "vendor", DocumentKind::Activation).unwrap();
        assert_eq!(
            verify_activation(&wrong_kid, 100),
            Err(ProtocolError::UnknownKey)
        );
        let mut value = serde_json::to_value(&claims).unwrap();
        value["features"] = serde_json::json!(["reports.export"]);
        let unknown = sign(&value, &[7; 32], "device", DocumentKind::Activation).unwrap();
        assert_eq!(
            verify_activation(&unknown, 100),
            Err(ProtocolError::InvalidClaims)
        );
        assert_eq!(
            verify_activation(&"x".repeat(MAX_TOKEN_BYTES + 1), 100),
            Err(ProtocolError::TooLarge)
        );
        assert!(sign_activation(&[7; 32], "", "request", 100).is_err());
        assert!(public_key(&[7; 31]).is_err());
    }
    #[test]
    fn custom_products_share_wire_format_but_require_expected_audience() {
        for audience in ["report-engine", "image-editor"] {
            let mut license = claims();
            license.aud = audience.into();
            license.features = vec!["custom.render".into(), "plugin.execute".into()];
            let token = sign(&license, &[7; 32], "root", DocumentKind::License).unwrap();
            let decoded: LicenseClaims = verify(&token, &keys(7), DocumentKind::License).unwrap();
            decoded.validate_for_audience(audience, 100).unwrap();
            assert_eq!(
                decoded.validate_for_audience("other-application", 100),
                Err(ProtocolError::InvalidClaims)
            );
            let policy = PolicyClaims {
                schema_version: 1,
                iss: ISSUER.into(),
                aud: audience.into(),
                organization_id: "org".into(),
                revision: 1,
                iat: 100,
                nbf: None,
                exp: None,
                mode: PolicyMode::Managed,
                required_license_pool: None,
                denied: vec!["plugin.*".into()],
                allowed: Some(vec!["custom.render".into(), "plugin.execute".into()]),
            };
            policy.validate_for_audience(audience, 100).unwrap();
            assert!(policy.allows("custom.render"));
            assert!(!policy.allows("plugin.execute"));
            assert!(!policy.allows("custom.render.extra"));
            assert!(policy
                .validate_for_audience("other-application", 100)
                .is_err());
            let revocation = RevocationClaims {
                schema_version: 1,
                iss: ISSUER.into(),
                aud: audience.into(),
                revision: 1,
                iat: 100,
                revoked_license_ids: vec!["license-1".into()],
                batch: None,
            };
            revocation.validate_for_audience(audience, 100).unwrap();
            assert!(revocation
                .validate_for_audience("other-application", 100)
                .is_err());
            let activation =
                sign_activation_for_audience(&[8; 32], "application-key", audience, "request", 100)
                    .unwrap();
            let proof = verify_activation(&activation, 100).unwrap();
            proof.validate_for_audience(audience, 100).unwrap();
            assert!(proof
                .validate_for_audience("other-application", 100)
                .is_err());
        }
        let default = verify_activation(
            &sign_activation(&[8; 32], "application-key", "request", 100).unwrap(),
            100,
        )
        .unwrap();
        assert_eq!(default.aud, "application-key");
    }
    #[test]
    fn feature_names_selectors_and_audiences_are_unique_and_bounded() {
        let mut license = claims();
        license.features = vec!["custom.feature".into(); 2];
        assert!(license.validate(100).is_err());
        for invalid in ["", "wild.*", "two words", "custom..feature", ".feature"] {
            license.features = vec![invalid.into()];
            assert!(license.validate(100).is_err());
        }
        license.features = (0..MAX_FEATURES).map(|i| format!("feature.{i}")).collect();
        license.validate(100).unwrap();
        license.features.push("one-more".into());
        assert!(license.validate(100).is_err());
        license.features.clear();
        license.aud = "x".repeat(129);
        assert!(license.validate(100).is_err());
        let mut policy = PolicyClaims {
            schema_version: 1,
            iss: ISSUER.into(),
            aud: TEST_AUDIENCE.into(),
            organization_id: "org".into(),
            revision: 1,
            iat: 100,
            nbf: None,
            exp: None,
            mode: PolicyMode::Managed,
            required_license_pool: None,
            denied: vec![],
            allowed: None,
        };
        for invalid in ["*", "custom*", "custom..*", "custom.**"] {
            policy.denied = vec![invalid.into()];
            assert_eq!(policy.validate(100), Err(ProtocolError::InvalidSelector));
        }
        policy.denied = vec!["custom.*".into(); 2];
        assert_eq!(policy.validate(100), Err(ProtocolError::InvalidSelector));
        policy.denied.clear();
        policy.allowed = Some(vec!["custom.render".into(); 2]);
        assert!(policy.validate(100).is_err());
    }
    #[test]
    fn revocation_pages_preserve_batch_bounds_and_application_context() {
        let mut pages: Vec<_> = (0..2)
            .map(|index| RevocationClaims {
                schema_version: 1,
                iss: ISSUER.into(),
                aud: TEST_AUDIENCE.into(),
                revision: 10 + index as u64,
                iat: 100,
                revoked_license_ids: vec![format!("license-{index}")],
                batch: Some(RevocationBatch {
                    id: "batch-1".into(),
                    index,
                    total: 2,
                }),
            })
            .collect();
        let document = |pages: &[RevocationClaims]| {
            pages
                .iter()
                .map(|page| sign(page, &[7; 32], "root", DocumentKind::Revocation).unwrap())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let signed = document(&pages);
        assert_eq!(
            verify_revocation_bundle_for_audience(&signed, &keys(7), TEST_AUDIENCE, 100)
                .unwrap()
                .0
                .len(),
            2
        );
        assert!(
            verify_revocation_bundle_for_audience(&signed, &keys(7), "image-editor", 100).is_err()
        );
        assert!(verify_revocation_bundle(&document(&pages[..1]), &keys(7), 100).is_err());
        pages[1].aud = "image-editor".into();
        assert!(verify_revocation_bundle(&document(&pages), &keys(7), 100).is_err());
        pages[1].aud = TEST_AUDIENCE.into();
        pages[1].batch.as_mut().unwrap().index = 0;
        assert!(verify_revocation_bundle(&document(&pages), &keys(7), 100).is_err());
    }
}
