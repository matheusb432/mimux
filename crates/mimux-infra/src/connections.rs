use std::{
    fs,
    io::{Read as _, Write as _},
    path::Path,
};

use anyhow::Context as _;
use base64::Engine as _;
use hmac::{KeyInit as _, Mac as _};
use mimux_models::{
    connections::{
        ConnectionCredential, HostCredentialFile, PairedDeviceId, PairingCredential,
        device_lock::{DevicePasscode, UnlockToken},
    },
    workspace::PairedDevicePasscodeSecretsValue,
};
use sha2::{Digest as _, Sha256};

/// How long an unlock token unlocks its device.
pub const UNLOCK_TOKEN_LIFETIME: jiff::SignedDuration = jiff::SignedDuration::from_hours(12);

/// Argon2id's cost for passcodes: OWASP's 19 MiB, two passes, one lane. Stored hashes depend on
/// these values, so changing them needs a migration of the stored passcodes.
const PASSCODE_ARGON2_MEMORY_KIB: u32 = 19 * 1024;
const PASSCODE_ARGON2_PASSES: u32 = 2;
const PASSCODE_ARGON2_LANES: u32 = 1;

/// An unlock token's signed bytes: the device's ID, when it expires in Unix seconds, and a nonce.
const UNLOCK_TOKEN_SIGNED_BYTES: usize = 16 + 8 + 16;
const UNLOCK_TOKEN_BYTES: usize = UNLOCK_TOKEN_SIGNED_BYTES + 32;

type UnlockTokenMac = hmac::Hmac<Sha256>;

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

/// Hashes `passcode` with a fresh salt and makes a fresh unlock key, which retires the tokens of
/// any earlier key. Argon2 takes tens of milliseconds of CPU, so asynchronous callers run it off
/// their workers.
pub fn device_passcode_secrets(
    passcode: &DevicePasscode,
) -> anyhow::Result<PairedDevicePasscodeSecretsValue> {
    let mut passcode_salt = [0; 16];
    getrandom::fill(&mut passcode_salt).context("generating a passcode salt")?;
    let mut unlock_key = [0; 32];
    getrandom::fill(&mut unlock_key).context("generating an unlock key")?;
    Ok(PairedDevicePasscodeSecretsValue {
        passcode_hash: passcode_hash(passcode, &passcode_salt)?,
        passcode_salt,
        unlock_key,
    })
}

/// Whether `passcode` is the one `secrets` were made from; as costly as
/// [`device_passcode_secrets`].
pub fn device_passcode_matches(
    passcode: &DevicePasscode,
    secrets: &PairedDevicePasscodeSecretsValue,
) -> anyhow::Result<bool> {
    let hash = passcode_hash(passcode, &secrets.passcode_salt)?;
    Ok(hash
        .iter()
        .zip(secrets.passcode_hash)
        .fold(0, |difference, (left, right)| difference | (left ^ right))
        == 0)
}

fn passcode_hash(passcode: &DevicePasscode, salt: &[u8; 16]) -> anyhow::Result<[u8; 32]> {
    let params = argon2::Params::new(
        PASSCODE_ARGON2_MEMORY_KIB,
        PASSCODE_ARGON2_PASSES,
        PASSCODE_ARGON2_LANES,
        Some(32),
    )
    .map_err(|error| anyhow::anyhow!("configuring Argon2: {error}"))?;
    let mut hash = [0; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(passcode.expose().as_bytes(), salt, &mut hash)
        .map_err(|error| anyhow::anyhow!("hashing a passcode: {error}"))?;
    Ok(hash)
}

/// A token that unlocks `device` until `expires_at`, signed with the device's `unlock_key`:
/// URL-safe base64 of the device's ID, the expiry in big-endian Unix seconds, a random nonce, and
/// their HMAC-SHA256.
pub fn issue_unlock_token(
    device: &PairedDeviceId,
    unlock_key: &[u8; 32],
    expires_at: jiff::Timestamp,
) -> anyhow::Result<UnlockToken> {
    let mut bytes = Vec::with_capacity(UNLOCK_TOKEN_BYTES);
    bytes.extend(device_id_bytes(device)?);
    let expires_at =
        u64::try_from(expires_at.as_second()).context("an unlock token expires before 1970")?;
    bytes.extend(expires_at.to_be_bytes());
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).context("generating an unlock token's nonce")?;
    bytes.extend(nonce);
    let signature = unlock_token_mac(unlock_key)?
        .chain_update(&bytes)
        .finalize();
    bytes.extend(signature.into_bytes());
    UnlockToken::parse(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
        .context("encoding an unlock token")
}

/// When `token` stops unlocking `device`, if `unlock_key` signed it for `device` and it has not
/// expired at `now`.
#[must_use]
pub fn verify_unlock_token(
    token: &UnlockToken,
    device: &PairedDeviceId,
    unlock_key: &[u8; 32],
    now: jiff::Timestamp,
) -> Option<jiff::Timestamp> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(token.expose())
        .ok()?;
    if bytes.len() != UNLOCK_TOKEN_BYTES {
        return None;
    }
    let (signed, signature) = bytes.split_at(UNLOCK_TOKEN_SIGNED_BYTES);
    unlock_token_mac(unlock_key)
        .ok()?
        .chain_update(signed)
        .verify_slice(signature)
        .ok()?;
    let (device_bytes, rest) = signed.split_at(16);
    if device_id_bytes(device).ok()?.as_slice() != device_bytes {
        return None;
    }
    let expires_at = u64::from_be_bytes(rest[..8].try_into().ok()?);
    let expires_at = jiff::Timestamp::from_second(i64::try_from(expires_at).ok()?).ok()?;
    (now < expires_at).then_some(expires_at)
}

fn unlock_token_mac(unlock_key: &[u8; 32]) -> anyhow::Result<UnlockTokenMac> {
    UnlockTokenMac::new_from_slice(unlock_key).context("keying an unlock token's signature")
}

fn device_id_bytes(device: &PairedDeviceId) -> anyhow::Result<[u8; 16]> {
    let text = device.as_str().as_bytes();
    let mut bytes = [0; 16];
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, pair) in bytes.iter_mut().zip(pairs) {
        let pair = std::str::from_utf8(pair).context("a device ID is not text")?;
        *byte = u8::from_str_radix(pair, 16).context("a device ID is not hexadecimal")?;
    }
    Ok(bytes)
}

pub fn read_host_credential(directory: &Path) -> anyhow::Result<ConnectionCredential> {
    let file = fs::File::open(directory.join(HostCredentialFile::NAME))
        .context("opening the host credential; start Mimux first")?;
    #[cfg(unix)]
    let unix_mode = {
        use std::os::unix::fs::PermissionsExt as _;
        Some(
            file.metadata()
                .context("reading host credential permissions")?
                .permissions()
                .mode(),
        )
    };
    #[cfg(not(unix))]
    let unix_mode = None;
    let mut contents = String::new();
    file.take(HostCredentialFile::READ_BYTES_MAX)
        .read_to_string(&mut contents)
        .context("reading the host credential")?;
    Ok(HostCredentialFile::decode(unix_mode, contents)?)
}

pub fn host_credential(directory: &Path) -> anyhow::Result<ConnectionCredential> {
    fs::create_dir_all(directory).context("creating the connection state directory")?;
    let path = directory.join(HostCredentialFile::NAME);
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
pub mod wake_relay_certificates;

#[cfg(test)]
mod tests {
    use super::*;

    fn device(byte: u8) -> PairedDeviceId {
        PairedDeviceId::parse(format!("{byte:02x}").repeat(16)).unwrap()
    }

    fn at(second: i64) -> jiff::Timestamp {
        jiff::Timestamp::from_second(second).unwrap()
    }

    #[test]
    fn a_passcode_matches_only_the_secrets_made_from_it() {
        let passcode = DevicePasscode::parse("1234".to_owned()).unwrap();
        let secrets = device_passcode_secrets(&passcode).unwrap();
        assert!(device_passcode_matches(&passcode, &secrets).unwrap());
        let other = DevicePasscode::parse("12345".to_owned()).unwrap();
        assert!(!device_passcode_matches(&other, &secrets).unwrap());
        let again = device_passcode_secrets(&passcode).unwrap();
        assert_ne!(again.passcode_salt, secrets.passcode_salt);
        assert_ne!(again.unlock_key, secrets.unlock_key);
    }

    #[test]
    fn an_unlock_token_unlocks_its_device_under_its_key_until_it_expires() {
        let key = [7; 32];
        let token = issue_unlock_token(&device(1), &key, at(1_000)).unwrap();
        assert!(token.expose().len() <= UnlockToken::LENGTH_MAX);
        assert_eq!(
            verify_unlock_token(&token, &device(1), &key, at(999)),
            Some(at(1_000))
        );
        assert_eq!(
            verify_unlock_token(&token, &device(1), &key, at(1_000)),
            None
        );
        assert_eq!(verify_unlock_token(&token, &device(2), &key, at(0)), None);
        assert_eq!(
            verify_unlock_token(&token, &device(1), &[8; 32], at(0)),
            None
        );
    }

    #[test]
    fn an_altered_or_malformed_unlock_token_unlocks_nothing() {
        let key = [7; 32];
        let token = issue_unlock_token(&device(1), &key, at(1_000)).unwrap();
        let mut bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(token.expose())
            .unwrap();
        bytes[17] ^= 1;
        let altered =
            UnlockToken::parse(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes))
                .unwrap();
        let truncated = UnlockToken::parse(token.expose()[..90].to_owned()).unwrap();
        let foreign = UnlockToken::parse("c2VjcmV0LXRva2Vu".to_owned()).unwrap();
        for token in [altered, truncated, foreign] {
            assert_eq!(verify_unlock_token(&token, &device(1), &key, at(0)), None);
        }
    }
}
