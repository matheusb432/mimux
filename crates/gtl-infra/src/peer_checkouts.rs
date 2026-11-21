//! The other boxes' checkouts over SSH. Each box's name is also its SSH alias, and boxes keep
//! their checkouts at the same absolute paths, so the checkout at a path on a peer is
//! `<peer>:<path>`.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use anyhow::Context as _;
use gtl_application::ports::{LfsCopy, PeerCheckouts, PeerProbeError};
use gtl_models::{
    git::{RemoteName, RemoteUrl},
    paths::RepositoryRoot,
};

use crate::git_process::run_program;

/// Never prompt, and give up on an unreachable box quickly.
const SSH_OPTIONS: [&str; 4] = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=5"];
/// SSH's exit status when it could not connect or the connection broke.
const SSH_CONNECTION_FAILED: i32 = 255;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const LFS_COPY_TIMEOUT: Duration = Duration::from_mins(10);
/// Prints the index of each directory argument that holds a Git checkout, one per line.
const PROBE_SCRIPT: &str = r#"index=0
for directory do
  if [ -e "$directory/.git" ]; then echo "$index"; fi
  index=$((index + 1))
done"#;

/// Probes peers with `ssh` and copies their Git LFS objects with `rsync` over it.
#[derive(Debug, Clone)]
pub struct SshPeerCheckouts {
    ssh: PathBuf,
    rsync: PathBuf,
}

impl Default for SshPeerCheckouts {
    fn default() -> Self {
        Self::new()
    }
}

impl SshPeerCheckouts {
    /// Runs the `ssh` and `rsync` the `PATH` finds.
    #[must_use]
    pub fn new() -> Self {
        Self::with_programs("ssh", "rsync")
    }

    /// Runs `ssh` and `rsync` from the given paths, such as stand-ins a test provides.
    #[must_use]
    pub fn with_programs(ssh: impl Into<PathBuf>, rsync: impl Into<PathBuf>) -> Self {
        Self {
            ssh: ssh.into(),
            rsync: rsync.into(),
        }
    }

    /// The command `rsync` connects through, with this adapter's SSH options.
    fn rsync_shell(&self) -> String {
        std::iter::once(rsync_shell_quote(&self.ssh.to_string_lossy()))
            .chain(SSH_OPTIONS.iter().map(|option| (*option).to_owned()))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

impl PeerCheckouts for SshPeerCheckouts {
    fn checkout_url(&self, peer: &RemoteName, checkout: &RepositoryRoot) -> RemoteUrl {
        RemoteUrl::on_ssh_host(peer.as_ref(), checkout)
    }

    fn probe(
        &self,
        peer: &RemoteName,
        checkouts: &[RepositoryRoot],
    ) -> Result<BTreeSet<RepositoryRoot>, PeerProbeError> {
        if checkouts.is_empty() {
            return Ok(BTreeSet::new());
        }
        let mut command = Command::new(&self.ssh);
        command
            .args(SSH_OPTIONS)
            .arg(peer.as_ref())
            .arg(probe_command(checkouts))
            .env("SSH_ASKPASS_REQUIRE", "never");
        let output = match run_program(command, PROBE_TIMEOUT) {
            Ok(output) => output,
            Err(error)
                if error
                    .chain()
                    .any(<dyn std::error::Error>::is::<std::io::Error>) =>
            {
                return Err(PeerProbeError::Failed(error));
            }
            Err(_) => {
                return Err(PeerProbeError::Unreachable(format!(
                    "no answer within {} seconds",
                    PROBE_TIMEOUT.as_secs()
                )));
            }
        };
        match output.exit_code {
            0 => parse_probe_output(&output.stdout, checkouts).map_err(PeerProbeError::Failed),
            SSH_CONNECTION_FAILED => Err(PeerProbeError::Unreachable(output.error_line())),
            _ => Err(PeerProbeError::Failed(anyhow::anyhow!(
                "the checkout probe failed: {}",
                output.error_line()
            ))),
        }
    }

    fn copy_lfs_objects(
        &self,
        peer: &RemoteName,
        checkout: &RepositoryRoot,
    ) -> anyhow::Result<LfsCopy> {
        let repository = gix::open(checkout.as_ref())
            .with_context(|| format!("opening {}", checkout.as_ref().display()))?;
        if !repository.common_dir().join("lfs").is_dir() {
            return Ok(LfsCopy::NotUsed);
        }
        let mut command = Command::new(&self.rsync);
        command
            .args([
                "--archive",
                "--relative",
                "--ignore-existing",
                "--ignore-missing-args",
                "--rsh",
            ])
            .arg(self.rsync_shell())
            .arg(format!("{peer}:{}", peer_lfs_objects(checkout.as_ref())))
            .arg(format!("{}/", repository.common_dir().display()))
            .env("SSH_ASKPASS_REQUIRE", "never");
        let output = run_program(command, LFS_COPY_TIMEOUT)?;
        anyhow::ensure!(
            output.success(),
            "rsync from {peer} failed: {}",
            output.error_line()
        );
        Ok(LfsCopy::Copied)
    }
}

/// The peer's Git LFS objects as `rsync --relative` names them: its primary checkout keeps its
/// Git directory in `.git`, and the part after `/./` lands below this box's Git directory, so a
/// peer without LFS objects, which `--ignore-missing-args` skips, copies nothing.
fn peer_lfs_objects(checkout: &Path) -> String {
    format!("{}/.git/./lfs/objects/", checkout.display())
}

/// The remote command SSH hands the peer's shell: the probe script and each checkout, each
/// quoted as one word.
fn probe_command(checkouts: &[RepositoryRoot]) -> String {
    ["sh", "-c", PROBE_SCRIPT, "sh"]
        .into_iter()
        .map(shell_quote)
        .chain(
            checkouts
                .iter()
                .map(|checkout| shell_quote(&checkout.as_ref().to_string_lossy())),
        )
        .collect::<Vec<_>>()
        .join(" ")
}

/// Quotes one word for a POSIX shell.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// Quotes one word of `rsync -e`'s command, which splits on spaces and honors quotes but not
/// backslashes.
fn rsync_shell_quote(word: &str) -> String {
    if word.contains(' ') {
        format!("\"{word}\"")
    } else {
        word.to_owned()
    }
}

/// Reads the probe's line-separated indices of `checkouts` into the checkouts the peer holds.
fn parse_probe_output(
    stdout: &str,
    checkouts: &[RepositoryRoot],
) -> anyhow::Result<BTreeSet<RepositoryRoot>> {
    stdout
        .lines()
        .map(|line| {
            let index = line
                .trim()
                .parse::<usize>()
                .with_context(|| format!("the checkout probe printed {line:?}"))?;
            checkouts.get(index).cloned().with_context(|| {
                format!(
                    "the checkout probe printed index {index} of {} checkouts",
                    checkouts.len()
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(path: &str) -> RepositoryRoot {
        RepositoryRoot::try_new(PathBuf::from(path)).unwrap()
    }

    #[test]
    fn a_word_with_quotes_and_spaces_stays_one_word_for_the_remote_shell() {
        assert_eq!(shell_quote("tools/it's here"), r"'tools/it'\''s here'");
        assert_eq!(
            probe_command(&[root("/home/u/a b")]),
            format!("'sh' '-c' '{PROBE_SCRIPT}' 'sh' '/home/u/a b'")
        );
        assert_eq!(rsync_shell_quote("/opt/my ssh"), "\"/opt/my ssh\"");
        assert_eq!(
            SshPeerCheckouts::with_programs("ssh", "rsync").rsync_shell(),
            "ssh -o BatchMode=yes -o ConnectTimeout=5"
        );
    }

    #[test]
    fn probe_output_names_the_checkouts_the_peer_holds() {
        let checkouts = [root("/a"), root("/b"), root("/c")];
        assert_eq!(
            parse_probe_output("0\n2\n", &checkouts).unwrap(),
            BTreeSet::from([root("/a"), root("/c")])
        );
        assert!(parse_probe_output("", &checkouts).unwrap().is_empty());
        assert!(parse_probe_output("3\n", &checkouts).is_err());
        assert!(parse_probe_output("motd\n", &checkouts).is_err());
    }
}
