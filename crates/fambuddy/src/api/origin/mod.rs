//! Only explicitly configured Vulture origins can read the private device API.
use axum::{
    http::{header, HeaderValue, Method},
    Router,
};
use tower_http::cors::CorsLayer;

pub fn app_origins(router: Router, configured: &str) -> Result<Router, Box<dyn std::error::Error>> {
    let origins = configured
        .split(',')
        .filter(|value| !value.is_empty())
        .map(|value| {
            let value = value.trim();
            let uri: axum::http::Uri = value.parse()?;
            if uri.scheme_str() != Some("https")
                || uri.authority().is_none()
                || uri
                    .path_and_query()
                    .is_some_and(|path| path.as_str() != "/")
                || value.contains('@')
            {
                return Err("Configure exact HTTPS Vulture origins".into());
            }
            Ok(HeaderValue::from_str(value.trim_end_matches('/'))?)
        })
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    if origins.is_empty() {
        return Err("Configure at least one exact HTTPS Vulture origin".into());
    }
    Ok(router.layer(
        CorsLayer::new()
            .allow_origin(origins)
            .allow_methods([Method::POST, Method::OPTIONS])
            .allow_headers([
                header::AUTHORIZATION,
                header::CONTENT_TYPE,
                header::HeaderName::from_static("x-grpc-web"),
                header::HeaderName::from_static("x-user-agent"),
                header::HeaderName::from_static("grpc-timeout"),
            ])
            .expose_headers([
                header::HeaderName::from_static("grpc-status"),
                header::HeaderName::from_static("grpc-message"),
            ])
            .allow_private_network(true),
    ))
}

#[cfg(test)]
mod tests;
