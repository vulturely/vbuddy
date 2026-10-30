fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = "../../contracts/vulture-server";
    let schema = format!("{root}/vulture/server/v1/robot.proto");
    std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    tonic_build::configure()
        .build_server(false)
        .compile_protos(&[&schema], &[root])?;
    println!("cargo:rerun-if-changed={schema}");
    Ok(())
}
