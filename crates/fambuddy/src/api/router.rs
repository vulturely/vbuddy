//! gRPC/gRPC-Web service routing plus static dashboard assets. No JSON API routes.
use super::handlers::service::GatewayService;
use crate::{
    application::Hub, grpc::fam_buddy_gateway_service_server::FamBuddyGatewayServiceServer,
};
use axum::{
    body::Body,
    http::{header, Request},
    Router,
};
use std::path::Path;
use tower::{service_fn, ServiceExt};

pub fn router(hub: Hub, web_dir: Option<&Path>) -> Router {
    let service = FamBuddyGatewayServiceServer::new(GatewayService(hub))
        .max_decoding_message_size(16384)
        .max_encoding_message_size(262144);
    let routes = tonic::service::Routes::new(tonic_web::enable(service)).into_axum_router();
    let mut router = Router::new()
        .nest("/rpc", routes.clone())
        .merge(routes.clone());
    if let Some(path) = web_dir {
        let files = tower_http::services::ServeDir::new(path).fallback(
            tower_http::services::ServeFile::new(path.join("index.html")),
        );
        router = router
            .nest_service(
                "/_app",
                tower_http::services::ServeDir::new(path.join("_app")),
            )
            .fallback_service(service_fn(move |request: Request<Body>| {
                let routes = routes.clone();
                let files = files.clone();
                async move {
                    if request
                        .headers()
                        .get("content-type")
                        .is_some_and(|value| value.as_bytes().starts_with(b"application/grpc"))
                    {
                        routes.oneshot(request).await
                    } else {
                        files
                            .oneshot(request)
                            .await
                            .map(|response| response.map(Body::new))
                    }
                }
            }));
    }
    router = router.layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static(concat!(
            "default-src 'self'; connect-src 'self'; ",
            "script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; ",
            "worker-src 'self' blob:; img-src 'self' data:; media-src 'self' blob:; ",
            "frame-ancestors 'none'; form-action 'none'; base-uri 'self'"
        )),
    ));
    router.layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    ))
}
