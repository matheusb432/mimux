//! Fast-forwards each peer box's main to this box's over SSH. Peers are the boxes the tasks
//! module replicates with, whose names are also SSH aliases, and the checkout sits at the same path
//! below the home directory on every box. The peer fetches from this box by URL, so neither
//! checkout needs a named remote. A peer that cannot be reached or fast-forwarded is reported,
//! never a landing failure.

use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

use pwf_client::{ClientError, change::BoxName, pb};

use crate::program::{Program, ProgramOutput};

/// SSH options for every connection: never prompt, and give up on an unreachable box quickly.
const SSH_OPTIONS: [&str; 4] = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=5"];
const SSH_COMMAND: &str = "ssh -o BatchMode=yes -o ConnectTimeout=5";
const PROBE_DURATION_MAX: Duration = Duration::from_secs(30);
const LFS_COPY_DURATION_MAX: Duration = Duration::from_mins(10);
const FAST_FORWARD_DURATION_MAX: Duration = Duration::from_mins(5);
const REASON_CHARACTERS_MAX: usize = 160;

/// Runs on the peer as `sh -s -- <checkout below home> <this box's URL> <main commit>`. It
/// fast-forwards whichever worktree has main checked out, or else main alone, refusing anything
/// but a fast-forward.
const FAST_FORWARD_SCRIPT: &str = r#"set -eu
cd "$1"
GIT_SSH_COMMAND='ssh -o BatchMode=yes -o ConnectTimeout=5'
export GIT_SSH_COMMAND
git fetch --quiet "$2" refs/heads/main
if ! git merge-base --is-ancestor refs/heads/main "$3"; then
  echo "main there has commits this main lacks" >&2
  exit 1
fi
main_worktree=$(git worktree list --porcelain |
  awk '/^worktree / { path = substr($0, 10) } $0 == "branch refs/heads/main" { print path }')
if [ -n "$main_worktree" ]; then
  git -C "$main_worktree" merge --ff-only --quiet "$3"
else
  git update-ref refs/heads/main "$3"
fi
"#;

/// What happened to the peer boxes' main.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtherBoxSync {
    /// This box replicates with nobody.
    NotConfigured,
    /// The tasks module could not name this box's peers.
    Unconfigured(String),
    /// The project's landing command takes care of them.
    LeftToCommand,
    Peers(Vec<PeerSync>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSync {
    pub peer: BoxName,
    pub outcome: PeerSyncOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerSyncOutcome {
    Synced,
    /// SSH could not connect; the reason is SSH's last message.
    Unreachable(String),
    NotSynced(String),
}

impl fmt::Display for PeerSync {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.outcome {
            PeerSyncOutcome::Synced => write!(formatter, "{} synced", self.peer),
            PeerSyncOutcome::Unreachable(reason) => {
                write!(formatter, "{} skipped (unreachable: {reason})", self.peer)
            }
            PeerSyncOutcome::NotSynced(reason) => {
                write!(formatter, "{} not synced ({reason})", self.peer)
            }
        }
    }
}

/// Fast-forwards every peer's main to `main_commit`, one peer at a time.
pub(crate) async fn sync(
    fleet: Result<pb::GetFleetResponse, ClientError>,
    checkout: &Path,
    common_directory: &Path,
    main_commit: &str,
) -> OtherBoxSync {
    let peers = match fleet
        .map_err(|error| error.to_string())
        .and_then(|fleet| Fleet::decode(fleet).map_err(|error| error.to_string()))
    {
        Ok(peers) if peers.peers.is_empty() => return OtherBoxSync::NotConfigured,
        Ok(peers) => peers,
        Err(error) => return OtherBoxSync::Unconfigured(error),
    };
    let target = Target {
        checkout_in_home: checkout_in_home(checkout),
        lfs_objects: Some(common_directory.join("lfs").join("objects"))
            .filter(|path| path.is_dir()),
        main_commit,
    };
    let mut synced = Vec::with_capacity(peers.peers.len());
    for peer in &peers.peers {
        synced.push(PeerSync {
            peer: peer.clone(),
            outcome: sync_peer(&peers, peer, &target).await,
        });
    }
    OtherBoxSync::Peers(synced)
}

/// This box and the boxes the tasks module replicates with.
struct Fleet {
    box_name: BoxName,
    peers: Vec<BoxName>,
}

impl Fleet {
    fn decode(
        fleet: pb::GetFleetResponse,
    ) -> Result<Self, pwf_client::change::AttributionValueError> {
        Ok(Self {
            box_name: BoxName::try_new(fleet.box_name)?,
            peers: fleet
                .peers
                .into_iter()
                .map(BoxName::try_new)
                .collect::<Result<_, _>>()?,
        })
    }
}

struct Target<'commit> {
    checkout_in_home: Result<String, String>,
    lfs_objects: Option<PathBuf>,
    main_commit: &'commit str,
}

async fn sync_peer(peers: &Fleet, peer: &BoxName, target: &Target<'_>) -> PeerSyncOutcome {
    let checkout = match &target.checkout_in_home {
        Ok(checkout) => checkout,
        Err(reason) => return PeerSyncOutcome::NotSynced(reason.clone()),
    };
    match ssh(peer, ["true"], None, PROBE_DURATION_MAX).await {
        Ok(output) if output.status.success() => {}
        Ok(output) => return PeerSyncOutcome::Unreachable(reason(&output.failure_reason())),
        Err(error) => return PeerSyncOutcome::Unreachable(reason(&error.to_string())),
    }
    if let Some(objects) = &target.lfs_objects {
        let copied = Program::new("rsync", LFS_COPY_DURATION_MAX)
            .arguments(["-a", "--ignore-existing", "--mkpath", "-e", SSH_COMMAND])
            .arguments([
                format!("{}/", objects.display()),
                format!("{peer}:{checkout}/.git/lfs/objects/"),
            ])
            .run()
            .await;
        let failure = match copied {
            Ok(output) if output.status.success() => None,
            Ok(output) => Some(output.failure_reason()),
            Err(error) => Some(error.to_string()),
        };
        if let Some(failure) = failure {
            return PeerSyncOutcome::NotSynced(reason(&format!(
                "Git LFS objects were not copied: {failure}"
            )));
        }
    }
    let url = format!("{}:{checkout}", peers.box_name);
    let command = [
        "sh",
        "-s",
        "--",
        checkout.as_str(),
        url.as_str(),
        target.main_commit,
    ]
    .map(shell_quote)
    .join(" ");
    match ssh(
        peer,
        [command],
        Some(FAST_FORWARD_SCRIPT),
        FAST_FORWARD_DURATION_MAX,
    )
    .await
    {
        Ok(output) if output.status.success() => PeerSyncOutcome::Synced,
        Ok(output) => PeerSyncOutcome::NotSynced(reason(&output.failure_reason())),
        Err(error) => PeerSyncOutcome::NotSynced(reason(&error.to_string())),
    }
}

async fn ssh<Argument: Into<std::ffi::OsString>>(
    peer: &BoxName,
    remote_command: impl IntoIterator<Item = Argument>,
    input: Option<&str>,
    duration_max: Duration,
) -> Result<ProgramOutput, crate::program::ProgramError> {
    let mut program = Program::new("ssh", duration_max)
        .arguments(SSH_OPTIONS)
        .arguments([peer.as_ref()])
        .arguments(remote_command);
    if let Some(input) = input {
        program = program.input(input);
    }
    program.run().await
}

/// The checkout's path below the home directory, which every box shares.
fn checkout_in_home(checkout: &Path) -> Result<String, String> {
    let home = std::env::home_dir().ok_or("the home directory is unknown")?;
    let home = home.canonicalize().unwrap_or(home);
    let checkout = checkout
        .canonicalize()
        .unwrap_or_else(|_| checkout.to_path_buf());
    checkout
        .strip_prefix(&home)
        .ok()
        .and_then(Path::to_str)
        .filter(|relative| !relative.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{} is outside the home directory", checkout.display()))
}

/// Quotes one word for the remote POSIX shell that runs the SSH command.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn reason(message: &str) -> String {
    let message = message.trim();
    if message.chars().count() <= REASON_CHARACTERS_MAX {
        return message.to_string();
    }
    let mut cut: String = message.chars().take(REASON_CHARACTERS_MAX).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_survive_the_remote_shell_and_long_reasons_are_cut() {
        assert_eq!(shell_quote("tools/it's here"), r"'tools/it'\''s here'");
        assert_eq!(reason(" refused \n"), "refused");
        let long = "x".repeat(REASON_CHARACTERS_MAX + 5);
        assert_eq!(reason(&long).chars().count(), REASON_CHARACTERS_MAX + 1);
    }

    #[test]
    fn each_peer_reports_one_phrase() {
        let peer = BoxName::try_new("gus").unwrap();
        let line = |outcome| {
            PeerSync {
                peer: peer.clone(),
                outcome,
            }
            .to_string()
        };
        assert_eq!(line(PeerSyncOutcome::Synced), "gus synced");
        assert_eq!(
            line(PeerSyncOutcome::Unreachable("connection refused".into())),
            "gus skipped (unreachable: connection refused)"
        );
        assert_eq!(
            line(PeerSyncOutcome::NotSynced(
                "main there has commits this main lacks".into()
            )),
            "gus not synced (main there has commits this main lacks)"
        );
    }
}
