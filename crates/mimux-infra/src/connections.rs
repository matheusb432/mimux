use std::{
    fs,
    io::{Read as _, Write as _},
    path::Path,
};

use anyhow::Context as _;
use mimux_models::connections::{ConnectionCredential, PairingCredential};
use sha2::{Digest as _, Sha256};

pub const HOST_CREDENTIAL_FILE: &str = "host-credential";

pub fn generate_credential() -> anyhow::Result<ConnectionCredential> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).context("generating connection credentials")?;
    Ok(ConnectionCredential::from_bytes(bytes))
}

pub fn generate_pairing_credential() -> anyhow::Result<PairingCredential> {
    for _ in 0..16 {
        let mut bytes = [0; 4];
        getrandom::fill(&mut bytes).context("generating a pairing code")?;
        let value = u32::from_le_bytes(bytes);
        if value < 4_294_000_000 {
            return PairingCredential::parse(format!("{:06}", value % 1_000_000))
                .context("encoding a pairing code");
        }
    }
    anyhow::bail!("Pairing code generation exhausted its randomness attempts")
}

#[must_use]
pub fn pairing_credential_hash(credential: &PairingCredential) -> [u8; 32] {
    Sha256::digest(credential.expose().as_bytes()).into()
}

#[must_use]
pub fn credential_hash(credential: &ConnectionCredential) -> [u8; 32] {
    Sha256::digest(credential.expose().as_bytes()).into()
}

pub fn read_host_credential(directory: &Path) -> anyhow::Result<ConnectionCredential> {
    let mut value = String::new();
    let file = fs::File::open(directory.join(HOST_CREDENTIAL_FILE))
        .context("opening the host credential; start Mimux first")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        anyhow::ensure!(
            file.metadata()?.permissions().mode().trailing_zeros() >= 6,
            "the host credential must be readable only by its owner; set its permissions to 600"
        );
    }
    file.take(65)
        .read_to_string(&mut value)
        .context("reading the host credential")?;
    ConnectionCredential::parse(value).context("reading a valid host credential")
}

pub fn host_credential(directory: &Path) -> anyhow::Result<ConnectionCredential> {
    fs::create_dir_all(directory).context("creating the connection state directory")?;
    let path = directory.join(HOST_CREDENTIAL_FILE);
    if path.exists() {
        return read_host_credential(directory);
    }
    let credential = generate_credential()?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)
        .context("creating the private host credential")?;
    temporary
        .write_all(credential.expose().as_bytes())
        .context("writing the host credential")?;
    temporary
        .as_file()
        .sync_all()
        .context("syncing the host credential")?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(credential),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            read_host_credential(directory)
        }
        Err(error) => Err(error.error).context("saving the host credential"),
    }
}

pub mod lan_addresses;
pub mod tailscale;
