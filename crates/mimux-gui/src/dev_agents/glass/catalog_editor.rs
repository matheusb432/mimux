//! The catalog editor's scene states: the card over invented profiles and projects, as a headless
//! window shell derives it, answered as the desktop answers it.

use anyhow::Context as _;
use mimux_gui::window_shell::{
    ShellCommand, ShellEvent, WindowShell,
    catalog_editor::{
        CatalogEditorCommand, CatalogEditorOutcome, CatalogEditorPage, CatalogEditorReply,
        CatalogEditorRequest, CatalogEditorRequestKind, CatalogEditorTarget, CatalogEditorView,
        ProfileEdit, ProjectEdit, TerminalLayoutChoice,
    },
};
use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, Project, ProjectAppearance, ProjectColor,
    ProjectIcon, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectQuickReadMode,
    ProjectStatus, ProjectUpdateWarnings, profiles::appearance::ProfileAppearance,
    terminal_catalog::TerminalCatalog, terminal_layout::TerminalLayoutId,
};
use tokio::sync::mpsc;

use super::cards::invented_profiles;
use crate::{dev_task_picker, invocation::DevCatalogEditorState};

/// The card's view, and what the scene types into its icon search.
pub(super) struct SceneEditor {
    pub(super) view: CatalogEditorView,
    pub(super) searched: &'static str,
}

type Events = mpsc::UnboundedReceiver<ShellEvent>;

pub(super) fn editor(state: DevCatalogEditorState) -> anyhow::Result<SceneEditor> {
    let view = dev_task_picker::with_headless_shell(|shell, events| {
        shell.handle(ShellCommand::Catalog(TerminalCatalog {
            profiles: invented_profiles()?
                .into_iter()
                .chain([
                    profile(4, "Garden", ("drafting-compass", "#628ee8"))?,
                    profile(5, "Evening", ("compass", "#9a7be8"))?,
                ])
                .collect(),
            sessions: Vec::new(),
            remote_hosts: Vec::new(),
        }));
        show(shell, events, state)?;
        shell.catalog_editor_view().context("the card closed")
    })?;
    Ok(SceneEditor {
        view,
        searched: match state {
            DevCatalogEditorState::ProfileLook => "com",
            _ => "",
        },
    })
}

fn show(
    shell: &mut WindowShell,
    events: &mut Events,
    state: DevCatalogEditorState,
) -> anyhow::Result<()> {
    match state {
        DevCatalogEditorState::ProjectLook | DevCatalogEditorState::ShortLook => {
            open_project(shell, events)
        }
        DevCatalogEditorState::ProjectUndo => show_undo(shell, events),
        DevCatalogEditorState::LookFailure => show_look_failure(shell, events),
        DevCatalogEditorState::ProjectDetails | DevCatalogEditorState::ShortDetails => {
            open_project_details(shell, events)
        }
        DevCatalogEditorState::FieldErrors => {
            open_project_details(shell, events)?;
            for edit in [
                ProjectEdit::Directory("code/atlas".to_owned()),
                ProjectEdit::DisplayName(String::new()),
                ProjectEdit::SessionName("Atlas Main".to_owned()),
                ProjectEdit::QuickReadMode(ProjectQuickReadMode::Include),
                ProjectEdit::ExtensionText("md".to_owned()),
                ProjectEdit::AddExtension,
                ProjectEdit::ExtensionText("d.ts".to_owned()),
                ProjectEdit::AddExtension,
            ] {
                shell.catalog_editor_command(CatalogEditorCommand::EditProject(edit));
            }
            Ok(())
        }
        DevCatalogEditorState::DeleteProject | DevCatalogEditorState::ShortDelete => {
            open_project_details(shell, events)?;
            shell.catalog_editor_command(CatalogEditorCommand::Delete);
            Ok(())
        }
        DevCatalogEditorState::FolderWarning => show_folder_warning(shell, events),
        DevCatalogEditorState::ProfileLook => open_profile(shell, events),
        DevCatalogEditorState::ProfileDetails => {
            open_profile(shell, events)?;
            shell
                .catalog_editor_command(CatalogEditorCommand::ShowPage(CatalogEditorPage::Details));
            shell.catalog_editor_command(CatalogEditorCommand::EditProfile(ProfileEdit::Name(
                "Writing".to_owned(),
            )));
            Ok(())
        }
        DevCatalogEditorState::NewProject => {
            open(shell, CatalogEditorTarget::NewProject)?;
            let load = request(events)?;
            reply(
                shell,
                &load,
                CatalogEditorOutcome::LoadedNewProject {
                    layouts: layouts()?,
                },
            );
            shell.catalog_editor_command(CatalogEditorCommand::EditProject(
                ProjectEdit::Directory("/home/me/code/harbor".to_owned()),
            ));
            Ok(())
        }
        DevCatalogEditorState::NewProfile => open(shell, CatalogEditorTarget::NewProfile),
        DevCatalogEditorState::LoadFailure => {
            open(shell, CatalogEditorTarget::Project(atlas_id()?))?;
            let load = request(events)?;
            reply(
                shell,
                &load,
                CatalogEditorOutcome::Failed("the project no longer exists".to_owned()),
            );
            Ok(())
        }
    }
}

fn show_undo(shell: &mut WindowShell, events: &mut Events) -> anyhow::Result<()> {
    open_project(shell, events)?;
    shell.catalog_editor_command(CatalogEditorCommand::Icon(icon("rocket")?));
    let save = request(events)?;
    reply(
        shell,
        &save,
        CatalogEditorOutcome::Failed("the server is not reachable".to_owned()),
    );
    shell.catalog_editor_command(CatalogEditorCommand::Color(ProjectColor::from_rgb(
        0xe5, 0x60, 0x4f,
    )));
    let save = request(events)?;
    let CatalogEditorRequestKind::SaveProjectLook { look, .. } = &save.kind else {
        anyhow::bail!("the card saved no look");
    };
    let saved = look.replacement.clone();
    reply(shell, &save, CatalogEditorOutcome::ProjectLookSaved(saved));
    Ok(())
}

fn show_look_failure(shell: &mut WindowShell, events: &mut Events) -> anyhow::Result<()> {
    open_project(shell, events)?;
    shell.catalog_editor_command(CatalogEditorCommand::Icon(icon("rocket")?));
    let save = request(events)?;
    reply(
        shell,
        &save,
        CatalogEditorOutcome::Failed(
            "the server did not answer within 10 seconds, so the icon is back as it was; \
             check the connection and choose it again"
                .to_owned(),
        ),
    );
    Ok(())
}

fn show_folder_warning(shell: &mut WindowShell, events: &mut Events) -> anyhow::Result<()> {
    open_project_details(shell, events)?;
    for edit in [
        ProjectEdit::Directory("/home/me/code/atlas-next".to_owned()),
        ProjectEdit::SessionName("atlas-next".to_owned()),
    ] {
        shell.catalog_editor_command(CatalogEditorCommand::EditProject(edit));
    }
    shell.catalog_editor_command(CatalogEditorCommand::Save);
    let save = request(events)?;
    let CatalogEditorRequestKind::SaveProject { changes, .. } = &save.kind else {
        anyhow::bail!("the card saved no project");
    };
    let warnings = ProjectUpdateWarnings::derive(changes);
    reply(
        shell,
        &save,
        CatalogEditorOutcome::WarningsUnacknowledged(warnings),
    );
    Ok(())
}

fn open(shell: &mut WindowShell, target: CatalogEditorTarget) -> anyhow::Result<()> {
    anyhow::ensure!(
        shell.open_catalog_editor(target),
        "the shell offers no catalog editor"
    );
    Ok(())
}

fn open_project(shell: &mut WindowShell, events: &mut Events) -> anyhow::Result<()> {
    open(shell, CatalogEditorTarget::Project(atlas_id()?))?;
    let load = request(events)?;
    reply(
        shell,
        &load,
        CatalogEditorOutcome::LoadedProject {
            project: Box::new(atlas()?),
            layouts: layouts()?,
        },
    );
    Ok(())
}

fn open_project_details(shell: &mut WindowShell, events: &mut Events) -> anyhow::Result<()> {
    open_project(shell, events)?;
    shell.catalog_editor_command(CatalogEditorCommand::ShowPage(CatalogEditorPage::Details));
    Ok(())
}

fn open_profile(shell: &mut WindowShell, events: &mut Events) -> anyhow::Result<()> {
    open(shell, CatalogEditorTarget::Profile(ProfileId::try_new(1)?))?;
    let load = request(events)?;
    reply(
        shell,
        &load,
        CatalogEditorOutcome::LoadedProfile {
            profile: Box::new(profile(1, "Work", ("compass", "#628ee8"))?),
            layouts: layouts()?,
        },
    );
    Ok(())
}

/// What the card last asked the desktop.
fn request(events: &mut Events) -> anyhow::Result<CatalogEditorRequest> {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            ShellEvent::CatalogEditor(request) => Some(request),
            _ => None,
        })
        .last()
        .context("the card asked for nothing")
}

fn reply(shell: &mut WindowShell, request: &CatalogEditorRequest, outcome: CatalogEditorOutcome) {
    shell.handle(ShellCommand::CatalogEditor(CatalogEditorReply {
        id: request.id,
        outcome,
    }));
}

fn atlas_id() -> anyhow::Result<ProjectId> {
    Ok(ProjectId::try_new("ATL".to_owned())?)
}

fn icon(id: &str) -> anyhow::Result<ProjectIcon> {
    Ok(ProjectIcon::try_new(id.to_owned())?)
}

fn atlas() -> anyhow::Result<Project> {
    Ok(Project::new_with_appearance(
        atlas_id()?,
        ProjectName::try_new("Atlas".to_owned())?,
        ProjectMuxSessionName::try_new("atlas".to_owned())?,
        ProjectPath::try_new("/home/me/code/atlas".into())?,
        None,
        ProjectAppearance::with_color_override(
            icon("compass")?,
            ProjectColor::from_rgb(0x45, 0xc4, 0xa0),
        ),
        ProjectStatus::Active,
    ))
}

fn profile(id: i64, name: &str, (icon, color): (&str, &str)) -> anyhow::Result<Profile> {
    Ok(Profile::try_new(
        ProfileId::try_new(id)?,
        ProfileName::try_new(name.to_owned())?,
        ["ATL", "ORB", "HAR", "QUI"]
            .into_iter()
            .map(|id| ProjectId::try_new(id.to_owned()))
            .collect::<Result<Vec<_>, _>>()?,
        ProfileFileFilter::ProfileProjects,
        ProfileAppearance::try_new(icon, color)?,
    )?)
}

fn layouts() -> anyhow::Result<Vec<TerminalLayoutChoice>> {
    [(1, "Writing"), (2, "Agents")]
        .into_iter()
        .map(|(id, title)| {
            Ok(TerminalLayoutChoice {
                id: TerminalLayoutId::try_new(id)?,
                title: title.to_owned(),
            })
        })
        .collect()
}
