use std::path::{Path, PathBuf};

use directories::BaseDirs;

use crate::{config::UserConfig, error::Error};

pub(super) fn resolve(flag: Option<PathBuf>, configuration: &UserConfig) -> Result<PathBuf, Error> {
    let binary = if let Some(flag) = flag {
        flag
    } else if let Some(environment) = std::env::var_os("MIMUX_GHOSTTY_BINARY") {
        if environment.is_empty() {
            return Err(Error::InvalidInvocation(
                "MIMUX_GHOSTTY_BINARY must name the Ghostty executable with the Mimux control extension"
                    .to_owned(),
            ));
        }
        PathBuf::from(environment)
    } else if let Some(configured) = configuration.ghostty_binary() {
        configured.to_owned()
    } else {
        directory()?.join("bin/ghostty")
    };
    Ok(binary)
}

pub(super) fn require(binary: &Path, configuration: &Path) -> Result<(), Error> {
    if !binary.is_file() {
        return Err(Error::Unavailable(format!(
            "Ghostty with the Mimux control extension is missing at `{}`; run `mimux ghostty setup`, or set `ghostty.binary` in `{}`, MIMUX_GHOSTTY_BINARY, or --binary to a compatible executable; ordinary Ghostty does not provide the required control interface",
            binary.display(),
            configuration.display(),
        )));
    }
    Ok(())
}

pub(super) fn directory() -> Result<PathBuf, Error> {
    BaseDirs::new()
        .map(|directories| directories.data_local_dir().join("mimux/ghostty"))
        .ok_or_else(|| {
            Error::Unavailable(
                "the user data directory is unavailable; configure ghostty.binary or pass --binary"
                    .to_owned(),
            )
        })
}
