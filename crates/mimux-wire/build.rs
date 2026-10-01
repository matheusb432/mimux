#[cfg(feature = "grpc")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proto_directory = "proto/mimux/v1";
    let mut protos = std::fs::read_dir(proto_directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    protos.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "proto")
    });
    protos.sort();
    tonic_prost_build::configure()
        .build_transport(false)
        .bytes(".mimux.v1.TerminalInput.data")
        .bytes(".mimux.v1.TerminalOutput.data")
        .file_descriptor_set_path(std::env::var("OUT_DIR")? + "/mimux_descriptor.bin")
        .compile_protos(&protos, &[std::path::PathBuf::from("proto")])?;

    println!("cargo:rerun-if-changed={proto_directory}");
    Ok(())
}

#[cfg(not(feature = "grpc"))]
fn main() {}
