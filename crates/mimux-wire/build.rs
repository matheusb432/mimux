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
    write_contract_fingerprint(&protos)?;
    tonic_prost_build::configure()
        .build_transport(false)
        .bytes(".mimux.v1.TerminalInput.data")
        .bytes(".mimux.v1.TerminalOutput.data")
        .file_descriptor_set_path(std::env::var("OUT_DIR")? + "/mimux_descriptor.bin")
        .compile_protos(&protos, &[std::path::PathBuf::from("proto")])?;

    println!("cargo:rerun-if-changed={proto_directory}");
    Ok(())
}

/// Writes an FNV-1a hash of the protobuf definitions. It must not depend on the Rust or protoc
/// version, because separately built computers compare it.
#[cfg(feature = "grpc")]
fn write_contract_fingerprint(protos: &[std::path::PathBuf]) -> std::io::Result<()> {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS;
    for proto in protos {
        let name = proto
            .file_name()
            .map(std::ffi::OsStr::as_encoded_bytes)
            .unwrap_or_default();
        let source = std::fs::read(proto)?;
        for byte in name
            .iter()
            .chain(&[0])
            .chain(source.iter().filter(|byte| **byte != b'\r'))
        {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME);
        }
    }
    let out_directory = std::env::var("OUT_DIR").map_err(std::io::Error::other)?;
    std::fs::write(
        std::path::Path::new(&out_directory).join("wire_contract.rs"),
        format!("\"{hash:016x}\""),
    )
}

#[cfg(not(feature = "grpc"))]
fn main() {}
