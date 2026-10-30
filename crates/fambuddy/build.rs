fn main() -> Result<(), Box<dyn std::error::Error>> {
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
