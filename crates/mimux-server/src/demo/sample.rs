//! The demo's sample workspace: its files, configuration, and the records its server starts from.

mod files;

use std::path::Path;

use anyhow::Context as _;
use mimux_application::{
    agents::{
        open_agent_store::{self, OpenAgentStore},
        save_agent_threads::{self, SaveAgentThreads},
    },
    connections::issue_pairing::{self, IssuePairing},
    profiles::{
        create_profile::{self, CreateProfile},
        set_active_profile::{self, SetActiveProfile},
    },
    projects::create_project::{self, CreateProject},
    system_settings::set_terminal_shell_lifecycle::{self, SetTerminalShellLifecycle},
};
use mimux_models::{
    NewProject, ProfileName, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    SessionName, TerminalShellLifecycle,
    agents::{
        AgentActivity, AgentActivityRevision, AgentContextUse, AgentConversationId, AgentHarness,
        AgentHostName, AgentOwnerEpoch, AgentPending, AgentStep, AgentSubagents, AgentTaskIds,
        AgentText, AgentThread, AgentThreadEnd, AgentThreadEndReason, AgentThreadKey,
        AgentThreadVersion, AgentTime, AgentToolName, AgentTurnEnding, AgentWorkingDirectory,
    },
    connections::{ConnectionOrigin, PairingGrant},
    terminal_activity::TerminalPaneId,
};

use super::layout::DemoLayout;

/// The name the demo's configuration gives its machine.
const MACHINE_NAME: &str = "demo";
const PROFILE_NAME: &str = "Demo";
const MICROS_PER_MINUTE: i64 = 60_000_000;

/// One sample project, with the folder name its session takes too.
struct SampleProject {
    id: &'static str,
    name: &'static str,
    folder: &'static str,
    files: &'static [(&'static str, &'static str)],
}

const SAMPLE_PROJECTS: [SampleProject; 2] = [
    SampleProject {
        id: "TODO",
        name: "Todo app",
        folder: "todo-app",
        files: files::TODO_APP,
    },
    SampleProject {
        id: "WEB",
        name: "Website",
        folder: "website",
        files: files::WEBSITE,
    },
];

/// Writes the sample files into `layout` and the sample records into the database its server
/// opens.
pub(super) async fn prepare(layout: &DemoLayout) -> anyhow::Result<()> {
    write_files(layout)?;
    let database_path = database_path(layout);
    if let Some(directory) = database_path.parent() {
        std::fs::create_dir_all(directory).context("creating the demo's data folder")?;
    }
    let migration = mimux_infra::db::build_migration_pool(&database_path).await?;
    mimux_infra::db::migrate_database(&database_path, &migration).await?;
    migration.close().await;
    let pool = mimux_infra::db::build_runtime_pool(&database_path).await?;
    let seeded = seed(&pool, layout).await;
    pool.close().await;
    seeded
}

/// Issues the one-use code whose link pairs a browser at `origin`, the address the demo's server
/// reported, in the database that server serves.
pub(super) async fn issue_pairing(
    layout: &DemoLayout,
    origin: &ConnectionOrigin,
) -> anyhow::Result<PairingGrant> {
    let pool = mimux_infra::db::build_runtime_pool(&database_path(layout)).await?;
    let issued = issue_pairing_code(&pool, origin).await;
    pool.close().await;
    issued
}

fn database_path(layout: &DemoLayout) -> std::path::PathBuf {
    mimux_infra::db::database_path_in(layout.application_data_root().as_path())
}

fn write_files(layout: &DemoLayout) -> anyhow::Result<()> {
    write(&layout.config_file(), &files::config(MACHINE_NAME))?;
    for (path, contents) in files::HOME {
        write(&layout.home().join(path), contents)?;
    }
    for project in &SAMPLE_PROJECTS {
        let folder = layout.projects().join(project.folder);
        for (path, contents) in project.files {
            write(&folder.join(path), contents)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let tailscale = layout.tool_stand_ins().join("tailscale");
        write(&tailscale, files::TAILSCALE_STAND_IN)?;
        std::fs::set_permissions(&tailscale, std::fs::Permissions::from_mode(0o755))
            .context("making the Tailscale stand-in executable")?;
    }
    Ok(())
}

fn write(path: &Path, contents: &str) -> anyhow::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;
    }
    std::fs::write(path, contents).with_context(|| format!("writing {}", path.display()))
}

async fn seed(pool: &sqlx::SqlitePool, layout: &DemoLayout) -> anyhow::Result<()> {
    let db = mimux_infra::app_db::SqliteAppDb::new(pool.clone());
    let mut connection = pool
        .acquire()
        .await
        .context("opening the demo's database")?;
    set_terminal_shell_lifecycle::execute(
        SetTerminalShellLifecycle {
            terminal_shell_lifecycle: TerminalShellLifecycle::Shell,
        },
        &mut connection,
    )
    .await
    .context("choosing direct shells")?;
    let profile_id = create_profile::execute(
        CreateProfile {
            profile_name: ProfileName::try_new(PROFILE_NAME.to_owned())?,
        },
        &mut connection,
    )
    .await
    .context("creating the sample profile")?;
    for project in &SAMPLE_PROJECTS {
        create_project::execute(
            CreateProject {
                profile_id: Some(profile_id),
                project: new_project(layout, project)?,
            },
            &db,
        )
        .await
        .with_context(|| format!("creating the sample project {}", project.name))?;
    }
    set_active_profile::execute(SetActiveProfile { profile_id }, &mut connection)
        .await
        .context("activating the sample profile")?;
    drop(connection);
    save_threads(&db, layout).await
}

fn new_project(layout: &DemoLayout, project: &SampleProject) -> anyhow::Result<NewProject> {
    Ok(NewProject::new(
        ProjectId::try_new(project.id.to_owned())?,
        ProjectName::try_new(project.name.to_owned())?,
        ProjectPath::try_new(layout.projects().join(project.folder))?,
        ProjectMuxSessionName::try_new(project.folder.to_owned())?,
    ))
}

/// Saves the sample agents in the agent store, which the server restores when it starts.
async fn save_threads(
    db: &mimux_infra::app_db::SqliteAppDb,
    layout: &DemoLayout,
) -> anyhow::Result<()> {
    let host = AgentHostName::try_new(MACHINE_NAME.to_owned())?;
    let now = AgentTime::from_unix_micros(i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_micros(),
    )?);
    open_agent_store::execute(
        OpenAgentStore {
            host: host.clone(),
            fresh_incarnation: mimux_infra::agent_threads::random_incarnation()?,
            now,
        },
        db,
    )
    .await
    .context("opening the agent store")?;
    let threads = sample_threads(layout, now)?;
    save_agent_threads::execute(SaveAgentThreads { host, threads }, db)
        .await
        .context("saving the sample agents")?;
    Ok(())
}

/// The sample agents: one asks to run the tests, another works beside it, a third finished its
/// turn, and a fourth left a change to review.
fn sample_threads(layout: &DemoLayout, now: AgentTime) -> anyhow::Result<Vec<AgentThread>> {
    let minutes_ago =
        |minutes: i64| AgentTime::from_unix_micros(now.unix_micros() - minutes * MICROS_PER_MINUTE);
    let permission = AgentActivity::Waiting(AgentPending::Permission(AgentStep {
        tool: AgentToolName::try_new("Bash".to_owned())?,
        summary: Some(AgentText::try_new("cargo test".to_owned())?),
    }));
    let mut threads = vec![
        sample_thread(
            layout,
            SampleThread {
                harness: AgentHarness::ClaudeCode,
                folder: "todo-app",
                pane: 1,
                title: "Add due dates to tasks",
                activity: permission,
                started: minutes_ago(9),
                changed: minutes_ago(1),
                context_percent: 42,
            },
        )?,
        sample_thread(
            layout,
            SampleThread {
                harness: AgentHarness::Codex,
                folder: "todo-app",
                pane: 2,
                title: "Sort the list by due date",
                activity: AgentActivity::Working,
                started: minutes_ago(3),
                changed: minutes_ago(3),
                context_percent: 18,
            },
        )?,
        sample_thread(
            layout,
            SampleThread {
                harness: AgentHarness::ClaudeCode,
                folder: "website",
                pane: 3,
                title: "Write the landing page copy",
                activity: AgentActivity::Done(Some(AgentTurnEnding::Answered)),
                started: minutes_ago(14),
                changed: minutes_ago(5),
                context_percent: 27,
            },
        )?,
    ];
    let mut reviewed = sample_thread(
        layout,
        SampleThread {
            harness: AgentHarness::ClaudeCode,
            folder: "website",
            pane: 4,
            title: "Fix the broken footer links",
            activity: AgentActivity::Working,
            started: minutes_ago(52),
            changed: minutes_ago(40),
            context_percent: 64,
        },
    )?;
    reviewed.ended = Some(AgentThreadEnd {
        at: minutes_ago(38),
        reason: AgentThreadEndReason::PaneClosed,
    });
    threads.push(reviewed);
    Ok(threads)
}

struct SampleThread {
    harness: AgentHarness,
    folder: &'static str,
    pane: u32,
    title: &'static str,
    activity: AgentActivity,
    started: AgentTime,
    changed: AgentTime,
    context_percent: u8,
}

fn sample_thread(layout: &DemoLayout, sample: SampleThread) -> anyhow::Result<AgentThread> {
    let folder = layout.projects().join(sample.folder);
    Ok(AgentThread {
        key: AgentThreadKey {
            harness: sample.harness,
            conversation: AgentConversationId::try_new(format!(
                "demo-conversation-{}",
                sample.pane
            ))?,
        },
        owner: AgentHostName::try_new(MACHINE_NAME.to_owned())?,
        version: AgentThreadVersion {
            owner_epoch: AgentOwnerEpoch::new(1),
            activity_revision: AgentActivityRevision::new(1),
        },
        session: Some(SessionName::try_new(sample.folder.to_owned())?),
        pane: TerminalPaneId::new(sample.pane),
        working_directory: Some(AgentWorkingDirectory::try_new(
            folder.to_string_lossy().into_owned(),
        )?),
        claude_home: None,
        title: Some(AgentText::try_new(sample.title.to_owned())?),
        tasks: AgentTaskIds::default(),
        activity: sample.activity,
        typed_answer: None,
        turn_started_at: Some(sample.started),
        activity_changed_at: sample.changed,
        reported_at: sample.changed,
        context: Some(
            AgentContextUse::try_new(sample.context_percent)
                .map_err(|_| anyhow::anyhow!("a sample context use is a percentage"))?,
        ),
        context_tokens: None,
        subagents: AgentSubagents::default(),
        first_seen_at: sample.started,
        ended: None,
    })
}

async fn issue_pairing_code(
    pool: &sqlx::SqlitePool,
    origin: &ConnectionOrigin,
) -> anyhow::Result<PairingGrant> {
    let credential = mimux_infra::connections::generate_pairing_credential()?;
    let now_seconds = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs(),
    )?;
    let expires_at = issue_pairing::execute(
        IssuePairing {
            credential_hash: mimux_infra::connections::pairing_credential_hash(&credential),
            origin: origin.clone(),
            passcode: None,
            now_seconds,
        },
        pool,
    )
    .await
    .context("issuing the pairing code")?;
    Ok(PairingGrant {
        origin: origin.clone(),
        credential,
        expires_at_unix_seconds: expires_at,
    })
}
