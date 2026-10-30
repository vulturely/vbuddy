use super::*;
use axum::{body::Body, http::Request};
use tower::ServiceExt;

#[tokio::test]
async fn private_api_preflight_only_trusts_exact_configured_origins() {
    let app = app_origins(Router::new(), "https://vulture.example").unwrap();
    for (origin, allowed) in [
        ("https://vulture.example", true),
        ("https://vulture.example.attacker.test", false),
        ("http://vulture.example", false),
        ("null", false),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/")
                    .header(header::ORIGIN, origin)
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header("access-control-request-private-network", "true")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_some_and(|value| value == origin),
            allowed
        );
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
    }
    for invalid in [
        "",
        "*",
        "http://vulture.example",
        "https://user@vulture.example",
        "https://vulture.example/path",
    ] {
        assert!(app_origins(Router::new(), invalid).is_err());
    }
}
