//! The address on its home network that each configured host's machine was last reached at
//! directly, kept in a small file under the server's state directory, so a server that starts
//! while a host is away can still probe its machine there.

use std::{
    collections::{BTreeMap, HashMap},
    io,
    net::Ipv4Addr,
    path::PathBuf,
};

use mimux_models::RemoteHost;
use thiserror::Error;

/// The file of each host's home address, a JSON object from the host's name to its address.
#[derive(Clone, Debug)]
pub struct RemoteHostHomeAddressFile {
    path: PathBuf,
}

/// Why the file's addresses could not be read.
#[derive(Debug, Error)]
pub enum ReadRemoteHostHomeAddressesError {
    #[error("reading {}", .path.display())]
    Unreadable {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{} does not map host names to IPv4 addresses", .path.display())]
    Malformed {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
}

impl RemoteHostHomeAddressFile {
    #[must_use]
    pub const fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// The home addresses the file holds for `configured` hosts, leaving out the others; none
    /// while the file does not exist.
    pub fn read(
        &self,
        configured: &[RemoteHost],
    ) -> Result<HashMap<RemoteHost, Ipv4Addr>, ReadRemoteHostHomeAddressesError> {
        let text = match std::fs::read(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
            Err(source) => {
                return Err(ReadRemoteHostHomeAddressesError::Unreadable {
                    path: self.path.clone(),
                    source,
                });
            }
        };
        let saved: BTreeMap<String, Ipv4Addr> =
            serde_json::from_slice(&text).map_err(|source| {
                ReadRemoteHostHomeAddressesError::Malformed {
                    path: self.path.clone(),
                    source,
                }
            })?;
        Ok(saved
            .into_iter()
            .filter_map(|(host, address)| Some((RemoteHost::try_new(host).ok()?, address)))
            .filter(|(host, _)| configured.contains(host))
            .collect())
    }

    /// Replaces the file's addresses with `addresses`, creating its directory, so that a reader
    /// finds either the old file or the new one whole.
    pub fn write(&self, addresses: &HashMap<RemoteHost, Ipv4Addr>) -> io::Result<()> {
        let sorted = addresses
            .iter()
            .map(|(host, address)| (host.as_ref(), *address))
            .collect::<BTreeMap<_, _>>();
        let mut text = serde_json::to_vec_pretty(&sorted).map_err(io::Error::other)?;
        text.push(b'\n');
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        let next = self.path.with_extension("json.next");
        std::fs::write(&next, text)?;
        std::fs::rename(&next, &self.path)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    fn file_in(directory: &tempfile::TempDir) -> RemoteHostHomeAddressFile {
        RemoteHostHomeAddressFile::new(directory.path().join("state/home-addresses.json"))
    }

    #[test]
    fn written_addresses_read_back_for_the_configured_hosts_only() {
        let directory = tempfile::tempdir().unwrap();
        let file = file_in(&directory);
        let addresses = HashMap::from([
            (host("tower"), Ipv4Addr::new(192, 168, 1, 20)),
            (host("rig"), Ipv4Addr::new(10, 0, 0, 7)),
        ]);
        file.write(&addresses).unwrap();
        assert_eq!(
            file.read(&[host("tower"), host("notebook")]).unwrap(),
            HashMap::from([(host("tower"), Ipv4Addr::new(192, 168, 1, 20))])
        );
        file.write(&HashMap::new()).unwrap();
        assert_eq!(file.read(&[host("tower")]).unwrap(), HashMap::new());
    }

    #[test]
    fn a_missing_file_holds_no_address_and_a_malformed_one_says_so() {
        let directory = tempfile::tempdir().unwrap();
        let file = file_in(&directory);
        assert_eq!(file.read(&[host("tower")]).unwrap(), HashMap::new());
        std::fs::create_dir_all(directory.path().join("state")).unwrap();
        for text in [r#"{"tower": "fe80::1"}"#, "[]", "{"] {
            std::fs::write(directory.path().join("state/home-addresses.json"), text).unwrap();
            assert!(
                matches!(
                    file.read(&[host("tower")]),
                    Err(ReadRemoteHostHomeAddressesError::Malformed { .. })
                ),
                "{text}"
            );
        }
    }
}
