//! Generates Rust bindings from `contracts/proto` into `OUT_DIR`.
//! Generated code is never committed (REQ-REPO-001): regeneration is always clean.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proto_root = std::path::Path::new("../../../contracts/proto");
    let files = [
        proto_root.join("jarvis/v1/common.proto"),
        proto_root.join("jarvis/v1/health.proto"),
        proto_root.join("jarvis/v1/core.proto"),
    ];
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
    }
    tonic_prost_build::configure()
        .build_server(true)
        .build_client(true)
        .compile_protos(&files, &[proto_root.to_path_buf()])?;
    Ok(())
}
