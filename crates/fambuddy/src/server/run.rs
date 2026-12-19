use crate::{api, application::Hub};
pub(super) async fn serve(hub: Hub) -> Result<(), Box<dyn std::error::Error>> {
    let hub = hub.with_media_urls(
        std::env::var("FAMBUDDY_TURN_URLS")
            .unwrap_or_default()
            .split(',')
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect(),
    );
    #[cfg(feature = "remote-relay")]
    let hub = if let Ok(origin) = std::env::var("FAMBUDDY_RELAY_ORIGIN") {
        hub.with_relay(origin)?
            .with_approval_notifier(std::sync::Arc::new(
                crate::relay::approvals::RegistryNotifier,
            ))
    } else {
        hub
    };
    #[cfg(feature = "remote-relay")]
    let _relay = crate::relay::start(hub.clone());
    #[cfg(feature = "remote-relay")]
    let _onboarding = std::env::var("FAMBUDDY_RELAY_ORIGIN")
        .ok()
        .map(|origin| crate::relay::start_onboarding(hub.clone(), origin));
    // Whether the on-device AI answers, for routing and parents' settings.
    let health = hub.clone();
    tokio::spawn(async move {
        loop {
            health.check_local_ai().await;
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        }
    });
    let retention = hub.clone();
    tokio::spawn(async move {
        loop {
            let _ = retention.retain().await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    });
    let origins = std::env::var("FAMBUDDY_APP_ORIGINS")?;
    let (cert, key) = super::configuration::tls_identity()?;
    // Read before the hub is handed over, so the fingerprint it offers a parent is the
    // one this transport is about to serve.
    let router = api::app_origins(api::router(hub.with_certificate(&cert), None), &origins)?;
    let tls = tonic::transport::ServerTlsConfig::new()
        .identity(tonic::transport::Identity::from_pem(cert, key));
    tonic::transport::Server::builder()
        // Pings find parent apps that vanished without closing their streams
        // (sleep, Wi-Fi change) and keep idle home-network connections open.
        .http2_keepalive_interval(Some(std::time::Duration::from_secs(20)))
        .http2_keepalive_timeout(Some(std::time::Duration::from_secs(10)))
        .accept_http1(true)
        .tls_config(tls)?
        .add_routes(router.into())
        .serve_with_shutdown(
            std::env::var("FAMBUDDY_LISTEN")
                .unwrap_or_else(|_| "0.0.0.0:5443".into())
                .parse()?,
            async {
                let _ = tokio::signal::ctrl_c().await;
            },
        )
        .await?;

    Ok(())
}
