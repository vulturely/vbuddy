pub mod proto {
    // Generated tonic APIs require the framework-owned Status type by value.
    #[allow(clippy::result_large_err)]
    pub mod v1 {
        tonic::include_proto!("vulture.server.v1");
    }
}
pub mod application;
pub mod cli;
pub mod domain;
pub mod storage;
// Preserve the original public entry points using reexports, not duplicate implementations.
pub use domain::simulator;
pub mod repository {
    pub use crate::application::ports::credentials::{CredentialRepository, Error};
    pub use crate::domain::credentials::DeviceCredential;
    pub use crate::storage::file_credentials::FileCredentialRepository;
}
pub mod service {
    pub use crate::application::{
        DeviceSession, Event, ParentCommand, ParentResult, SimulatorService,
    };
}
