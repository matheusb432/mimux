fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut protos = std::fs::read_dir("proto/pwf/v1")?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    protos.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "proto")
    });
    protos.sort();
    tonic_prost_build::configure()
        .build_transport(false)
        .codec_path("crate::codec::PresizedProstCodec")
        .file_descriptor_set_path(std::env::var("OUT_DIR")? + "/pwf_descriptor.bin")
        .compile_protos(&protos, &[std::path::PathBuf::from("proto")])?;
    println!("cargo:rerun-if-changed=proto");
    Ok(())
}
