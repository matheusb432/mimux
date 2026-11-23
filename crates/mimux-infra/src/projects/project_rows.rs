use std::collections::HashMap;

use anyhow::Context as _;
use mimux_models::{
    Project, ProjectAffiliation, ProjectAppearance, ProjectBuildDelivery, ProjectColor,
    ProjectGitRemote, ProjectGroups, ProjectIcon, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectPushNotifications, ProjectQuickReadMode,
    project::{
        terminal_tab_title::ProjectTerminalTabTitle,
        upload_directory::{ProjectUploadDirectory, ProjectUploadDirectoryKind},
    },
    terminal_layout::{ProjectTerminalLayout, TerminalLayoutId},
};

use super::project_encoding::{
    decode_file_ignore_mode, decode_project_status, decode_viewable_extensions,
};

struct ProjectRow {
    project_id: String,
    display_name: String,
    directory: String,
    mux_session_name: String,
    color: Option<String>,
    appearance_icon: String,
    appearance_color_override: Option<String>,
    terminal_layout_id: Option<i64>,
    terminal_tab_title: String,
    viewable_extensions: String,
    quick_read_mode: String,
    file_ignore_mode: String,
    upload_directory_kind: String,
    upload_directory: String,
    push_notifications_enabled: Option<bool>,
    git_remote: Option<String>,
    affiliation: String,
    include_in_full_export: bool,
    build_delivery: String,
    paused_by: Option<String>,
    unmanaged: bool,
}

pub(super) async fn load_projects(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Vec<Project>> {
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for row in sqlx::query!(
        r#"SELECT project_id AS "project_id!", group_name AS "group_name!"
           FROM project_group
           ORDER BY project_id, group_name"#
    )
    .fetch_all(&mut *connection)
    .await
    .context("listing persisted project groups")?
    {
        groups
            .entry(row.project_id)
            .or_default()
            .push(row.group_name);
    }
    sqlx::query_as!(
        ProjectRow,
        r#"
        SELECT
            project_id AS "project_id!",
            display_name AS "display_name!",
            directory AS "directory!",
            mux_session_name AS "mux_session_name!",
            color,
            appearance_icon AS "appearance_icon!",
            appearance_color_override,
            terminal_layout_id,
            terminal_tab_title AS "terminal_tab_title!",
            viewable_extensions AS "viewable_extensions!",
            quick_read_mode AS "quick_read_mode!",
            file_ignore_mode AS "file_ignore_mode!",
            upload_directory_kind AS "upload_directory_kind!",
            upload_directory AS "upload_directory!",
            push_notifications_enabled AS "push_notifications_enabled: bool",
            git_remote,
            affiliation AS "affiliation!",
            include_in_full_export AS "include_in_full_export!: bool",
            build_delivery AS "build_delivery!",
            paused_by,
            unmanaged_at IS NOT NULL AS "unmanaged!: bool"
        FROM project
        ORDER BY project_id
"#
    )
    .fetch_all(connection)
    .await
    .context("listing persisted projects")?
    .into_iter()
    .map(|row| {
        let project_groups = groups.remove(&row.project_id).unwrap_or_default();
        decode_project(row, project_groups)
    })
    .collect()
}

fn decode_project(row: ProjectRow, groups: Vec<String>) -> anyhow::Result<Project> {
    let configured_color = row
        .color
        .map(|value| ProjectColor::try_new(&value))
        .transpose()
        .context("validating stored project color")?;
    let color_override = row
        .appearance_color_override
        .map(|value| ProjectColor::try_new(&value))
        .transpose()
        .context("validating stored project color override")?;
    let icon = ProjectIcon::try_new(row.appearance_icon)
        .context("validating stored project appearance icon")?;
    let appearance_color = ProjectColor::resolve(color_override, configured_color);
    let appearance = if color_override.is_some() {
        ProjectAppearance::with_color_override(icon, appearance_color)
    } else {
        ProjectAppearance::with_inherited_color(icon, appearance_color)
    };
    let appearance = appearance.with_terminal_tab_title(
        ProjectTerminalTabTitle::try_from(row.terminal_tab_title.as_str())
            .context("validating stored terminal tab title")?,
    );
    let viewable_extensions = decode_viewable_extensions(&row.viewable_extensions)?;
    let file_ignore_mode = decode_file_ignore_mode(&row.file_ignore_mode)?;

    Ok(Project::new_with_appearance(
        ProjectId::try_new(row.project_id).context("validating stored project ID")?,
        ProjectName::try_new(row.display_name).context("validating stored project display name")?,
        ProjectMuxSessionName::try_new(row.mux_session_name)
            .context("validating stored project mux session name")?,
        ProjectPath::try_new(row.directory.into())
            .context("validating stored project directory")?,
        configured_color,
        appearance,
        decode_project_status(row.paused_by.as_deref(), row.unmanaged)?,
    )
    .with_git_remote(
        row.git_remote
            .map(ProjectGitRemote::try_new)
            .transpose()
            .context("validating stored project git remote")?,
    )
    .with_affiliation(
        ProjectAffiliation::try_from(row.affiliation.as_str())
            .context("validating stored project affiliation")?,
    )
    .with_groups(ProjectGroups::try_new(groups).context("validating stored project groups")?)
    .with_include_in_full_export(row.include_in_full_export)
    .with_build_delivery(
        ProjectBuildDelivery::try_from(row.build_delivery.as_str())
            .context("validating stored project build delivery")?,
    )
    .with_terminal_layout(decode_terminal_layout(row.terminal_layout_id)?)
    .with_viewable_extensions(viewable_extensions)
    .with_quick_read_mode(
        ProjectQuickReadMode::try_from(row.quick_read_mode.as_str())
            .context("validating stored project quick-read mode")?,
    )
    .with_file_ignore_mode(file_ignore_mode)
    .with_upload_directory(
        ProjectUploadDirectory::try_new(
            ProjectUploadDirectoryKind::try_from(row.upload_directory_kind.as_str())?,
            row.upload_directory,
        )
        .context("validating stored project upload directory")?,
    )
    .with_push_notifications(ProjectPushNotifications::from(
        row.push_notifications_enabled,
    )))
}

fn decode_terminal_layout(id: Option<i64>) -> anyhow::Result<ProjectTerminalLayout> {
    Ok(id
        .map(TerminalLayoutId::try_new)
        .transpose()
        .context("decoding project terminal layout")?
        .map_or_else(
            ProjectTerminalLayout::default,
            ProjectTerminalLayout::selected,
        ))
}
