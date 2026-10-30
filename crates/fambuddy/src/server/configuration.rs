//! Composition root: construct repository adapters and inject them into services.
use crate::{
    application::{configuration::ConfigurationService, Hub},
    providers::{HttpProvider, LocalHttpAi},
    storage::{configuration::FileConfigurationRepository, Store},
};
use std::{path::Path, sync::Arc};

pub(super) fn hub() -> Result<Hub, Box<dyn std::error::Error>> {
    let configuration = ConfigurationService(FileConfigurationRepository);
    let key =
        configuration.database_key(Path::new(&std::env::var("FAMBUDDY_DATABASE_KEY_FILE")?))?;
    let repository = Store::open(Path::new(&std::env::var("FAMBUDDY_DATABASE")?), &key)?;
    let hub = Hub::new(repository, Arc::new(HttpProvider));
    // The installer sets this only where the hardware allows on-device AI and its
    // service is installed (docs/local-ai.md).
    Ok(match std::env::var("FAMBUDDY_LOCAL_AI") {
        Ok(address) if !address.is_empty() => {
            hub.with_local_ai(Arc::new(LocalHttpAi::new(&address)?))
        }
        _ => hub,
    })
}
pub(super) fn tls_identity() -> Result<(Vec<u8>, Vec<u8>), Box<dyn std::error::Error>> {
    ConfigurationService(FileConfigurationRepository).tls_identity(
        Path::new(&std::env::var("FAMBUDDY_TLS_CERT")?),
        Path::new(&std::env::var("FAMBUDDY_TLS_KEY")?),
    )
}
