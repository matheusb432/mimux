//! The `config.toml` the server and its subcommands read.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// The `config.toml` this process reads: the file `MIMUX_CONFIG` names, or else the platform
/// default, which a hermetic server refuses so that it stays off the user's configuration.
#[derive(Debug)]
pub(crate) struct ServerConfigPath(PathBuf);

impl ServerConfigPath {
    pub(crate) fn from_environment(hermetic: bool) -> anyhow::Result<Self> {
        Self::from_override(hermetic, std::env::var_os("MIMUX_CONFIG"))
    }

    pub(crate) fn from_override(
        hermetic: bool,
        override_path: Option<OsString>,
    ) -> anyhow::Result<Self> {
        let override_path = override_path.filter(|path| !path.is_empty());
        if hermetic && override_path.is_none() {
            anyhow::bail!(
                "a hermetic server reads `remote.name` only from the configuration MIMUX_CONFIG \
                 names; set MIMUX_CONFIG to a config.toml that names this machine under `[remote]`"
            );
        }
        Ok(Self(mimux_infra::remote_hosts::config_path(override_path)?))
    }

    pub(crate) fn as_path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hermetic_server_refuses_a_missing_or_empty_override() {
        for override_path in [None, Some(OsString::new())] {
            let error = ServerConfigPath::from_override(true, override_path.clone()).unwrap_err();
            assert!(
                error.to_string().contains("MIMUX_CONFIG"),
                "{override_path:?}: {error:#}"
            );
        }
    }

    #[test]
    fn an_override_names_the_file_whether_or_not_the_server_is_hermetic() {
        for hermetic in [true, false] {
            let resolved =
                ServerConfigPath::from_override(hermetic, Some("/srv/mimux/config.toml".into()))
                    .unwrap();
            assert_eq!(
                resolved.as_path(),
                Path::new("/srv/mimux/config.toml"),
                "hermetic: {hermetic}"
            );
        }
    }

    #[test]
    fn a_server_without_an_override_reads_the_platform_default() {
        let platform_default = mimux_infra::remote_hosts::config_path(None).ok();
        let resolved = ServerConfigPath::from_override(false, None).ok();
        assert_eq!(
            resolved.as_ref().map(ServerConfigPath::as_path),
            platform_default.as_deref()
        );
    }
}
