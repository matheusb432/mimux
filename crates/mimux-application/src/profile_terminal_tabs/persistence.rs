use anyhow::Context as _;
use mimux_models::{
    HostSession, MachineName, ProfileId, ProfileTerminalTab, ProfileTerminalTabs, ProjectId,
    ProjectMuxSessionName, RemoteHost, SessionName, find_project_session_owner,
};
use sqlx::Row as _;

pub(super) struct ManagedProjectSession {
    pub(super) project_id: ProjectId,
}

/// Reads a profile's tabs in its project order, each project's in their stored order, `local`'s
/// with no host.
pub(super) async fn load_tabs(
    connection: &mut sqlx::SqliteConnection,
    profile_id: ProfileId,
    local: &MachineName,
) -> anyhow::Result<Option<ProfileTerminalTabs>> {
    let rows = sqlx::query(
        r"
        SELECT
            project_terminal_tab.project_id,
            project_terminal_tab.host,
            project_terminal_tab.session_name,
            profile_project.position AS project_position,
            project_terminal_tab.position AS tab_position,
            project.mux_session_name
        FROM project_terminal_tab
        JOIN profile_project
          ON profile_project.project_id = project_terminal_tab.project_id
        JOIN project ON project.project_id = project_terminal_tab.project_id
        WHERE profile_project.profile_id = ?1
          AND profile_project.position IS NOT NULL
          AND project.paused_at IS NULL AND project.unmanaged_at IS NULL
        UNION ALL
        SELECT NULL, NULL, NULL, NULL, NULL, NULL FROM profile
        WHERE profile.profile_id = ?1
        ORDER BY project_position, tab_position
        ",
    )
    .bind(profile_id.as_ref())
    .fetch_all(&mut *connection)
    .await
    .context("reading profile terminal tabs")?;
    if rows.is_empty() {
        return Ok(None);
    }

    let mut tabs = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(project_id) = row.try_get::<Option<String>, _>("project_id")? else {
            continue;
        };
        let project_id =
            ProjectId::try_new(project_id).context("validating stored terminal project ID")?;
        let session_name = SessionName::try_new(row.try_get::<String, _>("session_name")?)
            .context("validating stored terminal session name")?;
        let canonical =
            ProjectMuxSessionName::try_new(row.try_get::<String, _>("mux_session_name")?)
                .context("validating stored project session name")?;
        anyhow::ensure!(
            canonical.session_index(&session_name).is_some(),
            "stored terminal session {session_name} is not managed by project {project_id}"
        );
        let session = decode_host_session(row.try_get("host")?, session_name, local)?;
        tabs.push(ProfileTerminalTab::new(project_id, session));
    }

    ProfileTerminalTabs::try_new(profile_id, tabs)
        .context("validating stored profile terminal tabs")
        .map(Some)
}

/// Reads a project's tabs in their stored order, `local`'s with no host.
pub(super) async fn load_project_tab_sessions(
    connection: &mut sqlx::SqliteConnection,
    project_id: &ProjectId,
    local: &MachineName,
) -> anyhow::Result<Vec<HostSession>> {
    let rows = sqlx::query(
        "SELECT host, session_name FROM project_terminal_tab \
         WHERE project_id = ?1 ORDER BY position",
    )
    .bind(project_id.as_ref())
    .fetch_all(connection)
    .await
    .context("reading project terminal tab order")?;
    rows.into_iter()
        .map(|row| {
            let session_name = SessionName::try_new(row.try_get::<String, _>("session_name")?)
                .context("validating stored terminal session name")?;
            decode_host_session(row.try_get("host")?, session_name, local)
        })
        .collect()
}

/// Stores `sessions`, every tab of the project, in that order; those with no host run on `local`.
pub(super) async fn store_project_tab_order(
    connection: &mut sqlx::SqliteConnection,
    project_id: &ProjectId,
    sessions: &[HostSession],
    local: &MachineName,
) -> anyhow::Result<()> {
    // Positions are unique within a project and checked row by row, so the tabs first move past
    // every position in use before taking their new ones.
    let position_offset = sqlx::query_scalar::<_, i64>(
        "SELECT ifnull(max(position) + 1, 0) FROM project_terminal_tab WHERE project_id = ?1",
    )
    .bind(project_id.as_ref())
    .fetch_one(&mut *connection)
    .await
    .context("reading the highest project terminal tab position")?;
    sqlx::query("UPDATE project_terminal_tab SET position = position + ?2 WHERE project_id = ?1")
        .bind(project_id.as_ref())
        .bind(position_offset)
        .execute(&mut *connection)
        .await
        .context("moving project terminal tabs past their positions")?;
    for (position, session) in sessions.iter().enumerate() {
        let position = i64::try_from(position).context("converting terminal tab position")?;
        let updated = sqlx::query(
            "UPDATE project_terminal_tab SET position = ?4 \
             WHERE project_id = ?1 AND host = ?2 AND session_name = ?3",
        )
        .bind(project_id.as_ref())
        .bind(session.machine(local).as_ref())
        .bind(session.name().as_ref())
        .bind(position)
        .execute(&mut *connection)
        .await
        .context("storing a project terminal tab position")?
        .rows_affected();
        anyhow::ensure!(
            updated == 1,
            "project {project_id} has no terminal tab for {session}"
        );
    }
    Ok(())
}

/// A stored tab names the machine that runs its session; one that names none predates the
/// server adopting this machine's name and is this machine's.
fn decode_host_session(
    host: Option<String>,
    session_name: SessionName,
    local: &MachineName,
) -> anyhow::Result<HostSession> {
    Ok(match host {
        Some(host) => HostSession::on_machine(
            RemoteHost::try_new(host).context("validating stored terminal host")?,
            session_name,
            local,
        ),
        None => HostSession::local(session_name),
    })
}

pub(super) async fn resolve_managed_project_session(
    connection: &mut sqlx::SqliteConnection,
    profile_id: ProfileId,
    session_name: &SessionName,
) -> anyhow::Result<Option<ManagedProjectSession>> {
    let rows = sqlx::query(
        r"
        SELECT project.project_id, project.mux_session_name
        FROM project
        WHERE project.paused_at IS NULL AND project.unmanaged_at IS NULL
        ORDER BY project.project_id
        ",
    )
    .fetch_all(&mut *connection)
    .await
    .context("reading managed project terminal sessions")?;

    let mut projects = Vec::with_capacity(rows.len());
    for row in rows {
        let project_id = ProjectId::try_new(row.try_get::<String, _>("project_id")?)
            .context("validating managed terminal project ID")?;
        let canonical =
            ProjectMuxSessionName::try_new(row.try_get::<String, _>("mux_session_name")?)
                .context("validating managed project session name")?;
        projects.push((project_id, canonical));
    }

    let Some(((project_id, _), _)) =
        find_project_session_owner(&projects, session_name, |(_, canonical)| canonical)
    else {
        return Ok(None);
    };
    let belongs_to_profile = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM profile_project \
         WHERE profile_id = ?1 AND project_id = ?2 AND position IS NOT NULL)",
    )
    .bind(profile_id.as_ref())
    .bind(project_id.as_ref())
    .fetch_one(connection)
    .await
    .context("checking managed terminal project membership")?;
    Ok(belongs_to_profile.then(|| ManagedProjectSession {
        project_id: project_id.clone(),
    }))
}

pub(super) async fn profile_exists(
    connection: &mut sqlx::SqliteConnection,
    profile_id: ProfileId,
) -> anyhow::Result<bool> {
    sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM profile WHERE profile_id = ?1)")
        .bind(profile_id.as_ref())
        .fetch_one(connection)
        .await
        .context("checking profile terminal tab ownership")
}
