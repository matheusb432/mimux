//! What `mimux uninstall --purge` deletes: the folders that hold only Mimux's configuration, data,
//! logs, and caches where the installed server, its service, and mimux-gui keep them, and the
//! uploads the server left half-written.

use std::{
    fs,
    io::{self, BufRead as _, IsTerminal as _, Read as _},
    path::{Path, PathBuf},
};

use directories::BaseDirs;
use mimux_models::{connections::ConfiguredServerPort, files::upload_session::UploadSessionId};

use super::Report;
use crate::{error::Error, output::ExitCode};

/// Far beyond the longest answer and its line ending, so a mistaken pipe is not read whole.
const ANSWER_BYTES_MAX: u64 = 64;

/// What purging deletes, read before anything changes.
pub(super) struct Plan {
    /// `None` once nothing purging deletes exists.
    deletion: Option<Deletion>,
    /// The configuration `MIMUX_CONFIG` names outside every folder purging deletes, which stays.
    kept_configuration: Option<PathBuf>,
}

impl Plan {
    /// Reads which of Mimux's folders and staged uploads exist.
    pub(super) fn current() -> Result<Self, Error> {
        let platform = Platform::CURRENT.ok_or_else(|| {
            Error::Unavailable("`--purge` supports Linux, macOS, and Windows only".to_owned())
        })?;
        let base = BaseDirs::new().ok_or_else(|| {
            Error::Unavailable(
                "this user has no home folder, so `--purge` cannot find Mimux's folders".to_owned(),
            )
        })?;
        let user = UserFolders {
            home: base.home_dir().to_owned(),
            configuration: base.config_dir().to_owned(),
            local_data: base.data_local_dir().to_owned(),
            state: base.state_dir().map(Path::to_owned),
            cache: base.cache_dir().to_owned(),
        };
        let layout = Layout::new(platform, &user, &XdgHomes::from_environment());
        let configuration = crate::config::UserConfig::resolved_path()?;
        let folders = layout
            .owned
            .iter()
            .filter_map(|folder| PresentFolder::read(folder).transpose())
            .collect::<Result<Vec<_>, _>>()?;
        let emptied_folder = match &layout.emptied_folder {
            Some(folder) => EmptiedFolder::read(folder, &folders)?,
            None => None,
        };
        let data_folder_present = folders
            .iter()
            .any(|folder| folder.contents.contains(&Contents::Data));
        let staged_uploads = StagedUploads::read(&layout.upload_staging, data_folder_present)?;
        let named = configuration != layout.configuration;
        let kept_configuration = (named
            && !layout
                .owned
                .iter()
                .any(|folder| configuration.starts_with(&folder.path))
            && configuration.exists())
        .then(|| configuration.clone());
        let deleted_configuration = (named
            && folders.iter().any(|folder| {
                folder.link_target.is_none() && configuration.starts_with(&folder.path)
            }))
        .then_some(configuration);
        let deletion = (!folders.is_empty() || staged_uploads.is_some()).then_some(Deletion {
            folders,
            emptied_folder,
            staged_uploads,
            deleted_configuration,
            database: layout.database,
        });
        Ok(Self {
            deletion,
            kept_configuration,
        })
    }

    /// Asks on the terminal before deleting, unless `yes` confirmed it already or nothing is left
    /// to delete; without a terminal, only `yes` confirms. Deleting needs `port`, on which a
    /// server that still uses the folders would listen, so an unknown one refuses before asking.
    pub(super) fn confirm(
        self,
        yes: bool,
        port: Result<ConfiguredServerPort, &Error>,
    ) -> Result<ConfirmedPlan, Error> {
        let Self {
            deletion,
            kept_configuration,
        } = self;
        let Some(deletion) = deletion else {
            return Ok(ConfirmedPlan {
                deletion: None,
                kept_configuration,
            });
        };
        let port = port.map_err(|error| {
            Error::InvalidInvocation(format!(
                "{}. Pass `--port`; nothing was changed",
                unknown_port(error)
            ))
        })?;
        if !yes {
            ask(&deletion)?;
        }
        Ok(ConfirmedPlan {
            deletion: Some((deletion, port)),
            kept_configuration,
        })
    }

    /// Reports what deleting would change, without asking or deleting, and that it would refuse
    /// while `port` is unknown.
    pub(super) fn preview(&self, port: Result<ConfiguredServerPort, &Error>, report: &mut Report) {
        match &self.deletion {
            None => report.done(ALREADY_GONE),
            Some(deletion) => {
                report.done("Would delete, unless a server still uses them:");
                for item in deletion.items() {
                    report.done(format!("  {item}"));
                }
                if let Err(error) = port {
                    report.failed(
                        ExitCode::InvalidInvocation,
                        format!(
                            "{}, so it would delete nothing; pass `--port`",
                            unknown_port(error)
                        ),
                    );
                }
            }
        }
        if let Some(path) = &self.kept_configuration {
            report.done(format!(
                "Would keep {}, the configuration MIMUX_CONFIG names.",
                path.display()
            ));
        }
    }
}

/// Why purging refuses without Mimux's port, which reading it failed with `error`.
fn unknown_port(error: &Error) -> String {
    format!(
        "`--purge` keeps Mimux's folders while a server still uses them, which it checks on \
         Mimux's port, and that port is unknown: {}",
        error.to_string().trim_end()
    )
}

/// Lists `deletion` on the terminal and reads whether the user confirms it.
fn ask(deletion: &Deletion) -> Result<(), Error> {
    let mut listing = "`mimux uninstall --purge` deletes:\n".to_owned();
    for item in deletion.items() {
        listing.push_str("  ");
        listing.push_str(&item);
        listing.push('\n');
    }
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        return Err(Error::InvalidInvocation(format!(
            "{listing}Pass `--yes` to confirm that without a terminal; nothing was changed"
        )));
    }
    eprint!("{listing}Delete them and uninstall Mimux? [y/N] ");
    let mut answer = String::new();
    stdin
        .lock()
        .take(ANSWER_BYTES_MAX)
        .read_line(&mut answer)
        .map_err(|error| Error::Unexpected(format!("reading the answer failed: {error}")))?;
    if confirms(&answer) {
        Ok(())
    } else {
        Err(Error::InvalidInvocation(
            "the deletion was not confirmed, so nothing was changed".to_owned(),
        ))
    }
}

const ALREADY_GONE: &str = "Mimux's configuration, data, logs, and caches are already gone.";

/// Whether `answer`, a line as typed, says yes.
fn confirms(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// A plan the user confirmed, with the port it checks before deleting, which alone deletes.
pub(super) struct ConfirmedPlan {
    deletion: Option<(Deletion, ConfiguredServerPort)>,
    kept_configuration: Option<PathBuf>,
}

impl ConfirmedPlan {
    pub(super) fn delete(self, report: &mut Report) {
        match self.deletion {
            None => report.done(ALREADY_GONE),
            Some((deletion, port)) => deletion.delete(port, report),
        }
        if let Some(path) = self.kept_configuration {
            report.done(format!(
                "Kept {}, the configuration MIMUX_CONFIG names; delete it once nothing else reads it.",
                path.display()
            ));
        }
    }
}

/// What exists of what purging deletes.
struct Deletion {
    folders: Vec<PresentFolder>,
    emptied_folder: Option<EmptiedFolder>,
    staged_uploads: Option<StagedUploads>,
    /// The configuration `MIMUX_CONFIG` names inside a folder purging deletes.
    deleted_configuration: Option<PathBuf>,
    database: PathBuf,
}

impl Deletion {
    /// What deleting changes, one line each, as the confirmation and the preview list it.
    fn items(&self) -> Vec<String> {
        let mut items = Vec::new();
        for folder in &self.folders {
            let labels = folder.labels();
            let path = folder.path.display();
            items.push(match &folder.link_target {
                None if folder.contents.contains(&Contents::Data) => format!(
                    "{path} and everything in it ({labels}): the database, with the git module's \
                     review comments and settings and the tasks module's projects and task \
                     history, and its backups"
                ),
                None => format!("{path} and everything in it ({labels})"),
                Some(target) => format!(
                    "the link {path} ({labels}), keeping {}, which it points to",
                    target.display()
                ),
            });
        }
        if let Some(folder) = &self.emptied_folder {
            items.push(format!(
                "{}, once nothing else is in it",
                folder.path.display()
            ));
        }
        if let Some(configuration) = &self.deleted_configuration {
            items.push(format!(
                "{}, the configuration MIMUX_CONFIG names, with its folder",
                configuration.display()
            ));
        }
        if let Some(staged) = &self.staged_uploads {
            items.push(staged.item());
        }
        items
    }

    /// Deletes what exists unless a process still listens on `port` or holds the database open,
    /// as a server started outside the service would.
    fn delete(self, port: ConfiguredServerPort, report: &mut Report) {
        match crate::server::current_release_conflict(port, &self.database) {
            Ok(None) => {}
            Ok(Some(reason)) => {
                report.failed(
                    ExitCode::Conflict,
                    format!(
                        "kept Mimux's folders, since {reason}; stop that process and run \
                         `mimux uninstall --purge` again"
                    ),
                );
                return;
            }
            Err(error) => {
                report.failed(
                    error.exit_code(),
                    format!(
                        "kept Mimux's folders, since checking for a server that still uses \
                         them failed: {error}"
                    ),
                );
                return;
            }
        }
        for folder in &self.folders {
            folder.delete(report);
        }
        if let Some(folder) = self.emptied_folder {
            folder.delete(report);
        }
        if let Some(staged) = self.staged_uploads {
            staged.delete(report);
        }
    }
}

/// A folder of Mimux's that exists.
struct PresentFolder {
    path: PathBuf,
    contents: Vec<Contents>,
    /// Where the folder leads when it is a symbolic link, which purging removes alone, since what
    /// it points to may hold more than Mimux's files.
    link_target: Option<PathBuf>,
}

impl PresentFolder {
    fn read(folder: &OwnedFolder) -> Result<Option<Self>, Error> {
        let unreadable = |error: io::Error| {
            Error::Unexpected(format!("could not read {}: {error}", folder.path.display()))
        };
        let metadata = match folder.path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(unreadable(error)),
        };
        let link_target = if metadata.file_type().is_symlink() {
            Some(fs::read_link(&folder.path).map_err(unreadable)?)
        } else {
            None
        };
        Ok(Some(Self {
            path: folder.path.clone(),
            contents: folder.contents.clone(),
            link_target,
        }))
    }

    fn labels(&self) -> String {
        self.contents
            .iter()
            .map(|contents| contents.label())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn delete(&self, report: &mut Report) {
        let path = self.path.display();
        let deleted = match &self.link_target {
            None => fs::remove_dir_all(&self.path),
            Some(_) => remove_link(&self.path),
        };
        match (deleted, &self.link_target) {
            (Ok(()), None) => report.done(format!("Deleted {path}.")),
            (Ok(()), Some(target)) => report.done(format!(
                "Removed the link {path}; {}, which it pointed to, stays.",
                target.display()
            )),
            (Err(error), _) if error.kind() == io::ErrorKind::NotFound => {}
            (Err(error), _) => report.failed(
                ExitCode::Unexpected,
                format!("could not delete {path}: {error}"),
            ),
        }
    }
}

/// Removes the symbolic link at `path` and not what it points to.
fn remove_link(path: &Path) -> io::Result<()> {
    // Windows removes a link to a folder as a folder.
    fs::remove_file(path).or_else(|error| {
        if cfg!(windows) {
            fs::remove_dir(path)
        } else {
            Err(error)
        }
    })
}

/// A real folder whose `mimux` name Mimux's source checkouts share with mimux-gui, for their build
/// caches, which purging removes once deleting mimux-gui's folders in it leaves nothing else.
struct EmptiedFolder {
    path: PathBuf,
}

impl EmptiedFolder {
    /// The folder at `path` when one of `folders` lies in it, or `None` when it holds nothing
    /// purging deletes or is not a real folder.
    fn read(path: &Path, folders: &[PresentFolder]) -> Result<Option<Self>, Error> {
        let metadata = match path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(Error::Unexpected(format!(
                    "could not read {}: {error}",
                    path.display()
                )));
            }
        };
        let holds_deleted = folders.iter().any(|folder| folder.path.starts_with(path));
        Ok((metadata.is_dir() && holds_deleted).then(|| Self {
            path: path.to_owned(),
        }))
    }

    fn delete(self, report: &mut Report) {
        let path = self.path.display();
        match fs::remove_dir(&self.path) {
            Ok(()) => report.done(format!("Deleted {path}.")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => report.done(format!(
                "Kept {path}, which holds files that are not mimux-gui's."
            )),
            Err(error) => report.failed(
                ExitCode::Unexpected,
                format!("could not delete {path}: {error}"),
            ),
        }
    }
}

/// The files the server staged unfinished uploads in, in a folder whose name is not Mimux's alone.
struct StagedUploads {
    folder: PathBuf,
    files: Vec<PathBuf>,
    /// What becomes of the folder once `files` are gone.
    folder_end: StagingFolderEnd,
}

/// What purging does with the folder the server stages uploads in once Mimux's files are gone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StagingFolderEnd {
    /// It deletes the folder, which then holds nothing.
    Delete,
    /// It keeps the folder, which holds files that are not Mimux's.
    KeepOthers,
    /// It keeps the folder, a symbolic link whose target other programs may use.
    KeepLink,
}

impl StagedUploads {
    /// The staged files in `folder`, or `None` when it holds nothing of Mimux's to delete; an empty
    /// real folder is Mimux's only beside Mimux's data folder, which `data_folder_present` says
    /// exists, since other programs may name a folder `uploads` too.
    fn read(folder: &Path, data_folder_present: bool) -> Result<Option<Self>, Error> {
        let unreadable = |error: io::Error| {
            Error::Unexpected(format!("could not read {}: {error}", folder.display()))
        };
        let metadata = match folder.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(unreadable(error)),
        };
        let link = metadata.file_type().is_symlink();
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            // A link to nothing, or to something other than a folder, stages nothing.
            Err(error) if link && error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => return Ok(None),
            Err(error) => return Err(unreadable(error)),
        };
        let mut files = Vec::new();
        let mut holds_others = false;
        for entry in entries {
            let entry = entry.map_err(unreadable)?;
            let staged = entry
                .file_name()
                .to_str()
                .and_then(UploadSessionId::from_staged_file_name)
                .is_some();
            if staged && entry.file_type().map_err(unreadable)?.is_file() {
                files.push(entry.path());
            } else {
                holds_others = true;
            }
        }
        let folder_end = if link {
            StagingFolderEnd::KeepLink
        } else if holds_others {
            StagingFolderEnd::KeepOthers
        } else {
            StagingFolderEnd::Delete
        };
        let claimed =
            !files.is_empty() || (folder_end == StagingFolderEnd::Delete && data_folder_present);
        Ok(claimed.then(|| Self {
            folder: folder.to_owned(),
            files,
            folder_end,
        }))
    }

    /// What deleting changes, as the confirmation and the preview list it.
    fn item(&self) -> String {
        let folder = self.folder.display();
        if self.files.is_empty() {
            return format!("{folder}, the empty folder Mimux stages uploads in");
        }
        let uploads = unfinished_uploads(self.files.len());
        match self.folder_end {
            StagingFolderEnd::KeepLink => format!(
                "{uploads} Mimux staged in {folder} (*.part), keeping that link and what it \
                 points to"
            ),
            StagingFolderEnd::Delete | StagingFolderEnd::KeepOthers => format!(
                "{uploads} Mimux staged in {folder} (*.part), and that folder once nothing else \
                 is in it"
            ),
        }
    }

    /// Deletes the staged files, as the server does at each start, and then the folder unless
    /// something else is in it or it is a link.
    fn delete(self, report: &mut Report) {
        let folder = self.folder.display();
        for file in &self.files {
            match fs::remove_file(file) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    report.failed(
                        ExitCode::Unexpected,
                        format!("could not delete {}: {error}", file.display()),
                    );
                    return;
                }
            }
        }
        if !self.files.is_empty() {
            report.done(format!(
                "Deleted {} Mimux staged in {folder}.",
                unfinished_uploads(self.files.len())
            ));
        }
        match self.folder_end {
            StagingFolderEnd::KeepLink => {
                report.done(format!(
                    "Kept the link {folder}, whose target other programs may use."
                ));
                return;
            }
            StagingFolderEnd::KeepOthers => {
                report.done(format!(
                    "Kept {folder}, which holds files that are not Mimux's."
                ));
                return;
            }
            StagingFolderEnd::Delete => {}
        }
        match fs::remove_dir(&self.folder) {
            Ok(()) => report.done(format!("Deleted {folder}.")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => report.done(format!(
                "Kept {folder}, which holds files that are not Mimux's."
            )),
            Err(error) => report.failed(
                ExitCode::Unexpected,
                format!("could not delete {folder}: {error}"),
            ),
        }
    }
}

fn unfinished_uploads(count: usize) -> String {
    if count == 1 {
        "the unfinished upload".to_owned()
    } else {
        format!("the {count} unfinished uploads")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Platform {
    Linux,
    MacOs,
    Windows,
}

impl Platform {
    const CURRENT: Option<Self> = if cfg!(target_os = "linux") {
        Some(Self::Linux)
    } else if cfg!(target_os = "macos") {
        Some(Self::MacOs)
    } else if cfg!(target_os = "windows") {
        Some(Self::Windows)
    } else {
        None
    };
}

/// This user's folders as `directories::BaseDirs` reports them, inside which Mimux keeps its own.
struct UserFolders {
    home: PathBuf,
    configuration: PathBuf,
    local_data: PathBuf,
    /// The platform's state folder, which only Linux names.
    state: Option<PathBuf>,
    cache: PathBuf,
}

/// The non-empty `XDG_DATA_HOME` and `XDG_STATE_HOME`, which the server reads on Linux alone.
#[derive(Default)]
struct XdgHomes {
    data: Option<PathBuf>,
    state: Option<PathBuf>,
}

impl XdgHomes {
    fn from_environment() -> Self {
        let home = |name| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self {
            data: home("XDG_DATA_HOME"),
            state: home("XDG_STATE_HOME"),
        }
    }
}

/// What a folder of Mimux's holds, as the confirmation names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Contents {
    Configuration,
    Data,
    /// The server's state: its logs, the resource monitors' recordings, and indexes it rebuilds.
    State,
    /// The `LaunchAgent`'s standard output and error.
    ServiceOutput,
    /// mimux-gui's copies of remote files or its shader pictures.
    GuiCache,
}

impl Contents {
    const fn label(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::Data => "data",
            Self::State => "logs and resource monitor recordings",
            Self::ServiceOutput => "service output",
            Self::GuiCache => "mimux-gui's cache",
        }
    }
}

/// A folder that holds only Mimux's files, which purging deletes whole.
#[derive(Debug, Eq, PartialEq)]
struct OwnedFolder {
    path: PathBuf,
    contents: Vec<Contents>,
}

/// Where the installed server, its service, and mimux-gui keep their files on one platform.
#[derive(Debug)]
struct Layout {
    owned: Vec<OwnedFolder>,
    /// The folder the server stages uploads in, beside its data folder, which other programs may
    /// share.
    upload_staging: PathBuf,
    /// The folder that holds mimux-gui's cache folders, which purging removes once nothing else is
    /// in it.
    emptied_folder: Option<PathBuf>,
    /// The configuration file in its default place.
    configuration: PathBuf,
    database: PathBuf,
}

impl Layout {
    /// The folders the server selects: the XDG homes on Linux, else the platform's local data
    /// folder, which also holds the state of a platform that names no state folder; and on Linux,
    /// where alone mimux-gui runs, its cache folders in the cache's `mimux` folder, which Mimux's
    /// source checkouts also keep their build caches in.
    fn new(platform: Platform, user: &UserFolders, xdg: &XdgHomes) -> Self {
        let linux = platform == Platform::Linux;
        let data_root = xdg
            .data
            .as_ref()
            .filter(|_| linux)
            .unwrap_or(&user.local_data);
        let state_root = xdg
            .state
            .as_ref()
            .filter(|_| linux)
            .or(user.state.as_ref())
            .unwrap_or(&user.local_data);
        let configuration_folder = user.configuration.join("mimux");
        let data_folder = data_root.join("mimux");
        let mut owned = Vec::new();
        own(
            &mut owned,
            configuration_folder.clone(),
            Contents::Configuration,
        );
        own(&mut owned, data_folder.clone(), Contents::Data);
        own(&mut owned, state_root.join("mimux"), Contents::State);
        let mut emptied_folder = None;
        match platform {
            Platform::Linux => {
                let cache = user.cache.join("mimux");
                for name in ["gui", "shader-pictures"] {
                    own(&mut owned, cache.join(name), Contents::GuiCache);
                }
                emptied_folder = Some(cache);
            }
            Platform::MacOs => own(
                &mut owned,
                user.home.join("Library/Logs/Mimux"),
                Contents::ServiceOutput,
            ),
            Platform::Windows => {}
        }
        Self {
            owned,
            upload_staging: data_root.join("uploads"),
            emptied_folder,
            configuration: configuration_folder.join("config.toml"),
            database: data_folder.join("mimux.db"),
        }
    }
}

/// Adds `contents` to the folder at `path`, which platforms that keep several kinds of files
/// together already hold.
fn own(owned: &mut Vec<OwnedFolder>, path: PathBuf, contents: Contents) {
    match owned.iter_mut().find(|folder| folder.path == path) {
        Some(folder) => folder.contents.push(contents),
        None => owned.push(OwnedFolder {
            path,
            contents: vec![contents],
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &Path, contents: &[Contents]) -> OwnedFolder {
        OwnedFolder {
            path: path.to_owned(),
            contents: contents.to_vec(),
        }
    }

    fn moved_xdg_homes() -> XdgHomes {
        XdgHomes {
            data: Some(PathBuf::from("/xdg/data")),
            state: Some(PathBuf::from("/xdg/state")),
        }
    }

    #[test]
    fn linux_keeps_each_kind_in_its_xdg_home_or_the_default_one_and_the_gui_cache_folders() {
        let user = UserFolders {
            home: PathBuf::from("/home/u"),
            configuration: PathBuf::from("/home/u/.config"),
            local_data: PathBuf::from("/home/u/.local/share"),
            state: Some(PathBuf::from("/home/u/.local/state")),
            cache: PathBuf::from("/home/u/.cache"),
        };

        let default = Layout::new(Platform::Linux, &user, &XdgHomes::default());
        let moved = Layout::new(Platform::Linux, &user, &moved_xdg_homes());

        assert_eq!(
            default.owned,
            [
                folder(
                    Path::new("/home/u/.config/mimux"),
                    &[Contents::Configuration]
                ),
                folder(Path::new("/home/u/.local/share/mimux"), &[Contents::Data]),
                folder(Path::new("/home/u/.local/state/mimux"), &[Contents::State]),
                folder(Path::new("/home/u/.cache/mimux/gui"), &[Contents::GuiCache]),
                folder(
                    Path::new("/home/u/.cache/mimux/shader-pictures"),
                    &[Contents::GuiCache]
                ),
            ]
        );
        assert_eq!(
            default.emptied_folder.as_deref(),
            Some(Path::new("/home/u/.cache/mimux"))
        );
        assert_eq!(
            default.upload_staging,
            Path::new("/home/u/.local/share/uploads")
        );
        assert_eq!(
            moved.owned,
            [
                folder(
                    Path::new("/home/u/.config/mimux"),
                    &[Contents::Configuration]
                ),
                folder(Path::new("/xdg/data/mimux"), &[Contents::Data]),
                folder(Path::new("/xdg/state/mimux"), &[Contents::State]),
                folder(Path::new("/home/u/.cache/mimux/gui"), &[Contents::GuiCache]),
                folder(
                    Path::new("/home/u/.cache/mimux/shader-pictures"),
                    &[Contents::GuiCache]
                ),
            ]
        );
        assert_eq!(moved.upload_staging, Path::new("/xdg/data/uploads"));
        assert_eq!(moved.database, Path::new("/xdg/data/mimux/mimux.db"));
    }

    #[test]
    fn macos_keeps_everything_in_application_support_beside_the_launch_agents_output() {
        let support = Path::new("/Users/u/Library/Application Support");
        let user = UserFolders {
            home: PathBuf::from("/Users/u"),
            configuration: support.to_owned(),
            local_data: support.to_owned(),
            state: None,
            cache: PathBuf::from("/Users/u/Library/Caches"),
        };

        let layout = Layout::new(Platform::MacOs, &user, &moved_xdg_homes());

        assert_eq!(
            layout.owned,
            [
                folder(
                    &support.join("mimux"),
                    &[Contents::Configuration, Contents::Data, Contents::State]
                ),
                folder(
                    Path::new("/Users/u/Library/Logs/Mimux"),
                    &[Contents::ServiceOutput]
                ),
            ]
        );
        assert_eq!(layout.upload_staging, support.join("uploads"));
        assert_eq!(layout.emptied_folder, None);
        assert_eq!(layout.configuration, support.join("mimux/config.toml"));
    }

    #[test]
    fn windows_keeps_the_configuration_roaming_and_the_rest_local() {
        let roaming = Path::new(r"C:\Users\u\AppData\Roaming");
        let local = Path::new(r"C:\Users\u\AppData\Local");
        let user = UserFolders {
            home: PathBuf::from(r"C:\Users\u"),
            configuration: roaming.to_owned(),
            local_data: local.to_owned(),
            state: None,
            cache: local.to_owned(),
        };

        let layout = Layout::new(Platform::Windows, &user, &moved_xdg_homes());

        assert_eq!(
            layout.owned,
            [
                folder(&roaming.join("mimux"), &[Contents::Configuration]),
                folder(&local.join("mimux"), &[Contents::Data, Contents::State]),
            ]
        );
        assert_eq!(layout.upload_staging, local.join("uploads"));
        assert_eq!(layout.database, local.join("mimux").join("mimux.db"));
    }

    #[test]
    fn only_y_or_yes_confirms() {
        for answer in ["y\n", "Y\r\n", " yes ", "YES"] {
            assert!(confirms(answer), "{answer:?}");
        }
        for answer in ["", "\n", "n\n", "no", "yess", "y e s", "sure"] {
            assert!(!confirms(answer), "{answer:?}");
        }
    }
}
