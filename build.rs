fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto/management_interface.proto");
    tonic_prost_build::configure()
        .build_server(false)
        .compile_protos(&["proto/management_interface.proto"], &["proto"])?;
    Ok(())
}
