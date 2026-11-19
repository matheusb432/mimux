use std::hash::{DefaultHasher, Hash, Hasher};

const CATALOG_DIRECTORIES: [&str; 3] = ["migrations", "migrations_git", "migrations_tasks"];

fn main() -> std::io::Result<()> {
    let mut files = Vec::new();
    for directory in CATALOG_DIRECTORIES {
        println!("cargo:rerun-if-changed={directory}");
        for entry in std::fs::read_dir(directory)? {
            files.push(entry?.path());
        }
    }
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
