//! Files dropped on, or picked for, a session tab, without a toolkit.
//!
//! The tab the files land on decides what happens, as [`drop_plan`] does: a session in a project
//! uploads them into the project's current upload folder on the session's machine, and the tab's
//! terminal then receives their stored paths; a session outside every project on this machine
//! receives the files' own paths; one outside every project on another host refuses them, since
//! that host has no folder to put them in. While files hover over the terminal the
//! [`DropCardView`] says which, and a running batch, then its result, shows as an
//! [`UploadStatusView`] at the tab row's end.
//!
//! The window shell gathers the tab and applies what [`Uploads`] decides: it sends the
//! [`UploadRequest`]s, which the desktop answers with [`UploadReply`]s, and pastes a finished
//! batch's paths into the tab the files landed on, even when another tab shows by then.

use std::path::{Path, PathBuf};

use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{
    HostSession, Project, ProjectColor, ProjectId, RemoteHost, terminal::shell_escaped_path,
    terminal_catalog::TerminalCatalog,
};

use super::{palette::UploadOffer, tabs::NativeTabId};

/// Bounds the files one drop or pick takes, which upload one at a time.
pub const DROPPED_FILES_MAX: usize = 64;

/// Identifies one upload batch, or a refused pick's status, so a late report cannot change a
/// newer one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct UploadBatchId(u64);

/// Whether a tab's terminal can take a paste now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalReadiness {
    Attached,
    /// Connecting or reconnecting, while its stream drops input.
    Reconnecting,
    Stopped,
}

/// Why a finished batch's stored paths reached no terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnpastedTab {
    Closed,
    Stopped,
    Reconnecting,
}

/// What keeps a tab's terminal, `None` once the tab closed, from taking a paste now.
#[must_use]
pub const fn paste_blocker(terminal: Option<TerminalReadiness>) -> Option<UnpastedTab> {
    match terminal {
        Some(TerminalReadiness::Attached) => None,
        Some(TerminalReadiness::Reconnecting) => Some(UnpastedTab::Reconnecting),
        Some(TerminalReadiness::Stopped) => Some(UnpastedTab::Stopped),
        None => Some(UnpastedTab::Closed),
    }
}

/// The session tab files land on, as the window shell knows it.
#[derive(Clone, Copy, Debug)]
pub struct DropTab<'a> {
    pub id: NativeTabId,
    pub session: &'a HostSession,
    pub project: Option<&'a NativeTabProject>,
    pub terminal: TerminalReadiness,
}

/// What files landing on the shown tab do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropPlan {
    Upload(UploadTarget),
    /// The session runs on this machine outside every project, so it receives the files' own
    /// paths.
    PasteOriginal {
        tab: NativeTabId,
        session: HostSession,
    },
    Refuse(DropRefusal),
}

/// A session tab whose project takes uploads, on the session's machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadTarget {
    pub tab: NativeTabId,
    pub session: HostSession,
    pub project: NativeTabProject,
}

impl UploadTarget {
    /// The machine that stores the files; `None` is this one.
    #[must_use]
    pub const fn host(&self) -> Option<&RemoteHost> {
        self.session.host()
    }
}

/// Why the shown tab takes no files.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropRefusal {
    /// No session tab shows, such as while the Settings tab does.
    NoSession,
    Stopped(HostSession),
    /// The session's paths would be pasted now, which its reconnecting terminal would drop.
    Reconnecting(HostSession),
    /// The session runs on another host outside every project.
    NoProject(HostSession),
    /// Another batch is still uploading.
    Uploading,
    TooManyFiles,
}

impl DropRefusal {
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::NoSession => "No session to drop on".to_owned(),
            Self::Stopped(session) => format!("{} is stopped", session.name()),
            Self::Reconnecting(session) => format!("{} is reconnecting", session.name()),
            Self::NoProject(session) => format!("Can’t upload to {}", session.name()),
            Self::Uploading => "Still uploading".to_owned(),
            Self::TooManyFiles => "Too many files".to_owned(),
        }
    }

    #[must_use]
    pub fn reason(&self) -> String {
        match self {
            Self::NoSession => "Show a session’s tab, then drop the files on it.".to_owned(),
            Self::Stopped(_) => "Reopen it, then drop the files again.".to_owned(),
            Self::Reconnecting(_) => "Its terminal would drop the paths meanwhile. Drop the files \
                                      again once it reconnects."
                .to_owned(),
            Self::NoProject(session) => format!(
                "{} runs on {} outside any project, so it has no upload folder. Drop on a \
                 project’s session, or on a session on this machine.",
                session.name(),
                session
                    .host()
                    .map_or_else(|| "this machine".to_owned(), ToString::to_string),
            ),
            Self::Uploading => {
                "Wait until the current upload finishes, then drop these files again.".to_owned()
            }
            Self::TooManyFiles => {
                format!("Drop at most {DROPPED_FILES_MAX} files at once.")
            }
        }
    }
}

/// Decides what files landing on `tab` do; `files` counts them once the toolkit read them.
#[must_use]
pub fn drop_plan(tab: Option<DropTab<'_>>, files: Option<usize>, uploading: bool) -> DropPlan {
    let Some(tab) = tab else {
        return DropPlan::Refuse(DropRefusal::NoSession);
    };
    if tab.terminal == TerminalReadiness::Stopped {
        return DropPlan::Refuse(DropRefusal::Stopped(tab.session.clone()));
    }
    if files.is_some_and(|files| files > DROPPED_FILES_MAX) {
        return DropPlan::Refuse(DropRefusal::TooManyFiles);
    }
    match (tab.project, tab.session.host()) {
        (Some(_), _) if uploading => DropPlan::Refuse(DropRefusal::Uploading),
        (Some(project), _) => DropPlan::Upload(UploadTarget {
            tab: tab.id,
            session: tab.session.clone(),
            project: project.clone(),
        }),
        // An upload's paths wait for its end, by which the terminal may have reconnected.
        (None, None) if tab.terminal == TerminalReadiness::Reconnecting => {
            DropPlan::Refuse(DropRefusal::Reconnecting(tab.session.clone()))
        }
        (None, None) => DropPlan::PasteOriginal {
            tab: tab.id,
            session: tab.session.clone(),
        },
        (None, Some(_)) => DropPlan::Refuse(DropRefusal::NoProject(tab.session.clone())),
    }
}

/// What a terminal receives for `paths`: each shell-escaped and separated by a space, without a
/// line break, so nothing runs until the user presses Enter.
pub fn pasted_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> String {
    paths
        .into_iter()
        .map(shell_escaped_path)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The folder the drop card names for `project`'s uploads: on this machine the folder they land
/// in, with `home` shown as `~`; none on another host, which resolves the setting of its own copy
/// of the project.
#[must_use]
pub fn upload_folder(
    project: &Project,
    host: Option<&RemoteHost>,
    home: Option<&Path>,
) -> Option<String> {
    if host.is_some() {
        return None;
    }
    let folder = project.upload_directory().resolve(project.path());
    let under_home = home.and_then(|home| folder.strip_prefix(home).ok());
    Some(match under_home {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => folder.display().to_string(),
    })
}

/// What the window asks the desktop about uploads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UploadRequest {
    /// Reads where a project's uploads land, for the drop card.
    Destination(UploadDestinationRequest),
    /// Uploads files one at a time into a project's current upload folder.
    Send(UploadBatch),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadDestinationRequest {
    pub project: ProjectId,
    /// The machine whose copy of the project stores the files; `None` is this one.
    pub host: Option<RemoteHost>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadBatch {
    pub id: UploadBatchId,
    pub project: ProjectId,
    pub host: Option<RemoteHost>,
    /// Files on this machine, uploaded in this order.
    pub files: Vec<PathBuf>,
}

/// What the desktop reports about uploads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UploadReply {
    Destination {
        request: UploadDestinationRequest,
        destination: UploadDestination,
    },
    /// The files done so far, whether stored or failed, by their sizes.
    Progress {
        id: UploadBatchId,
        done_bytes: u64,
        total_bytes: u64,
    },
    /// Every file's outcome, in the batch's order.
    Finished {
        id: UploadBatchId,
        outcomes: Vec<FileOutcome>,
    },
}

/// Where a project's uploads land, as the drop card names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadDestination {
    pub project_name: String,
    /// Absent when the folder is unknown, such as on another host.
    pub folder: Option<String>,
}

/// How one file of a batch ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileOutcome {
    /// The file's absolute path on the machine that stored it.
    Stored(String),
    Failed {
        name: String,
        reason: String,
    },
}

/// What the drop card over the terminal says while files hover over it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DropCardView {
    Upload {
        title: String,
        project: String,
        color: ProjectColor,
        /// The machine that stores the files; `None` is this one.
        host: Option<RemoteHost>,
        folder: Option<String>,
        note: String,
    },
    Paste {
        title: String,
        note: String,
    },
    Refused {
        title: String,
        reason: String,
    },
}

/// A batch's progress or result at the tab row's end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadStatusView {
    pub id: UploadBatchId,
    pub state: UploadStatusState,
    pub text: String,
    /// Each failure, or the stored paths no tab received, for the tooltip.
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UploadStatusState {
    Running {
        percent: u8,
    },
    Succeeded,
    /// Some file failed, or the paths reached no tab.
    Failed,
}

impl UploadStatusView {
    /// Whether the status waits for nothing more, so it may fade.
    #[must_use]
    pub const fn finished(&self) -> bool {
        !matches!(self.state, UploadStatusState::Running { .. })
    }
}

/// A batch the desktop finished, for the shell to paste.
#[derive(Debug)]
pub struct FinishedBatch {
    pub id: UploadBatchId,
    pub target: UploadTarget,
    pub outcomes: Vec<FileOutcome>,
}

impl FinishedBatch {
    /// The stored files' paths, in the batch's order.
    pub fn stored(&self) -> impl Iterator<Item = &str> {
        self.outcomes.iter().filter_map(|outcome| match outcome {
            FileOutcome::Stored(path) => Some(path.as_str()),
            FileOutcome::Failed { .. } => None,
        })
    }
}

struct Drag {
    files: Option<usize>,
    /// The destination asked for while dragging over a project's tab, and the answer.
    destination: Option<(UploadDestinationRequest, Option<UploadDestination>)>,
}

struct RunningBatch {
    id: UploadBatchId,
    target: UploadTarget,
}

/// The window's drag, its running batch, and the status at the tab row's end.
pub struct Uploads {
    drag: Option<Drag>,
    running: Option<RunningBatch>,
    status: Option<UploadStatusView>,
    id_next: u64,
}

impl Default for Uploads {
    fn default() -> Self {
        Self {
            drag: None,
            running: None,
            status: None,
            id_next: 1,
        }
    }
}

impl Uploads {
    #[must_use]
    pub const fn running(&self) -> bool {
        self.running.is_some()
    }

    #[must_use]
    pub const fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Files started hovering over a tab `plan` describes; asks where its project's uploads land.
    pub fn begin_drag(&mut self, plan: &DropPlan) -> Option<UploadRequest> {
        let request = match plan {
            DropPlan::Upload(target) => Some(UploadDestinationRequest {
                project: target.project.id.clone(),
                host: target.host().cloned(),
            }),
            DropPlan::PasteOriginal { .. } | DropPlan::Refuse(_) => None,
        };
        self.drag = Some(Drag {
            files: None,
            destination: request.clone().map(|request| (request, None)),
        });
        request.map(UploadRequest::Destination)
    }

    pub const fn count_dragged(&mut self, files: usize) {
        if let Some(drag) = &mut self.drag {
            drag.files = Some(files);
        }
    }

    /// How many files hover, once the toolkit read them.
    #[must_use]
    pub fn dragged_files(&self) -> Option<usize> {
        self.drag.as_ref()?.files
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    /// What the drop card says for `plan` while files hover; `catalog` names projects until the
    /// destination arrives.
    #[must_use]
    pub fn card(&self, plan: &DropPlan, catalog: Option<&TerminalCatalog>) -> Option<DropCardView> {
        let drag = self.drag.as_ref()?;
        Some(match plan {
            DropPlan::Upload(target) => {
                let destination = drag
                    .destination
                    .as_ref()
                    .filter(|(request, _)| {
                        request.project == target.project.id
                            && request.host.as_ref() == target.host()
                    })
                    .and_then(|(_, destination)| destination.as_ref());
                let project = destination.map_or_else(
                    || catalog_project_name(catalog, &target.project.id),
                    |destination| destination.project_name.clone(),
                );
                let session = target.session.name();
                DropCardView::Upload {
                    title: match drag.files {
                        Some(1) => "Drop to upload 1 file".to_owned(),
                        Some(files) => format!("Drop to upload {files} files"),
                        None => "Drop to upload files".to_owned(),
                    },
                    project,
                    color: target.project.appearance.color(),
                    host: target.host().cloned(),
                    folder: destination.and_then(|destination| destination.folder.clone()),
                    note: if drag.files == Some(1) {
                        format!("Its path is pasted into {session} once it arrives.")
                    } else {
                        format!("Their paths are pasted into {session} once they arrive.")
                    },
                }
            }
            DropPlan::PasteOriginal { session, .. } => DropCardView::Paste {
                title: match drag.files {
                    Some(1) => "Drop to paste 1 path".to_owned(),
                    Some(files) => format!("Drop to paste {files} paths"),
                    None => "Drop to paste their paths".to_owned(),
                },
                note: format!(
                    "{} runs on this machine outside any project, so the files stay where they \
                     are and their paths are pasted into it.",
                    session.name()
                ),
            },
            DropPlan::Refuse(refusal) => DropCardView::Refused {
                title: refusal.title(),
                reason: refusal.reason(),
            },
        })
    }

    /// Starts uploading `files` into `target`'s project; the status counts them from now on and
    /// names the host, or on this machine the project, from `catalog`.
    pub fn start(
        &mut self,
        target: UploadTarget,
        files: Vec<PathBuf>,
        catalog: Option<&TerminalCatalog>,
    ) -> UploadRequest {
        let id = self.allocate_id();
        let place = target.host().map_or_else(
            || catalog_project_name(catalog, &target.project.id),
            ToString::to_string,
        );
        let batch = UploadBatch {
            id,
            project: target.project.id.clone(),
            host: target.host().cloned(),
            files,
        };
        self.status = Some(UploadStatusView {
            id,
            state: UploadStatusState::Running { percent: 0 },
            text: format!("Uploading {} to {place}", file_count(batch.files.len())),
            detail: None,
        });
        self.running = Some(RunningBatch { id, target });
        UploadRequest::Send(batch)
    }

    /// Shows why picked files were refused.
    pub fn refuse(&mut self, refusal: &DropRefusal) {
        let id = self.allocate_id();
        self.status = Some(UploadStatusView {
            id,
            state: UploadStatusState::Failed,
            text: refusal.title(),
            detail: Some(refusal.reason()),
        });
    }

    /// Applies the desktop's report; returns a finished batch for the shell to paste and then
    /// [`Self::report`].
    pub fn reply(&mut self, reply: UploadReply) -> Option<FinishedBatch> {
        match reply {
            UploadReply::Destination {
                request,
                destination,
            } => {
                if let Some(drag) = &mut self.drag
                    && let Some((asked, answer)) = &mut drag.destination
                    && *asked == request
                {
                    *answer = Some(destination);
                }
                None
            }
            UploadReply::Progress {
                id,
                done_bytes,
                total_bytes,
            } => {
                if let Some(status) = self.status.as_mut().filter(|status| status.id == id)
                    && self.running.as_ref().is_some_and(|batch| batch.id == id)
                {
                    status.state = UploadStatusState::Running {
                        percent: percent(done_bytes, total_bytes),
                    };
                }
                None
            }
            UploadReply::Finished { id, outcomes } => {
                let batch = self.running.take_if(|batch| batch.id == id)?;
                Some(FinishedBatch {
                    id,
                    target: batch.target,
                    outcomes,
                })
            }
        }
    }

    /// Shows how a finished batch went; `pasted` tells whether its tab received the stored paths,
    /// or why not.
    pub fn report(&mut self, batch: &FinishedBatch, pasted: Result<(), UnpastedTab>) {
        self.status = Some(finished_status(batch, pasted));
    }

    #[must_use]
    pub const fn status(&self) -> Option<&UploadStatusView> {
        self.status.as_ref()
    }

    /// Lets a finished status go once it faded; a running batch's status stays.
    pub fn clear_status(&mut self, id: UploadBatchId) {
        self.status
            .take_if(|status| status.id == id && status.finished());
    }

    const fn allocate_id(&mut self) -> UploadBatchId {
        let id = UploadBatchId(self.id_next);
        self.id_next = self.id_next.wrapping_add(1);
        id
    }
}

/// What the palette's Upload files row offers for `plan`.
pub(super) fn upload_offer(plan: &DropPlan, catalog: Option<&TerminalCatalog>) -> UploadOffer {
    match plan {
        DropPlan::Upload(target) => UploadOffer::Available(format!(
            "Into {}’s upload folder on {}, then pastes their paths into {}",
            catalog_project_name(catalog, &target.project.id),
            machine_name(target.host()),
            target.session.name()
        )),
        DropPlan::PasteOriginal { session, .. } => {
            UploadOffer::Available(format!("Pastes their paths into {}", session.name()))
        }
        DropPlan::Refuse(DropRefusal::NoSession) => UploadOffer::Unavailable,
        DropPlan::Refuse(refusal) => {
            UploadOffer::Refused(format!("{}. {}", refusal.title(), refusal.reason()))
        }
    }
}

fn catalog_project_name(catalog: Option<&TerminalCatalog>, project: &ProjectId) -> String {
    catalog
        .and_then(|catalog| {
            catalog
                .sessions
                .iter()
                .find(|entry| &entry.project == project)
        })
        .map_or_else(
            || project.to_string(),
            |entry| entry.project_name.to_string(),
        )
}

fn machine_name(host: Option<&RemoteHost>) -> String {
    host.map_or_else(|| "this machine".to_owned(), ToString::to_string)
}

fn finished_status(batch: &FinishedBatch, pasted: Result<(), UnpastedTab>) -> UploadStatusView {
    let total = batch.outcomes.len();
    let stored: Vec<&str> = batch.stored().collect();
    let failures: Vec<(&str, &str)> = batch
        .outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            FileOutcome::Failed { name, reason } => Some((name.as_str(), reason.as_str())),
            FileOutcome::Stored(_) => None,
        })
        .collect();
    let mut detail: Vec<String> = failures
        .iter()
        .map(|(name, reason)| format!("{name}: {reason}"))
        .collect();
    let session = batch.target.session.name();
    let text = if stored.is_empty() {
        match failures.as_slice() {
            [(name, _)] => format!("Could not upload {name}"),
            _ => format!("Could not upload {}", file_count(total)),
        }
    } else {
        let uploaded = if failures.is_empty() {
            format!("Uploaded {}", file_count(total))
        } else {
            format!("Uploaded {} of {total} files", stored.len())
        };
        let paths = if stored.len() == 1 {
            "its path was"
        } else {
            "their paths were"
        };
        let pasted_text = match pasted {
            Ok(()) if stored.len() == 1 => ", path pasted".to_owned(),
            Ok(()) => ", paths pasted".to_owned(),
            Err(unpasted) => {
                detail.push(format!("Stored at:\n{}", stored.join("\n")));
                match unpasted {
                    UnpastedTab::Closed => format!("; {session} closed before {paths} pasted"),
                    UnpastedTab::Stopped => format!("; {session} stopped, so {paths} not pasted"),
                    UnpastedTab::Reconnecting => {
                        format!("; {session} is reconnecting, so {paths} not pasted")
                    }
                }
            }
        };
        let failed = match failures.as_slice() {
            [] => String::new(),
            [(name, _)] => format!("; {name} failed"),
            many => format!("; {} failed", many.len()),
        };
        format!("{uploaded}{pasted_text}{failed}")
    };
    UploadStatusView {
        id: batch.id,
        state: if failures.is_empty() && pasted.is_ok() {
            UploadStatusState::Succeeded
        } else {
            UploadStatusState::Failed
        },
        text,
        detail: (!detail.is_empty()).then(|| detail.join("\n")),
    }
}

fn file_count(files: usize) -> String {
    if files == 1 {
        "1 file".to_owned()
    } else {
        format!("{files} files")
    }
}

/// The share of `total_bytes` done, rounded down, so 100 means every byte.
fn percent(done_bytes: u64, total_bytes: u64) -> u8 {
    if total_bytes == 0 {
        return 0;
    }
    let share = u128::from(done_bytes.min(total_bytes)) * 100 / u128::from(total_bytes);
    u8::try_from(share).unwrap_or(100)
}

#[cfg(test)]
mod tests;
