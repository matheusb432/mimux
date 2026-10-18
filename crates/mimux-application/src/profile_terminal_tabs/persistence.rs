use anyhow::Context as _;
use mimux_models::{
    HostSession, ProfileId, ProfileTerminalTab, ProfileTerminalTabs, ProjectId,
    ProjectMuxSessionName, RemoteHost, SessionName, find_project_session_owner,
};
use sqlx::Row as _;

pub(super) struct ManagedProjectSession {
    pub(super) project_id: ProjectId,
}

pub(super) async fn load_tabs(
    connection: &mut sqlx::SqliteConnection,
    profile_id: ProfileId,
) -> anyhow::Result<Option<ProfileTerminalTabs>> {
    let rows = sqlx::query(
        r"
        SELECT
            project_terminal_tab.project_id,
            project_terminal_tab.host,
            project_terminal_tab.session_name,
            profile_project.position,
            project.mux_session_name
        FROM project_terminal_tab
        JOIN profile_project
          ON profile_project.project_id = project_terminal_tab.project_id
        JOIN project ON project.project_id = project_terminal_tab.project_id
        WHERE profile_project.profile_id = ?1
          AND profile_project.position IS NOT NULL
          AND project.paused_at IS NULL
        UNION ALL
        SELECT NULL, NULL, NULL, NULL, NULL FROM profile
        WHERE profile.profile_id = ?1
        ",
    )
    .bind(profile_id.as_ref())
    .fetch_all(&mut *connection)
    .await
    .context("reading profile terminal tabs")?;
    if rows.is_empty() {
        return Ok(None);
    }

    let mut ordered_tabs = Vec::with_capacity(rows.len());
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
        let index = canonical.session_index(&session_name).with_context(|| {
            format!("stored terminal session {session_name} is not managed by project {project_id}")
        })?;
        let position = row
            .try_get::<i64, _>("position")
            .context("decoding terminal project position")?;
        let session = match row.try_get::<Option<String>, _>("host")? {
            Some(host) => HostSession::remote(
                RemoteHost::try_new(host).context("validating stored terminal host")?,
                session_name,
            ),
            None => HostSession::local(session_name),
        };
        ordered_tabs.push((
            position,
            index,
            ProfileTerminalTab::new(project_id, session),
        ));
    }
    // A project's tabs on this machine come first, then each host's by name.
    ordered_tabs.sort_by(
        |(position, index, tab), (other_position, other_index, other)| {
            let host = tab.session().host().map(AsRef::<str>::as_ref);
            let other_host = other.session().host().map(AsRef::<str>::as_ref);
            (position, host.is_some(), host, index).cmp(&(
                other_position,
                other_host.is_some(),
                other_host,
                other_index,
            ))
        },
    );
    let tabs = ordered_tabs.into_iter().map(|(_, _, tab)| tab).collect();

    ProfileTerminalTabs::try_new(profile_id, tabs)
        .context("validating stored profile terminal tabs")
        .map(Some)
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
        WHERE project.paused_at IS NULL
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
