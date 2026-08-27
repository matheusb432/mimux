#[cfg(feature = "grpc")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proto = "proto/mimux/v1/mimux.proto";
    tonic_prost_build::configure()
        .build_transport(false)
        .bytes(".mimux.v1.TerminalInput.data")
        .bytes(".mimux.v1.TerminalOutput.data")
        .file_descriptor_set_path(std::env::var("OUT_DIR")? + "/mimux_descriptor.bin")
        .compile_protos(&[proto], &["proto"])?;

    println!("cargo:rerun-if-changed={proto}");
    Ok(())
}

#[cfg(not(feature = "grpc"))]
fn main() {}
