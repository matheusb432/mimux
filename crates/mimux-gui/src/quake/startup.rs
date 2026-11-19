//! The projects the quake opens at launch, which Mimux's configuration lists under
//! `[quake] startup_projects` and the quake reads once, when it starts.
//!
//! For each one the quake opens a scratch session of its own on this machine, started in the
//! project's folder, and remembers it for the project, so later launches open it again while this
//! machine runs it rather than starting another.

use std::path::Path;

use anyhow::Context as _;
use mimux_application::ghostty::resolve_quake_startup_projects::{
    self, QuakeStartupEntry, QuakeStartupResolution,
};
use mimux_client::local_server::quake::read_quake_startup_projects;
use mimux_models::{
    HostSession, Project, ProjectId, ProjectReference, ScratchSessionBase, SessionName,
};

use super::sessions::QUAKE_SESSIONS_MAX;
use crate::desktop::client::RpcDesktopClient;

/// The configured startup projects' sessions on this machine, in configuration order, whether
/// opening them started any, which session the quake keeps for each project, and why any did not
/// open.
#[derive(Default)]
pub(super) struct StartupSessions {
    pub(super) sessions: Vec<HostSession>,
    /// Whether a session was started, which changed what this machine runs.
    pub(super) started: bool,
    pub(super) scratch: StartupScratchSessions,
    pub(super) report: StartupReport,
}

/// The scratch session the quake started on this machine for each startup project, at most one
/// per project and per session, and at most [`QUAKE_SESSIONS_MAX`] in all.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct StartupScratchSessions(Vec<StartupScratchSession>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct StartupScratchSession {
    pub(super) project: ProjectId,
    pub(super) session: SessionName,
}

impl StartupScratchSessions {
    /// Keeps the first entry of each project and of each session, up to the bound.
    pub(super) fn from_saved(saved: impl IntoIterator<Item = StartupScratchSession>) -> Self {
        let mut kept = Self::default();
        for entry in saved {
            kept.insert(entry);
        }
        kept
    }

    pub(super) fn as_slice(&self) -> &[StartupScratchSession] {
        &self.0
    }

    fn session_of(&self, project: &ProjectId) -> Option<&SessionName> {
        self.0
            .iter()
            .find(|entry| &entry.project == project)
            .map(|entry| &entry.session)
    }

    fn holds(&self, session: &SessionName) -> bool {
        self.0.iter().any(|entry| &entry.session == session)
    }

    /// Adds `entry` unless its project or session already has one or the bound is reached.
    fn insert(&mut self, entry: StartupScratchSession) {
        if self.0.len() < QUAKE_SESSIONS_MAX
            && self.session_of(&entry.project).is_none()
            && !self.holds(&entry.session)
        {
            self.0.push(entry);
        }
    }

    /// Forgets the project whose remembered session `session` names, as once another session
    /// started under that name; returns whether one was.
    pub(super) fn forget_session(&mut self, session: &SessionName) -> bool {
        let count = self.0.len();
        self.0.retain(|entry| &entry.session != session);
        self.0.len() != count
    }
}

/// Decides, project by project, which remembered scratch session each startup project opens
/// again at launch, and what the quake remembers afterwards.
struct StartupScratchLaunch<'a> {
    remembered: &'a StartupScratchSessions,
    base: &'a ScratchSessionBase,
    /// The sessions this machine ran before the launch started any.
    local_sessions: &'a [SessionName],
    opened: StartupScratchSessions,
}

impl<'a> StartupScratchLaunch<'a> {
    fn new(
        remembered: &'a StartupScratchSessions,
        base: &'a ScratchSessionBase,
        local_sessions: &'a [SessionName],
    ) -> Self {
        Self {
            remembered,
            base,
            local_sessions,
            opened: StartupScratchSessions::default(),
        }
    }

    /// Whether `session` is one of the quake's scratch sessions that this machine runs.
    fn runs(&self, session: &SessionName) -> bool {
        self.base.names(session) && self.local_sessions.contains(session)
    }

    /// The session `project` opens without starting one: the one this launch already opened for
    /// it, else the one remembered for it while this machine runs it and this launch opened it
    /// for no other project.
    fn reusable(&self, project: &ProjectId) -> Option<SessionName> {
        if let Some(session) = self.opened.session_of(project) {
            return Some(session.clone());
        }
        self.remembered
            .session_of(project)
            .filter(|session| self.runs(session) && !self.opened.holds(session))
            .cloned()
    }

    fn record_opened(&mut self, project: ProjectId, session: SessionName) {
        self.opened
            .insert(StartupScratchSession { project, session });
    }

    /// The sessions this launch opened, then the remembered ones of other projects that this
    /// machine still runs, for a project that opens again at a later launch.
    fn kept(&self) -> StartupScratchSessions {
        let mut kept = self.opened.clone();
        for entry in self.remembered.as_slice() {
            if self.runs(&entry.session) {
                kept.insert(entry.clone());
            }
        }
        kept
    }
}

/// Why configured startup projects did not open. The quake reads them before the window sends
/// its output to its log, so it logs this report once it runs.
#[derive(Default)]
pub(super) struct StartupReport {
    skipped: Vec<SkippedEntry>,
    /// Failures reading the list or starting a session, which the quake's notice names too.
    failures: Vec<anyhow::Error>,
}

/// An entry that names no active project.
struct SkippedEntry {
    reference: ProjectReference,
    reason: SkipReason,
}

enum SkipReason {
    Paused(ProjectId),
    Unknown,
    /// More than one project goes by the entry's name, and none by its ID.
    Ambiguous(Vec<ProjectId>),
}

impl StartupReport {
    /// The failures, for the quake's notice; empty when nothing failed.
    pub(super) fn notice(&self) -> String {
        let failures: Vec<String> = self
            .failures
            .iter()
            .map(|error| format!("{error:#}"))
            .collect();
        failures.join("; ")
    }

    /// Writes why each skipped entry and failed startup did not open to the log.
    pub(super) fn log(&self) {
        for skipped in &self.skipped {
            skipped.log();
        }
        for error in &self.failures {
            tracing::warn!(
                error = format!("{error:#}"),
                "a startup project did not open"
            );
        }
    }
}

impl SkippedEntry {
    fn log(&self) {
        let reference = &self.reference;
        match &self.reason {
            SkipReason::Paused(id) => tracing::warn!(
                entry = %reference,
                project = %id,
                "skipping a startup project, which is paused"
            ),
            SkipReason::Unknown => tracing::warn!(
                entry = %reference,
                "skipping a startup project, which no project's ID or name matches"
            ),
            SkipReason::Ambiguous(ids) => tracing::warn!(
                entry = %reference,
                projects = project_ids_joined(ids),
                "skipping a startup project whose name several projects share; name one by its ID"
            ),
        }
    }
}

fn project_ids_joined(ids: &[ProjectId]) -> String {
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    ids.join(", ")
}

/// Reads the configured startup projects and opens a scratch session on this machine for each
/// active one: the one `remembered` for the project while this machine runs it, else a new one
/// named after `base` in the project's folder, which `remember` saves as soon as it starts.
pub(super) async fn startup_sessions(
    client: &RpcDesktopClient,
    configuration: &Path,
    local_sessions: &[SessionName],
    base: &ScratchSessionBase,
    remembered: &StartupScratchSessions,
    remember: impl Fn(&StartupScratchSessions) -> anyhow::Result<()>,
) -> StartupSessions {
    let mut startup = StartupSessions::default();
    let mut launch = StartupScratchLaunch::new(remembered, base, local_sessions);
    let entries = match startup_entries(client, configuration).await {
        Ok(entries) => entries,
        Err(error) => {
            startup.report.failures.push(error);
            startup.scratch = launch.kept();
            return startup;
        }
    };
    for entry in entries {
        let project = match startup_project(entry) {
            Ok(project) => project,
            Err(skipped) => {
                startup.report.skipped.push(skipped);
                continue;
            }
        };
        let (session, started) = match launch.reusable(project.id()) {
            Some(session) => (session, false),
            None => match client
                .start_scratch_session_in_directory(base, project.path())
                .await
                .with_context(|| {
                    format!("starting a session in {} at launch", project.display_name())
                }) {
                Ok(session) => (session, true),
                Err(error) => {
                    startup.report.failures.push(error);
                    continue;
                }
            },
        };
        launch.record_opened(project.id().clone(), session.clone());
        if started {
            startup.started = true;
            // Saved at once, so a launch that fails or is cancelled later opens it again rather
            // than starting another.
            if let Err(error) = remember(&launch.kept()) {
                startup.report.failures.push(error.context(format!(
                    "remembering the session started in {}",
                    project.display_name()
                )));
            }
        }
        startup.sessions.push(HostSession::local(session));
    }
    startup.scratch = launch.kept();
    startup
}

/// The configured startup projects, each resolved against every project.
async fn startup_entries(
    client: &RpcDesktopClient,
    configuration: &Path,
) -> anyhow::Result<Vec<QuakeStartupEntry>> {
    let startup_projects = read_quake_startup_projects(configuration)?;
    if startup_projects.as_slice().is_empty() {
        return Ok(Vec::new());
    }
    resolve_quake_startup_projects::execute(startup_projects, client)
        .await
        .context("reading the projects to open at launch")
}

/// The active project an entry names, or why the quake skips the entry.
fn startup_project(entry: QuakeStartupEntry) -> Result<Project, SkippedEntry> {
    let reason = match entry.resolution {
        QuakeStartupResolution::Active(project) => return Ok(*project),
        QuakeStartupResolution::Paused(id) => SkipReason::Paused(id),
        QuakeStartupResolution::Unknown => SkipReason::Unknown,
        QuakeStartupResolution::Ambiguous(ids) => SkipReason::Ambiguous(ids),
    };
    Err(SkippedEntry {
        reference: entry.reference,
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::{project_id, session_name};

    fn entry(project: &str, session: &str) -> StartupScratchSession {
        StartupScratchSession {
            project: project_id(project),
            session: session_name(session),
        }
    }

    fn base() -> ScratchSessionBase {
        ScratchSessionBase::try_new(session_name("quake")).unwrap()
    }

    fn names(sessions: &[&str]) -> Vec<SessionName> {
        sessions.iter().map(|name| session_name(name)).collect()
    }

    #[test]
    fn a_startup_project_reopens_its_remembered_session_only_while_this_machine_runs_it() {
        let remembered = StartupScratchSessions::from_saved([
            entry("MUX", "quake-1"),
            entry("DOC", "quake-2"),
            entry("OWN", "mimux"),
        ]);
        let base = base();
        let running = names(&["quake-1", "mimux"]);
        let launch = StartupScratchLaunch::new(&remembered, &base, &running);
        assert_eq!(
            launch.reusable(&project_id("MUX")),
            Some(session_name("quake-1"))
        );
        assert_eq!(launch.reusable(&project_id("DOC")), None, "quake-2 ended");
        assert_eq!(
            launch.reusable(&project_id("OWN")),
            None,
            "only the quake's own scratch sessions"
        );
        assert_eq!(launch.reusable(&project_id("NEW")), None);
    }

    #[test]
    fn a_launch_opens_one_session_per_project_and_keeps_other_projects_running_sessions() {
        let remembered = StartupScratchSessions::from_saved([
            entry("OLD", "quake"),
            entry("MUX", "quake-1"),
            entry("GON", "quake-3"),
        ]);
        let base = base();
        let running = names(&["quake", "quake-1"]);
        let mut launch = StartupScratchLaunch::new(&remembered, &base, &running);
        launch.record_opened(project_id("DOC"), session_name("quake-1"));
        assert_eq!(
            launch.reusable(&project_id("MUX")),
            None,
            "another project opened quake-1 first"
        );
        launch.record_opened(project_id("MUX"), session_name("quake-2"));
        assert_eq!(
            launch.reusable(&project_id("MUX")),
            Some(session_name("quake-2")),
            "a project listed twice opens its session once"
        );
        assert_eq!(
            launch.kept(),
            StartupScratchSessions::from_saved([
                entry("DOC", "quake-1"),
                entry("MUX", "quake-2"),
                entry("OLD", "quake"),
            ]),
            "GON's session ended"
        );
    }

    #[test]
    fn remembered_sessions_hold_one_entry_per_project_and_session_up_to_the_bound() {
        let saved = StartupScratchSessions::from_saved([
            entry("MUX", "quake"),
            entry("MUX", "quake-1"),
            entry("DOC", "quake"),
        ]);
        assert_eq!(saved.as_slice(), [entry("MUX", "quake")]);

        let many = StartupScratchSessions::from_saved((b'A'..=b'Z').map(|letter| {
            entry(
                &format!("P{}", char::from(letter)),
                &format!("quake-{}", letter - b'A' + 1),
            )
        }));
        assert_eq!(many.as_slice().len(), QUAKE_SESSIONS_MAX);

        let mut saved =
            StartupScratchSessions::from_saved([entry("MUX", "quake"), entry("DOC", "quake-1")]);
        assert!(saved.forget_session(&session_name("quake-1")));
        assert!(!saved.forget_session(&session_name("quake-1")));
        assert_eq!(saved.as_slice(), [entry("MUX", "quake")]);
    }
}
