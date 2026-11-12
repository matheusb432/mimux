//! The projects the quake opens at launch, which Mimux's configuration lists under
//! `[quake] startup_projects` and the quake reads once, when it starts.

use std::path::Path;

use anyhow::Context as _;
use mimux_application::ghostty::{
    ports::DesktopClient as _,
    resolve_quake_startup_projects::{self, QuakeStartupEntry, QuakeStartupResolution},
};
use mimux_client::local_server::quake::read_quake_startup_projects;
use mimux_models::{HostSession, Project, ProjectId, ProjectReference, SessionName};

use crate::desktop::client::RpcDesktopClient;

/// The configured startup projects' sessions on this machine, in configuration order, whether
/// opening them started any, and why any did not open.
#[derive(Default)]
pub(super) struct StartupSessions {
    pub(super) sessions: Vec<HostSession>,
    /// Whether a session was started, which changed what this machine runs.
    pub(super) started: bool,
    pub(super) report: StartupReport,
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

/// Reads the configured startup projects and opens each active one's session on this machine,
/// attaching it when it runs and otherwise starting it in its project's folder.
pub(super) async fn startup_sessions(
    client: &RpcDesktopClient,
    configuration: &Path,
    local_sessions: &[SessionName],
) -> StartupSessions {
    let mut startup = StartupSessions::default();
    let entries = match startup_entries(client, configuration).await {
        Ok(entries) => entries,
        Err(error) => {
            startup.report.failures.push(error);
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
        let session = HostSession::local(SessionName::from(project.mux_session_name().clone()));
        if !local_sessions.contains(session.name()) {
            if let Err(error) = client
                .ensure_session(&session)
                .await
                .with_context(|| format!("starting {session} at launch"))
            {
                startup.report.failures.push(error);
                continue;
            }
            startup.started = true;
        }
        startup.sessions.push(session);
    }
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
        QuakeStartupResolution::Active(project) => return Ok(project),
        QuakeStartupResolution::Paused(id) => SkipReason::Paused(id),
        QuakeStartupResolution::Unknown => SkipReason::Unknown,
        QuakeStartupResolution::Ambiguous(ids) => SkipReason::Ambiguous(ids),
    };
    Err(SkippedEntry {
        reference: entry.reference,
        reason,
    })
}
