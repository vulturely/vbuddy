//! FamBuddy licenses from the Swavan App Platform (SAP). Only paid features need one;
//! voice, captions, the screen, Wi-Fi, updates and everything else work without it.
//!
//! A license is SAP's signed token for the audience `fambuddy`. The hub checks it offline
//! with SAP's pinned FamBuddy public key and works out its state whenever it is asked, so
//! an expired license turns its features off without anyone doing anything.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The SAP audience every FamBuddy license is issued for.
pub const AUDIENCE: &str = "fambuddy";
/// On-device AI.
pub const ON_DEVICE_AI: &str = "fambuddy.on_device_ai";
/// Away-from-home access through the family server relay.
pub const REMOTE_ACCESS: &str = "fambuddy.remote_access";
/// Approval notices to the family server.
pub const SERVER_ALERTS: &str = "fambuddy.server_alerts";
/// Live camera (video) in live talk.
pub const LIVE_CAMERA: &str = "fambuddy.live_camera";

/// A paid feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    OnDeviceAi,
    RemoteAccess,
    ServerAlerts,
    LiveCamera,
}
impl Feature {
    /// Every paid feature, in the order a license lists them.
    pub const ALL: [Self; 4] = [
        Self::OnDeviceAi,
        Self::RemoteAccess,
        Self::ServerAlerts,
        Self::LiveCamera,
    ];
    /// The SAP feature id.
    pub fn id(self) -> &'static str {
        match self {
            Self::OnDeviceAi => ON_DEVICE_AI,
            Self::RemoteAccess => REMOTE_ACCESS,
            Self::ServerAlerts => SERVER_ALERTS,
            Self::LiveCamera => LIVE_CAMERA,
        }
    }
    /// The name parents see.
    pub fn label(self) -> &'static str {
        match self {
            Self::OnDeviceAi => "On-device AI",
            Self::RemoteAccess => "Remote access",
            Self::ServerAlerts => "Server alerts",
            Self::LiveCamera => "Live camera",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenseState {
    #[default]
    Unspecified,
    None,
    Valid,
    Expired,
}
impl LicenseState {
    /// The wire number, matching `LicenseState` in gateway.proto.
    pub fn code(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::None => 1,
            Self::Valid => 2,
            Self::Expired => 3,
        }
    }
}

/// What a device's license allows now. Never carries the token itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct License {
    pub state: LicenseState,
    pub edition: String,
    /// The FamBuddy feature ids it grants; empty unless valid.
    pub features: Vec<String>,
    /// When it ends; `None` for a license without an end, or without a license.
    pub expires_at: Option<DateTime<Utc>>,
    /// Signed by a development Swavan's key, which only local builds trust.
    pub development: bool,
}
impl License {
    /// No license installed (or none this hub can trust).
    pub fn none() -> Self {
        Self {
            state: LicenseState::None,
            ..Self::default()
        }
    }
    /// Whether the license is valid now and grants the feature.
    pub fn allows(&self, feature: Feature) -> bool {
        self.state == LicenseState::Valid && self.features.iter().any(|id| id == feature.id())
    }
}

#[cfg(feature = "application")]
pub use verification::*;

#[cfg(feature = "application")]
mod verification {
    use super::{Feature, License, LicenseState, AUDIENCE};
    use crate::domain::Error;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use chrono::DateTime;
    use serde::Deserialize;
    use std::collections::BTreeMap;
    use swavan_license_protocol::{verify as verify_document, DocumentKind, LicenseClaims};

    /// The Ed25519 public key (standard base64) of the SAP application "FamBuddy"
    /// (audience `fambuddy`), created by the owner in the Swavan App Platform. Only
    /// licenses this key signed are accepted. See docs/licensing.md for rotation.
    pub const SAP_FAMBUDDY_PUBLIC_KEY: &str = "8WNcEYHndhOHtwoiE4ge1bQG9mgo+SM7aYXx6SEoAj4=";

    /// A development SAP's FamBuddy key, compiled in only when a local build sets
    /// `FAMBUDDY_DEV_LICENSE_KEY`. Release builds refuse it (`build.rs`), so a released
    /// hub trusts the pinned key alone. See docs/licensing.md.
    pub const DEVELOPMENT_PUBLIC_KEY: Option<&str> = option_env!("FAMBUDDY_DEV_LICENSE_KEY");

    /// The keys the hub trusts for licenses: SAP's FamBuddy application, and in a local
    /// development build a development SAP's.
    pub struct Authority {
        public_key: String,
        development: Option<String>,
    }
    /// Only the key id is read before verification; it names SAP's application, and the
    /// pinned key alone decides trust.
    #[derive(Deserialize)]
    struct Header {
        kid: String,
    }
    impl Authority {
        /// The pinned SAP FamBuddy application key.
        pub fn sap() -> Self {
            Self::new(SAP_FAMBUDDY_PUBLIC_KEY)
                .with_development(DEVELOPMENT_PUBLIC_KEY.filter(|key| !key.is_empty()))
        }
        /// A base64 Ed25519 public key.
        pub fn new(public_key: &str) -> Self {
            Self {
                public_key: public_key.to_owned(),
                development: None,
            }
        }
        /// Also trusts a development SAP's key; licenses it signed read as development.
        pub fn with_development(mut self, public_key: Option<&str>) -> Self {
            self.development = public_key.map(str::to_owned);
            self
        }
        /// The signed claims, and whether the development key signed them, when a trusted
        /// key signed this token. Licenses bound to one device key or seat are refused:
        /// the hub cannot prove it holds that key.
        fn claims(&self, token: &str) -> Option<(LicenseClaims, bool)> {
            let header = URL_SAFE_NO_PAD.decode(token.split('.').next()?).ok()?;
            let Header { kid } = serde_json::from_slice(&header).ok()?;
            // SAP signs with its application id as the key id. Whatever it says, the
            // signature must verify with a trusted key; the pinned key is tried first.
            let signed = |key: &String, development| {
                let keys = BTreeMap::from([(kid.clone(), key.clone())]);
                verify_document::<LicenseClaims>(token, &keys, DocumentKind::License)
                    .ok()
                    .map(|claims| (claims, development))
            };
            let (claims, development) = signed(&self.public_key, false)
                .or_else(|| self.development.as_ref().and_then(|key| signed(key, true)))?;
            (claims.device_public_key.is_none() && claims.seat.is_none())
                .then_some((claims, development))
        }
    }

    /// Checks a license before it is installed: SAP's FamBuddy key, the `fambuddy`
    /// audience and not expired. Anything else is refused and never stored.
    pub fn verify(token: &str, authority: &Authority, now: i64) -> Result<License, Error> {
        let (claims, development) = authority.claims(token).ok_or(Error::InvalidLicense)?;
        if claims.validate_for_audience(AUDIENCE, now).is_ok() {
            return Ok(view(&claims, LicenseState::Valid, development));
        }
        Err(if expired(&claims, now) {
            Error::ExpiredLicense
        } else {
            Error::InvalidLicense
        })
    }

    /// What a stored license allows at `now`. An empty token is no license; one this hub
    /// cannot verify (for example after a key change) counts as none.
    pub fn status(token: &str, authority: &Authority, now: i64) -> License {
        if token.is_empty() {
            return License::none();
        }
        let Some((claims, development)) = authority.claims(token) else {
            return License::none();
        };
        if claims.validate_for_audience(AUDIENCE, now).is_ok() {
            view(&claims, LicenseState::Valid, development)
        } else if expired(&claims, now) {
            view(&claims, LicenseState::Expired, development)
        } else {
            License::none()
        }
    }

    /// Ended by `now`, and otherwise a good FamBuddy license just before it ended.
    fn expired(claims: &LicenseClaims, now: i64) -> bool {
        claims.exp.is_some_and(|end| {
            end <= now && claims.validate_for_audience(AUDIENCE, end - 1).is_ok()
        })
    }

    fn view(claims: &LicenseClaims, state: LicenseState, development: bool) -> License {
        License {
            state,
            edition: claims.edition.clone(),
            features: match state {
                LicenseState::Valid => Feature::ALL
                    .iter()
                    .map(|feature| feature.id())
                    .filter(|id| claims.features.iter().any(|granted| granted == id))
                    .map(str::to_owned)
                    .collect(),
                _ => Vec::new(),
            },
            expires_at: claims.exp.and_then(|end| DateTime::from_timestamp(end, 0)),
            development,
        }
    }
}

/// Licenses signed with a test key, for tests only.
#[cfg(all(test, feature = "application"))]
pub(crate) mod testing {
    use super::{Authority, AUDIENCE};
    use swavan_license_protocol::{sign, DocumentKind, LicenseClaims};

    pub const APPLICATION: &str = "5f0c6f0e-test-fambuddy";
    const SEED: [u8; 32] = [7; 32];

    pub fn authority() -> Authority {
        Authority::new(&swavan_license_protocol::public_key(&SEED).unwrap())
    }
    /// Claims for the FamBuddy audience, issued an hour ago.
    pub fn claims(features: &[&str], exp: Option<i64>) -> LicenseClaims {
        let now = chrono::Utc::now().timestamp();
        LicenseClaims {
            schema_version: 1,
            iss: swavan_license_protocol::ISSUER.into(),
            aud: AUDIENCE.into(),
            license_id: "license-1".into(),
            organization_id: "family-1".into(),
            edition: "family".into(),
            features: features.iter().map(|id| (*id).to_owned()).collect(),
            iat: now - 3600,
            nbf: None,
            exp,
            revision: 1,
            policy_key: None,
            device_public_key: None,
            seat: None,
        }
    }
    pub fn signed(claims: &LicenseClaims) -> String {
        sign(claims, &SEED, APPLICATION, DocumentKind::License).unwrap()
    }
    /// A license granting these features that ends in a day.
    pub fn token(features: &[&str]) -> String {
        signed(&claims(
            features,
            Some(chrono::Utc::now().timestamp() + 86_400),
        ))
    }
}

#[cfg(all(test, feature = "application"))]
mod tests {
    use super::{testing::*, *};
    use crate::domain::Error;
    use swavan_license_protocol::{sign, DocumentKind};

    fn now() -> i64 {
        chrono::Utc::now().timestamp()
    }

    #[test]
    fn feature_ids_and_labels_are_fixed() {
        let ids: Vec<_> = Feature::ALL.iter().map(|feature| feature.id()).collect();
        assert_eq!(
            ids,
            [
                "fambuddy.on_device_ai",
                "fambuddy.remote_access",
                "fambuddy.server_alerts",
                "fambuddy.live_camera"
            ]
        );
        let labels: Vec<_> = Feature::ALL.iter().map(|feature| feature.label()).collect();
        assert_eq!(
            labels,
            [
                "On-device AI",
                "Remote access",
                "Server alerts",
                "Live camera"
            ]
        );
        assert_eq!(
            [
                LicenseState::Unspecified,
                LicenseState::None,
                LicenseState::Valid,
                LicenseState::Expired
            ]
            .map(LicenseState::code),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn a_valid_license_lists_only_known_features_and_allows_them() {
        let token = token(&[LIVE_CAMERA, "fambuddy.future", REMOTE_ACCESS]);
        let license = verify(&token, &authority(), now()).unwrap();
        assert_eq!(license.state, LicenseState::Valid);
        assert_eq!(license.edition, "family");
        assert_eq!(license.features, [REMOTE_ACCESS, LIVE_CAMERA]);
        assert!(license.expires_at.is_some());
        assert!(license.allows(Feature::LiveCamera));
        assert!(license.allows(Feature::RemoteAccess));
        assert!(!license.allows(Feature::ServerAlerts));
        assert!(!license.allows(Feature::OnDeviceAi));
        assert_eq!(status(&token, &authority(), now()), license);
    }

    #[test]
    fn a_license_without_an_end_stays_valid() {
        let token = signed(&claims(&[ON_DEVICE_AI], None));
        let license = status(&token, &authority(), now() + 10 * 365 * 86_400);
        assert_eq!(license.state, LicenseState::Valid);
        assert_eq!(license.expires_at, None);
        assert!(license.allows(Feature::OnDeviceAi));
    }

    #[test]
    fn expiry_turns_every_feature_off_without_action() {
        let end = now() + 60;
        let token = signed(&claims(&[LIVE_CAMERA], Some(end)));
        assert!(status(&token, &authority(), now()).allows(Feature::LiveCamera));
        let expired = status(&token, &authority(), end);
        assert_eq!(expired.state, LicenseState::Expired);
        assert_eq!(expired.edition, "family");
        assert!(expired.features.is_empty());
        assert_eq!(expired.expires_at, DateTime::from_timestamp(end, 0));
        assert!(!expired.allows(Feature::LiveCamera));
        assert!(matches!(
            verify(&token, &authority(), end),
            Err(Error::ExpiredLicense)
        ));
    }

    #[test]
    fn no_token_or_an_untrusted_token_is_no_license() {
        // A token whose header is not readable is no license either.
        assert_eq!(status("%%%.e30.sig", &authority(), now()), License::none());
        assert_eq!(status("", &authority(), now()), License::none());
        assert!(!License::none().allows(Feature::LiveCamera));
        assert_eq!(License::default().state, LicenseState::Unspecified);
        let other = sign(
            &claims(&[LIVE_CAMERA], None),
            &[8; 32],
            APPLICATION,
            DocumentKind::License,
        )
        .unwrap();
        assert_eq!(status(&other, &authority(), now()), License::none());
        assert!(matches!(
            verify(&other, &authority(), now()),
            Err(Error::InvalidLicense)
        ));
        assert!(matches!(
            verify("not-a-license", &authority(), now()),
            Err(Error::InvalidLicense)
        ));
    }

    #[test]
    fn only_the_pinned_sap_key_is_trusted() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        assert_eq!(STANDARD.decode(SAP_FAMBUDDY_PUBLIC_KEY).unwrap().len(), 32);
        // A license signed with any other key, here the test key, is refused.
        let token = token(&[LIVE_CAMERA]);
        assert!(matches!(
            verify(&token, &Authority::sap(), now()),
            Err(Error::InvalidLicense)
        ));
        assert_eq!(status(&token, &Authority::sap(), now()), License::none());
        // Tests and release builds trust no development key (an empty one counts as none).
        assert_eq!(DEVELOPMENT_PUBLIC_KEY.filter(|key| !key.is_empty()), None);
    }

    #[test]
    fn a_development_key_is_trusted_only_when_given_and_its_licenses_say_so() {
        let developer = [8; 32];
        let dev_token = sign(
            &claims(&[ON_DEVICE_AI], None),
            &developer,
            APPLICATION,
            DocumentKind::License,
        )
        .unwrap();
        let dev_key = swavan_license_protocol::public_key(&developer).unwrap();
        let trusted = authority().with_development(Some(&dev_key));
        let license = verify(&dev_token, &trusted, now()).unwrap();
        assert!(license.development && license.allows(Feature::OnDeviceAi));
        assert!(status(&dev_token, &trusted, now()).development);
        // The pinned key is tried first, and its licenses are never development ones.
        assert!(
            !verify(&token(&[ON_DEVICE_AI]), &trusted, now())
                .unwrap()
                .development
        );
        // Without a development key the same token is no license.
        let pinned_only = authority().with_development(None);
        assert_eq!(status(&dev_token, &pinned_only, now()), License::none());
        assert!(matches!(
            verify(&dev_token, &pinned_only, now()),
            Err(Error::InvalidLicense)
        ));
    }

    #[test]
    fn other_audiences_kinds_and_bound_licenses_are_refused() {
        let mut wrong_audience = claims(&[LIVE_CAMERA], None);
        wrong_audience.aud = "report-engine".into();
        let mut bound = claims(&[LIVE_CAMERA], None);
        bound.device_public_key = Some(swavan_license_protocol::public_key(&[9; 32]).unwrap());
        let policy = sign(
            &claims(&[LIVE_CAMERA], None),
            &[7; 32],
            APPLICATION,
            DocumentKind::Policy,
        )
        .unwrap();
        for token in [signed(&wrong_audience), signed(&bound), policy] {
            assert!(matches!(
                verify(&token, &authority(), now()),
                Err(Error::InvalidLicense)
            ));
            assert_eq!(status(&token, &authority(), now()), License::none());
        }
        // Expired and for another application is still simply invalid.
        let end = now() - 10;
        let mut expired_elsewhere = claims(&[LIVE_CAMERA], Some(end));
        expired_elsewhere.aud = "report-engine".into();
        let token = signed(&expired_elsewhere);
        assert!(matches!(
            verify(&token, &authority(), now()),
            Err(Error::InvalidLicense)
        ));
        assert_eq!(status(&token, &authority(), now()), License::none());
    }

    #[test]
    fn a_license_not_yet_in_force_counts_as_none() {
        let mut later = claims(&[LIVE_CAMERA], None);
        later.nbf = Some(now() + 3600);
        later.iat = now();
        let token = signed(&later);
        assert!(matches!(
            verify(&token, &authority(), now()),
            Err(Error::InvalidLicense)
        ));
        assert_eq!(status(&token, &authority(), now()), License::none());
    }
}
