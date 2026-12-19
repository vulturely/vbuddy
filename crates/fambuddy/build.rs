fn main() -> Result<(), Box<dyn std::error::Error>> {
    development_license_key()?;
    #[cfg(feature = "grpc")]
    {
        let schema = "proto/vulture/fambuddy/v1/gateway.proto";
        std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
        tonic_build::configure().compile_protos(&[schema], &["proto"])?;
        println!("cargo:rerun-if-changed={schema}");
        #[cfg(feature = "remote-relay")]
        {
            let schemas = [
                "../../contracts/vulture-server/vulture/server/v1/fambuddy_relay.proto",
                "../../contracts/vulture-server/vulture/server/v1/fambuddy_registry.proto",
            ];
            tonic_build::configure()
                .build_server(false)
                .compile_protos(&schemas, &["../../contracts/vulture-server"])?;
            for schema in schemas {
                println!("cargo:rerun-if-changed={schema}");
            }
        }
    }
    Ok(())
}

/// A development SAP key (`FAMBUDDY_DEV_LICENSE_KEY`) is for local builds only: it must
/// look like a base64 Ed25519 public key, and a release build (`FAMBUDDY_RELEASE_VERSION`
/// set) refuses it, so no released hub ever trusts it. See docs/licensing.md.
fn development_license_key() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=FAMBUDDY_DEV_LICENSE_KEY");
    println!("cargo:rerun-if-env-changed=FAMBUDDY_RELEASE_VERSION");
    let key = std::env::var("FAMBUDDY_DEV_LICENSE_KEY").unwrap_or_default();
    if key.is_empty() {
        return Ok(());
    }
    if !std::env::var("FAMBUDDY_RELEASE_VERSION")
        .unwrap_or_default()
        .is_empty()
    {
        return Err("FAMBUDDY_DEV_LICENSE_KEY is for local builds; a release refuses it".into());
    }
    let base64 = |b: u8| b.is_ascii_alphanumeric() || b == b'+' || b == b'/';
    let bytes = key.as_bytes();
    if bytes.len() != 44 || !bytes[..43].iter().copied().all(base64) || bytes[43] != b'=' {
        return Err("FAMBUDDY_DEV_LICENSE_KEY must be a base64 Ed25519 public key".into());
    }
    Ok(())
}
