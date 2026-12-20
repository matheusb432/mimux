//! The app the check fronts and the folders its items belong to. An adapter, an executable that
//! [`ADAPTER_VARIABLE`] names or else the bundled stand-in, prepares the app with two verbs:
//!
//! - `prepare <directory> <items-file>` creates an instance of the app of its own in `directory`,
//!   which the check creates empty, holding each item of the JSON array in `items-file` as needing
//!   the user, filed under its `folder` and titled `title`, the first waiting longest; leaves it
//!   stopped; and prints one JSON object: the instance's `socket`, the `start` command mimux runs
//!   to start it, and `links`, which maps each item's `key` to the link of its page.
//! - `stop <directory>` stops that instance if it runs.
//!
//! The check kills a `prepare` that runs past [`PREPARE_DURATION_MAX`] or a `stop` that runs past
//! [`STOP_DURATION_MAX`].
//!
//! The app's root page lists a link named with its title for each waiting item under the folder
//! `Mimux-Project-Path` names, or for every one without the header, and every page reports its
//! link to the frame that shows it. The check names the app "Heron" in mimux's configuration.
//! The projects are generated git repositories, and the loose item's folder is outside both.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_models::apps::AppLink;
use serde::{Deserialize, Serialize};

use super::stand_in;

/// Names the adapter of the app to check in place of the bundled stand-in.
pub(super) const ADAPTER_VARIABLE: &str = "MIMUX_LOCAL_APP_ADAPTER";
pub(super) const APP_ID: &str = "heron";
pub(super) const APP_NAME: &str = "Heron";
/// Bounds `prepare`, which a real app may spend generating what its items hold.
const PREPARE_DURATION_MAX: Duration = Duration::from_mins(3);
/// Bounds `stop`, which runs as the check ends, so an app that does not stop cannot hold it open.
const STOP_DURATION_MAX: Duration = Duration::from_mins(1);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(50);

pub(super) const BIRDSONG: &str = "birdsong";
pub(super) const LIGHTHOUSE: &str = "lighthouse";

/// An item the check seeds and finds by its title.
#[derive(Clone, Copy)]
pub(super) struct Item {
    key: &'static str,
    pub(super) title: &'static str,
    folder: ItemFolder,
}

#[derive(Clone, Copy)]
enum ItemFolder {
    Project(&'static str),
    Loose,
}

pub(super) const BEAM_SWEEP: Item = Item {
    key: "beam-sweep",
    title: "Beam sweep",
    folder: ItemFolder::Project(LIGHTHOUSE),
};
pub(super) const DAWN_CHORUS: Item = Item {
    key: "dawn-chorus",
    title: "Dawn chorus",
    folder: ItemFolder::Project(BIRDSONG),
};
pub(super) const WING_BEATS: Item = Item {
    key: "wing-beats",
    title: "Wing beats",
    folder: ItemFolder::Project(BIRDSONG),
};
pub(super) const FOG_SIGNAL: Item = Item {
    key: "fog-signal",
    title: "Fog signal",
    folder: ItemFolder::Project(LIGHTHOUSE),
};
pub(super) const LOOSE_CHIME: Item = Item {
    key: "loose-chime",
    title: "Loose chime",
    folder: ItemFolder::Loose,
};
pub(super) const ITEMS: [Item; 5] = [BEAM_SWEEP, DAWN_CHORUS, WING_BEATS, FOG_SIGNAL, LOOSE_CHIME];

/// An entry of the items file `prepare` reads.
#[derive(Deserialize, Serialize)]
pub(super) struct ItemSeed {
    pub(super) key: String,
    pub(super) title: String,
    pub(super) folder: PathBuf,
}

/// What `prepare` prints.
#[derive(Deserialize, Serialize)]
pub(super) struct PreparedApp {
    pub(super) socket: PathBuf,
    pub(super) start: Vec<String>,
    pub(super) links: BTreeMap<String, String>,
}

/// The executable that prepares and stops the app, with the arguments that come before its verb.
pub(super) struct Adapter {
    program: PathBuf,
    arguments: Vec<OsString>,
}

impl Adapter {
    /// The adapter [`ADAPTER_VARIABLE`] names, or the bundled stand-in this executable runs.
    pub(super) fn from_env() -> Result<Self> {
        match std::env::var_os(ADAPTER_VARIABLE).filter(|program| !program.is_empty()) {
            Some(program) => Ok(Self {
                program: std::path::absolute(program)?,
                arguments: Vec::new(),
            }),
            None => Ok(Self {
                program: std::env::current_exe()?,
                arguments: vec![stand_in::COMMAND.into()],
            }),
        }
    }

    fn command(&self, verb: &str) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.arguments).arg(verb).stdin(Stdio::null());
        command
    }

    fn describe(&self, verb: &str) -> String {
        format!("{} {verb}", self.program.display())
    }
}

/// The prepared app and the folders its items belong to, which outlive it.
pub(super) struct Fixture {
    adapter: Adapter,
    socket: PathBuf,
    start: Vec<String>,
    links: BTreeMap<&'static str, AppLink>,
    root: tempfile::TempDir,
}

impl Fixture {
    /// Generates the folders and has the adapter prepare the app, stopped, so opening it has to
    /// start it.
    pub(super) async fn create(adapter: Adapter) -> Result<Self> {
        let root = tempfile::Builder::new()
            .prefix("mimux-local-app-")
            .tempdir()
            .context("creating the fixture folder")?;
        create_projects(root.path())?;
        fs::create_dir_all(loose_folder(root.path()))?;
        let seeds = ITEMS
            .iter()
            .map(|item| ItemSeed {
                key: item.key.to_owned(),
                title: item.title.to_owned(),
                folder: item_folder(root.path(), item.folder),
            })
            .collect::<Vec<_>>();
        let items_file = root.path().join("items.json");
        fs::write(&items_file, serde_json::to_vec(&seeds)?)?;
        let app = app_directory(root.path());
        fs::create_dir(&app)?;
        let mut command = tokio::process::Command::from(adapter.command("prepare"));
        command
            .arg(&app)
            .arg(&items_file)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let output = tokio::time::timeout(PREPARE_DURATION_MAX, command.output())
            .await
            .with_context(|| {
                format!(
                    "{} ran past {PREPARE_DURATION_MAX:?}",
                    adapter.describe("prepare")
                )
            })?
            .with_context(|| format!("running {}", adapter.describe("prepare")))?;
        ensure!(
            output.status.success(),
            "{} failed: {}",
            adapter.describe("prepare"),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let prepared: PreparedApp = serde_json::from_slice(&output.stdout)
            .with_context(|| format!("reading what {} printed", adapter.describe("prepare")))?;
        let links = ITEMS
            .iter()
            .map(|item| {
                let link = prepared
                    .links
                    .get(item.key)
                    .with_context(|| format!("the adapter gave {} no link", item.key))?;
                let link = AppLink::try_new(link.clone())
                    .with_context(|| format!("{}'s link {link:?}", item.key))?;
                Ok((item.key, link))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            adapter,
            socket: prepared.socket,
            start: prepared.start,
            links,
            root,
        })
    }

    pub(super) fn uses_stand_in(&self) -> bool {
        !self.adapter.arguments.is_empty()
    }

    pub(super) fn project(&self, name: &str) -> PathBuf {
        project_folder(self.root.path(), name)
    }

    pub(super) fn link(&self, item: Item) -> &AppLink {
        &self.links[item.key]
    }

    /// The `config.toml` naming the app, with its own start command.
    pub(super) fn mimux_config(&self) -> Result<String> {
        Ok(format!(
            "[[apps]]\nid = \"{APP_ID}\"\nname = \"{APP_NAME}\"\nsocket = {}\nstart = {}\n",
            toml_value(&self.socket)?,
            toml_value(&self.start)?
        ))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let mut command = self.adapter.command("stop");
        command.arg(app_directory(self.root.path()));
        if let Err(error) = run_bounded(command, STOP_DURATION_MAX) {
            eprintln!("{}: {error:#}", self.adapter.describe("stop"));
        }
    }
}

/// Runs `command` to its end, killing it once it runs past `duration_max`.
fn run_bounded(mut command: Command, duration_max: Duration) -> Result<()> {
    let mut child = command.spawn().context("starting it")?;
    let deadline = Instant::now() + duration_max;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "it failed with {status}");
            return Ok(());
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            bail!("it ran past {duration_max:?} and was killed");
        }
        std::thread::sleep(STOP_POLL_INTERVAL);
    }
}

fn app_directory(root: &Path) -> PathBuf {
    root.join("app")
}

fn project_folder(root: &Path, name: &str) -> PathBuf {
    root.join("projects").join(name)
}

fn loose_folder(root: &Path) -> PathBuf {
    root.join("loose")
}

fn item_folder(root: &Path, folder: ItemFolder) -> PathBuf {
    match folder {
        ItemFolder::Project(name) => project_folder(root, name),
        ItemFolder::Loose => loose_folder(root),
    }
}

fn create_projects(root: &Path) -> Result<()> {
    for name in [BIRDSONG, LIGHTHOUSE] {
        let project = project_folder(root, name);
        fs::create_dir_all(&project)?;
        fs::write(project.join("README.md"), format!("# {name}\n"))?;
        git(&project, &["init", "-q", "-b", "main"])?;
        git(&project, &["add", "README.md"])?;
        git(&project, &["commit", "-q", "-m", "start"])?;
    }
    Ok(())
}

fn git(folder: &Path, arguments: &[&str]) -> Result<()> {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=Check",
            "-c",
            "user.email=check@example.invalid",
        ])
        .args(arguments)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .status()
        .context("running git")?;
    ensure!(status.success(), "git {} failed", arguments.join(" "));
    Ok(())
}

/// A JSON string or array of strings is also a TOML one.
fn toml_value(value: impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(&value)?)
}
