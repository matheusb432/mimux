use std::hash::{DefaultHasher, Hash, Hasher};

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=migrations");
    let mut files = std::fs::read_dir("migrations")?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.sort_unstable();
    let mut fingerprint = DefaultHasher::new();
    for path in files {
        if path.extension().is_some_and(|extension| extension == "sql") {
            path.hash(&mut fingerprint);
            std::fs::read(path)?.hash(&mut fingerprint);
        }
    }
    println!(
        "cargo:rustc-env=MIMUX_MIGRATION_INPUT_FINGERPRINT={:016x}",
        fingerprint.finish()
    );
    Ok(())
}
