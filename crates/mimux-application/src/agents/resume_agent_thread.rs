use std::{path::Path, sync::Arc};

use mimux_models::{
    Project, ProjectMuxSessionName, ProjectPath, ScratchSessionBase, SessionName,
    TerminalMultiplexer, TerminalShellLifecycle,
    agents::{
        AgentHostName, AgentResumeCommand, AgentResumedSession, AgentResumedSessionKind,
        AgentThread, AgentThreadKey, AgentWorkingDirectory,
    },
    find_project_session_owner,
};
use thiserror::Error;

use crate::{
    agents::agent_thread_store::AgentThreadReadStore as _,
    ports::{
        AgentInputClient, FileSystemErrorKind, FileSystemProbe, TerminalClient,
        TerminalClientError,
        app_db::{AppDb, AppDbReadTransaction as _},
    },
    projects::project_store::ProjectReadStore as _,
    terminal::{
        SESSION_CREATION_ATTEMPTS_MAX, SessionCreationError, create_first_free_session,
        live_session_names,
    },
};

#[derive(Debug)]
pub struct ResumeAgentThread {
    /// This machine, which must own the thread.
    pub host: AgentHostName,
    pub thread: AgentThreadKey,
}

#[derive(Debug, Error)]
pub enum ResumeAgentThreadError {
    #[error("no row of the agent thread is known here")]
    NotFound,
    #[error("{0} owns the agent thread, so its Mimux resumes it")]
    OwnedElsewhere(AgentHostName),
    #[error("the agent thread is running, or resuming already")]
    Live,
    #[error("the agent thread records no working directory")]
    NoWorkingDirectory,
    #[error("the agent thread's directory {0} no longer exists")]
    DirectoryGone(AgentWorkingDirectory),
    #[error("resuming an agent thread requires the tmux lifecycle")]
    UnsupportedLifecycle,
    #[error("other sessions took every name tried for the resumed thread")]
    NamesTaken,
    #[error("creating the resumed thread's session")]
    Terminal(#[source] TerminalClientError),
    #[error("terminal worker failed")]
    Worker(#[source] tokio::task::JoinError),
    #[error("typing the resume command into session {session}")]
    Typing {
        session: SessionName,
        #[source]
        source: anyhow::Error,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// This machine's agent threads, as far as resuming one needs.
pub trait ResumableAgentThreads: Send + Sync + 'static {
    /// Claims the thread for one resume, unless its agent runs or another resume claimed it
    /// recently enough that its agent may not have reported yet.
    fn claim_resume(&self, thread: &AgentThreadKey) -> bool;

    /// Lets go of a claim whose resume failed, so the owner can retry at once.
    fn release_resume(&self, thread: &AgentThreadKey);
}

/// Takes up a thread of this machine whose agent no longer runs: starts a session in its
/// directory and types the command that resumes its conversation there, whose start revives the
/// thread under its key. The session takes the thread's last session name when nothing runs
/// under it, else the lowest free name of the project that owns that name or the directory, else
/// a free name of the scratch family of its last session or of its harness.
#[cqrsy::command]
pub async fn execute(
    command: ResumeAgentThread,
    db: &impl AppDb,
    lifecycle: &TerminalShellLifecycle,
    terminal: Arc<dyn TerminalClient>,
    file_system: &impl FileSystemProbe,
    threads: &impl ResumableAgentThreads,
    input: &impl AgentInputClient,
) -> Result<AgentResumedSession, ResumeAgentThreadError> {
    let ResumeAgentThread { host, thread } = command;
    let mut read = db.begin_read().await?;
    let stored = db.agent_threads().thread(&thread, &mut read).await?;
    read.end().await?;
    let thread = stored.ok_or(ResumeAgentThreadError::NotFound)?.thread;
    if thread.owner != host {
        return Err(ResumeAgentThreadError::OwnedElsewhere(thread.owner));
    }
    let directory = thread
        .working_directory
        .clone()
        .ok_or(ResumeAgentThreadError::NoWorkingDirectory)?;
    let gone = || ResumeAgentThreadError::DirectoryGone(directory.clone());
    match file_system.metadata(Path::new(directory.as_ref())) {
        Ok(metadata) if metadata.is_dir => {}
        Ok(_) => return Err(gone()),
        Err(error) if error.kind == FileSystemErrorKind::NotFound => return Err(gone()),
        Err(error) => return Err(anyhow::Error::new(error).into()),
    }
    let session_directory = ProjectPath::try_new(directory.as_ref().into()).map_err(|_| gone())?;
    if !matches!(
        lifecycle,
        TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux)
    ) {
        return Err(ResumeAgentThreadError::UnsupportedLifecycle);
    }

    let projects = db.projects().list(db).await?;
    let active_projects: Vec<_> = projects
        .iter()
        .filter(|project| project.is_active())
        .collect();
    if !threads.claim_resume(&thread.key) {
        return Err(ResumeAgentThreadError::Live);
    }
    let resumed = start_session(
        &thread,
        &active_projects,
        session_directory,
        terminal,
        input,
    )
    .await;
    if resumed.is_err() {
        threads.release_resume(&thread.key);
    }
    resumed
}

/// Starts the resumed thread's session under the first free name it may take, and types the
/// command that resumes its conversation.
async fn start_session(
    thread: &AgentThread,
    active_projects: &[&Project],
    directory: ProjectPath,
    terminal: Arc<dyn TerminalClient>,
    input: &impl AgentInputClient,
) -> Result<AgentResumedSession, ResumeAgentThreadError> {
    let live = live_session_names(&terminal).await?;
    let candidates = session_candidates(thread, active_projects, &live);
    let session = create_first_free_session(&terminal, candidates, &directory)
        .await?
        .ok_or(ResumeAgentThreadError::NamesTaken)?;
    input
        .send_resume_command(&session, &AgentResumeCommand::from_thread(thread))
        .await
        .map_err(|source| ResumeAgentThreadError::Typing {
            session: session.clone(),
            source,
        })?;
    Ok(AgentResumedSession {
        kind: session_kind(active_projects, &session),
        session,
    })
}

/// Whether clients open `session` as a project's tab or as a scratch session.
fn session_kind(active_projects: &[&Project], session: &SessionName) -> AgentResumedSessionKind {
    match find_project_session_owner(active_projects, session, canonical_name) {
        Some(_) => AgentResumedSessionKind::Project,
        None => AgentResumedSessionKind::Scratch,
    }
}

impl From<SessionCreationError> for ResumeAgentThreadError {
    fn from(error: SessionCreationError) -> Self {
        match error {
            SessionCreationError::Terminal(error) => Self::Terminal(error),
            SessionCreationError::Worker(error) => Self::Worker(error),
        }
    }
}

fn canonical_name<'a>(project: &'a &Project) -> &'a ProjectMuxSessionName {
    project.mux_session_name()
}

/// The sessions a resumed thread may take, most wanted first, at most
/// [`SESSION_CREATION_ATTEMPTS_MAX`], none of which `live` runs.
fn session_candidates(
    thread: &AgentThread,
    active_projects: &[&Project],
    live: &[SessionName],
) -> Vec<SessionName> {
    let owner = |name: &SessionName| {
        find_project_session_owner(active_projects, name, canonical_name)
            .map(|(project, _)| *project)
    };
    let mut candidates: Vec<SessionName> = thread
        .session
        .iter()
        .filter(|name| !live.contains(name))
        .cloned()
        .collect();
    let project = thread
        .session
        .as_ref()
        .and_then(owner)
        .or_else(|| directory_owner(thread.working_directory.as_ref()?, active_projects));
    if let Some(project) = project {
        candidates.extend(project.mux_session_name().free_session_names(
            active_projects,
            canonical_name,
            live,
            SESSION_CREATION_ATTEMPTS_MAX,
        ));
    } else if let Some(base) = thread
        .session
        .as_ref()
        .and_then(ScratchSessionBase::family_of)
        .or_else(|| harness_base(thread))
    {
        candidates.extend(base.free_session_names(
            active_projects,
            canonical_name,
            live,
            SESSION_CREATION_ATTEMPTS_MAX,
        ));
    }
    let mut unique: Vec<SessionName> = Vec::new();
    for name in candidates {
        if unique.len() == SESSION_CREATION_ATTEMPTS_MAX {
            break;
        }
        if !unique.contains(&name) {
            unique.push(name);
        }
    }
    unique
}

/// The deepest active project whose directory is `directory` or holds it.
fn directory_owner<'a>(
    directory: &AgentWorkingDirectory,
    active_projects: &[&'a Project],
) -> Option<&'a Project> {
    let directory = Path::new(directory.as_ref());
    active_projects
        .iter()
        .filter(|project| directory.starts_with(project.path().as_path()))
        .max_by_key(|project| project.path().as_path().components().count())
        .copied()
}

/// The scratch family named after the thread's harness command, such as `claude`.
fn harness_base(thread: &AgentThread) -> Option<ScratchSessionBase> {
    SessionName::try_new(thread.key.harness.command().to_owned())
        .ok()
        .and_then(|name| ScratchSessionBase::try_new(name).ok())
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectId, ProjectMuxSessionName, ProjectName, ProjectStatus,
        agents::{
            AgentActivity, AgentConversationId, AgentHarness, AgentOwnerEpoch, AgentSubagents,
            AgentTaskIds, AgentThreadVersion, AgentTime,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn project(id: &str, canonical: &str, path: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(canonical.to_owned()).unwrap(),
            ProjectPath::try_new(path.into()).unwrap(),
            None,
            ProjectStatus::Active,
        )
    }

    fn thread(session_name: Option<&str>, directory: &str) -> AgentThread {
        let at = AgentTime::from_unix_micros(1);
        AgentThread {
            key: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("c-1".to_owned()).unwrap(),
            },
            owner: AgentHostName::try_new("tower".to_owned()).unwrap(),
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(1),
                ..AgentThreadVersion::default()
            },
            session: session_name.map(session),
            pane: TerminalPaneId::new(1),
            working_directory: AgentWorkingDirectory::try_new(directory.to_owned()).ok(),
            claude_home: None,
            title: None,
            tasks: AgentTaskIds::default(),
            activity: AgentActivity::Done(None),
            typed_answer: None,
            turn_started_at: None,
            activity_changed_at: at,
            reported_at: at,
            context: None,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: at,
            ended: None,
        }
    }

    fn chosen(
        thread: &AgentThread,
        projects: &[Project],
        live: &[&str],
    ) -> Vec<(String, AgentResumedSessionKind)> {
        let active: Vec<_> = projects.iter().collect();
        let live: Vec<_> = live.iter().map(|name| session(name)).collect();
        session_candidates(thread, &active, &live)
            .into_iter()
            .map(|session| (session.to_string(), session_kind(&active, &session)))
            .collect()
    }

    #[test]
    fn a_thread_takes_its_last_session_back_while_nothing_runs_under_it() {
        let projects = [project("ORC", "orchard", "/work/orchard")];
        let names = chosen(
            &thread(Some("orchard-2"), "/work/orchard"),
            &projects,
            &["orchard"],
        );
        assert_eq!(
            names[0],
            ("orchard-2".to_owned(), AgentResumedSessionKind::Project)
        );
        let names = chosen(&thread(Some("sketch"), "/home/ana"), &projects, &[]);
        assert_eq!(
            names[0],
            ("sketch".to_owned(), AgentResumedSessionKind::Scratch)
        );
    }

    #[test]
    fn a_taken_session_gives_way_to_the_lowest_free_name_of_the_project_owning_it() {
        let projects = [
            project("ORC", "orchard", "/work/orchard"),
            project("ORX", "orchard-1", "/work/other"),
        ];
        assert_eq!(
            chosen(
                &thread(Some("orchard-3"), "/elsewhere"),
                &projects,
                &["orchard-3", "orchard", "orchard-2"],
            ),
            [
                ("orchard-4".to_owned(), AgentResumedSessionKind::Project),
                ("orchard-5".to_owned(), AgentResumedSessionKind::Project),
                ("orchard-6".to_owned(), AgentResumedSessionKind::Project),
                ("orchard-7".to_owned(), AgentResumedSessionKind::Project),
            ]
        );
    }

    #[test]
    fn a_thread_outside_any_session_name_goes_to_the_deepest_project_holding_its_directory() {
        let projects = [
            project("WRK", "work", "/work"),
            project("ORC", "orchard", "/work/orchard"),
        ];
        let names = chosen(
            &thread(Some("loose"), "/work/orchard/src"),
            &projects,
            &["loose", "orchard"],
        );
        assert_eq!(
            names[0],
            ("orchard-1".to_owned(), AgentResumedSessionKind::Project)
        );
        let names = chosen(&thread(None, "/work/orchardist"), &projects, &[]);
        assert_eq!(
            names[0],
            ("work".to_owned(), AgentResumedSessionKind::Project)
        );
    }

    #[test]
    fn a_thread_outside_every_project_takes_a_scratch_name_of_its_family_or_harness() {
        let projects = [project("ORC", "orchard", "/work/orchard")];
        assert_eq!(
            chosen(
                &thread(Some("quake-2"), "/home/ana"),
                &projects,
                &["quake-2", "quake"]
            )[0],
            ("quake-1".to_owned(), AgentResumedSessionKind::Scratch)
        );
        assert_eq!(
            chosen(&thread(None, "/home/ana"), &projects, &["claude"])[0],
            ("claude-1".to_owned(), AgentResumedSessionKind::Scratch)
        );
        assert_eq!(
            chosen(
                &thread(Some("scratch-orchard"), "/home/ana"),
                &projects,
                &["scratch-orchard"],
            )[0],
            ("claude".to_owned(), AgentResumedSessionKind::Scratch)
        );
    }
}
