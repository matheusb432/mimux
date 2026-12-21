#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the card that edits profiles and projects through the window shell against a real
//! server; see [`Fixture`] for the profiles, projects, and sessions.

use mimux_gui::window_shell::{
    WindowShell,
    catalog_editor::{
        CatalogEditorCommand, CatalogEditorTarget, CatalogEditorView, ProfileEdit,
        ProjectAvailability, ProjectEdit,
    },
    palette::{Notice, PaletteCommand, PalettePage, RowKey},
    tab_menu::{KillStep, TabMenuAction},
};
use mimux_models::{
    HostSession, Profile, ProfileId, Project, ProjectAppearance, ProjectColor, ProjectIcon,
    ProjectId, SessionName,
    profiles::{appearance::ProfileAppearance, update::ObservedChange},
    project::terminal_tab_title::ProjectTerminalTabTitle,
};
use support::desktop::{Fixture, POLL_INTERVAL, shows, tab};

use crate::support;

const VIOLET: ProjectColor = ProjectColor::from_rgb(0x9a, 0x7b, 0xe8);

fn project_id(id: &str) -> ProjectId {
    ProjectId::try_new(id.to_owned()).unwrap()
}

fn profile_id(id: i64) -> ProfileId {
    ProfileId::try_new(id).unwrap()
}

fn icon(id: &str) -> ProjectIcon {
    ProjectIcon::try_new(id.to_owned()).unwrap()
}

/// Opens the card and waits until it read what it edits.
async fn open(fixture: &mut Fixture, target: CatalogEditorTarget) {
    assert!(fixture.window.shell.open_catalog_editor(target));
    fixture
        .window
        .until("loaded the card", |shell| {
            shell.catalog_editor_view().is_some_and(|view| {
                view.look.is_some() || view.project.is_some() || view.new_profile.is_some()
            })
        })
        .await;
}

fn view(shell: &WindowShell) -> CatalogEditorView {
    shell.catalog_editor_view().unwrap()
}

fn command(fixture: &mut Fixture, command: CatalogEditorCommand) {
    fixture.window.shell.catalog_editor_command(command);
}

async fn until_succeeded(fixture: &mut Fixture, notice: &str) {
    fixture
        .window
        .until("answered the card", |shell| {
            view(shell).notice == Some(Notice::Success(notice.to_owned()))
        })
        .await;
}

async fn until_look_saved(fixture: &mut Fixture) {
    fixture
        .window
        .until("saved the look", |shell| {
            view(shell).look.is_some_and(|look| !look.saving)
        })
        .await;
}

async fn project(fixture: &mut Fixture, id: &str) -> Project {
    let (client, id) = (fixture.client.clone(), project_id(id));
    fixture
        .window
        .during(client.get_project(&id))
        .await
        .unwrap()
}

async fn profile(fixture: &mut Fixture, id: i64) -> Profile {
    let client = fixture.client.clone();
    fixture
        .window
        .during(client.get_profile(profile_id(id)))
        .await
        .unwrap()
}

fn alpha_icon(shell: &WindowShell) -> Option<ProjectIcon> {
    let alpha = tab(shell, "alpha")?;
    let entry = shell
        .tab_row()
        .into_iter()
        .find(|entry| entry.id == alpha)?;
    Some(entry.project?.appearance.icon().clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_look_saves_at_once_keeps_its_tab_title_and_undoes() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open(
        &mut fixture,
        CatalogEditorTarget::Project(project_id("ALP")),
    )
    .await;
    let original = project(&mut fixture, "ALP").await.appearance().clone();
    let theirs = original
        .clone()
        .with_terminal_tab_title(ProjectTerminalTabTitle::ProjectName);
    let (client, alpha) = (fixture.client.clone(), project_id("ALP"));
    fixture
        .window
        .during(client.set_project_appearance(&alpha, &theirs))
        .await
        .unwrap();

    command(&mut fixture, CatalogEditorCommand::Icon(icon("rocket")));
    command(&mut fixture, CatalogEditorCommand::Color(VIOLET));
    until_look_saved(&mut fixture).await;

    assert_eq!(
        *project(&mut fixture, "ALP").await.appearance(),
        ProjectAppearance::with_color_override(icon("rocket"), VIOLET)
            .with_terminal_tab_title(ProjectTerminalTabTitle::ProjectName),
        "another client's tab title stays"
    );
    assert_eq!(alpha_icon(&fixture.window.shell), Some(icon("rocket")));

    command(&mut fixture, CatalogEditorCommand::UndoLook);
    until_look_saved(&mut fixture).await;
    command(&mut fixture, CatalogEditorCommand::UndoLook);
    until_look_saved(&mut fixture).await;
    let undone = project(&mut fixture, "ALP").await.appearance().clone();
    assert_eq!(undone.icon(), original.icon());
    assert_eq!(undone.color_override(), None);
    assert!(!view(&fixture.window.shell).look.unwrap().can_undo);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closing_profile_card_saves_its_last_look_after_the_save_before_it_failed() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let (work, phone) = (fixture.work, fixture.phone);
    let original = profile(&mut fixture, work).await.appearance();
    let theirs = profile(&mut fixture, phone).await.appearance();
    open(&mut fixture, CatalogEditorTarget::Profile(profile_id(work))).await;
    // Another client takes the first choice before the window, which does not run, learns of it.
    let rocket = |color: String| ProfileAppearance::try_new("rocket", &color).unwrap();
    let taken = rocket(original.color().rgb().to_string());
    fixture
        .client
        .update_profile_appearance(
            profile_id(phone),
            ObservedChange {
                observed: theirs,
                replacement: taken,
            },
        )
        .await
        .unwrap();
    command(&mut fixture, CatalogEditorCommand::Icon(icon("rocket")));
    command(&mut fixture, CatalogEditorCommand::Color(VIOLET));
    assert!(fixture.window.shell.close_catalog_editor());

    let last = rocket(VIOLET.to_string());
    let client = fixture.client.clone();
    fixture
        .window
        .during(async {
            while client
                .get_profile(profile_id(work))
                .await
                .unwrap()
                .appearance()
                != last
            {
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_details_follow_another_client_until_it_deletes_the_project() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open(
        &mut fixture,
        CatalogEditorTarget::Project(project_id("ALP")),
    )
    .await;
    command(
        &mut fixture,
        CatalogEditorCommand::EditProject(ProjectEdit::DisplayName("Mine".to_owned())),
    );
    let client = fixture.client.clone();
    let alpha = project_id("ALP");
    fixture
        .window
        .during(async {
            client.pause_project(&alpha).await.unwrap();
        })
        .await;
    fixture
        .window
        .until("shows the project paused", |shell| {
            let project = view(shell).project.unwrap();
            project.availability == Some(ProjectAvailability::Paused)
                && project.display_name.text == "Mine"
        })
        .await;

    fixture
        .window
        .during(async {
            client.delete_project(&alpha).await.unwrap();
        })
        .await;
    fixture
        .window
        .until("says the project is gone", |shell| {
            view(shell).notice == Some(Notice::Failure("This project no longer exists.".to_owned()))
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_is_renamed_and_refuses_a_look_another_profile_uses() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let (work, phone) = (fixture.work, fixture.phone);
    let taken = profile(&mut fixture, phone).await.appearance();
    open(&mut fixture, CatalogEditorTarget::Profile(profile_id(work))).await;

    command(
        &mut fixture,
        CatalogEditorCommand::Icon(icon(taken.icon().as_str())),
    );
    until_look_saved(&mut fixture).await;
    command(
        &mut fixture,
        CatalogEditorCommand::Color(taken.color().rgb().into()),
    );
    assert_eq!(
        view(&fixture.window.shell).notice,
        Some(Notice::Hint(
            "Phone already uses this icon in this color.".to_owned()
        ))
    );
    let look = profile(&mut fixture, work).await.appearance();
    assert_eq!(look.icon(), taken.icon());
    assert_ne!(look, taken);

    command(
        &mut fixture,
        CatalogEditorCommand::EditProfile(ProfileEdit::Name("Job".to_owned())),
    );
    command(&mut fixture, CatalogEditorCommand::Save);
    until_succeeded(&mut fixture, "Saved Job.").await;
    assert_eq!(profile(&mut fixture, work).await.name().as_str(), "Job");
    assert_eq!(fixture.window.shell.status().profile_name(), Some("Job"));
    assert_eq!(view(&fixture.window.shell).unsaved, [] as [&str; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_change_asks_before_it_saves() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open(
        &mut fixture,
        CatalogEditorTarget::Project(project_id("ALP")),
    )
    .await;
    let moved = fixture.projects.path().join("moved");
    std::fs::create_dir(&moved).unwrap();
    command(
        &mut fixture,
        CatalogEditorCommand::EditProject(ProjectEdit::Directory(moved.display().to_string())),
    );
    command(&mut fixture, CatalogEditorCommand::Save);
    fixture
        .window
        .until("asked about the folder", |shell| {
            view(shell).confirmation.is_some()
        })
        .await;
    assert_eq!(
        project(&mut fixture, "ALP").await.path().as_ref(),
        fixture.project_directory("alpha")
    );

    command(&mut fixture, CatalogEditorCommand::Confirm);
    until_succeeded(&mut fixture, "Saved alpha.").await;
    assert_eq!(project(&mut fixture, "ALP").await.path().as_ref(), moved);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_created_in_the_shown_profile_then_paused_resumed_and_deleted() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open(&mut fixture, CatalogEditorTarget::NewProject).await;
    let folder = fixture.projects.path().join("garden");
    std::fs::create_dir(&folder).unwrap();
    command(
        &mut fixture,
        CatalogEditorCommand::EditProject(ProjectEdit::Directory(folder.display().to_string())),
    );
    let draft = view(&fixture.window.shell).project.unwrap();
    let id = draft.project_id.text;
    let session = SessionName::try_new(draft.session_name.text).unwrap();
    let created = RowKey::Session(HostSession::local(session));
    command(&mut fixture, CatalogEditorCommand::Save);
    fixture
        .window
        .until("selected the created project in the palette", |shell| {
            shell.palette_view().is_some_and(|palette| {
                palette.page == PalettePage::Sessions
                    && palette.selected_row().map(|row| &row.key) == Some(&created)
            })
        })
        .await;
    assert!(!fixture.window.shell.catalog_editor_shown());
    open(&mut fixture, CatalogEditorTarget::Project(project_id(&id))).await;
    assert_eq!(
        fixture.profile_projects(fixture.work).await,
        ["BET", "ALP", id.as_str()]
    );

    command(&mut fixture, CatalogEditorCommand::PauseProject);
    until_succeeded(&mut fixture, "Paused garden.").await;
    assert!(!project(&mut fixture, &id).await.is_active());
    command(&mut fixture, CatalogEditorCommand::ResumeProject);
    until_succeeded(&mut fixture, "Resumed garden.").await;

    command(&mut fixture, CatalogEditorCommand::Delete);
    command(&mut fixture, CatalogEditorCommand::Confirm);
    fixture
        .window
        .until("closed the card", |shell| !shell.catalog_editor_shown())
        .await;
    assert_eq!(fixture.profile_projects(fixture.work).await, ["BET", "ALP"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_projects_saved_tab_closes_and_its_session_keeps_running() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    delete_alpha(&mut fixture).await;
    fixture
        .window
        .until("closed alpha's saved tab", |shell| {
            tab(shell, "alpha").is_none() && shows(shell, "beta", "ATTACHED beta")
        })
        .await;
    assert!(!fixture.tmux_calls().contains("kill-session"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quake_keeps_a_deleted_projects_open_tab() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    fixture.window.shell.open_session(HostSession::local(
        SessionName::try_new("alpha".to_owned()).unwrap(),
    ));
    fixture
        .window
        .until("attached alpha", |shell| {
            shows(shell, "alpha", "ATTACHED alpha")
        })
        .await;
    delete_alpha(&mut fixture).await;
    fixture.window.quiet().await;
    assert!(shows(&fixture.window.shell, "alpha", "ATTACHED alpha"));
    assert!(!fixture.tmux_calls().contains("kill-session"));
}

async fn delete_alpha(fixture: &mut Fixture) {
    open(fixture, CatalogEditorTarget::Project(project_id("ALP"))).await;
    command(fixture, CatalogEditorCommand::Delete);
    command(fixture, CatalogEditorCommand::Confirm);
    fixture
        .window
        .until("closed the card", |shell| !shell.catalog_editor_shown())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn profiles_are_created_and_deleted_and_the_window_leaves_a_deleted_one() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    open(&mut fixture, CatalogEditorTarget::NewProfile).await;
    command(
        &mut fixture,
        CatalogEditorCommand::EditProfile(ProfileEdit::Name("Travel".to_owned())),
    );
    command(&mut fixture, CatalogEditorCommand::Save);
    fixture
        .window
        .until("edits the created profile", |shell| {
            let view = view(shell);
            view.title == "Travel" && view.look.is_some()
        })
        .await;
    command(&mut fixture, CatalogEditorCommand::UseProfile);
    fixture
        .window
        .until("switched to Travel", |shell| {
            shell.status().profile_name() == Some("Travel")
        })
        .await;

    command(&mut fixture, CatalogEditorCommand::Delete);
    command(&mut fixture, CatalogEditorCommand::Confirm);
    fixture
        .window
        .until("moved to the active profile", |shell| {
            !shell.catalog_editor_shown() && shell.status().profile_name() == Some("Work")
        })
        .await;

    // The active profile and then the last one.
    for (deleted, next) in [(fixture.work, "Phone"), (fixture.phone, "Default")] {
        open(
            &mut fixture,
            CatalogEditorTarget::Profile(profile_id(deleted)),
        )
        .await;
        command(&mut fixture, CatalogEditorCommand::Delete);
        command(&mut fixture, CatalogEditorCommand::Confirm);
        fixture
            .window
            .until("moved to the next profile", |shell| {
                !shell.catalog_editor_shown() && shell.status().profile_name() == Some(next)
            })
            .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quake_edits_a_projects_look() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    open(
        &mut fixture,
        CatalogEditorTarget::Project(project_id("ALP")),
    )
    .await;
    command(&mut fixture, CatalogEditorCommand::Icon(icon("rocket")));
    until_look_saved(&mut fixture).await;
    assert_eq!(
        project(&mut fixture, "ALP").await.appearance().icon(),
        &icon("rocket")
    );
    let shown = fixture.window.shell.catalog().unwrap().sessions.iter();
    let shown = shown.filter(|session| session.project == project_id("ALP"));
    assert!(
        shown
            .map(|session| session.appearance.icon())
            .all(|shown| *shown == icon("rocket"))
    );
}

/// The label the tab row shows for the tab of `session`.
fn label(shell: &WindowShell, session: &str) -> Option<String> {
    let id = tab(shell, session)?;
    let entry = shell.tab_row().into_iter().find(|entry| entry.id == id)?;
    Some(entry.label.primary)
}

/// Runs the item of `session`'s tab menu that edits its project, and waits for the card.
async fn edit_from_tab_menu(fixture: &mut Fixture, session: &str) {
    let shell = &mut fixture.window.shell;
    let id = tab(shell, session).unwrap();
    let menu = shell.tab_menu(id, KillStep::Offered).unwrap();
    let item = menu
        .items
        .into_iter()
        .find(|item| item.label == "Edit project…")
        .unwrap();
    let command = match item.action {
        Some(TabMenuAction::Run(command)) => Some(command),
        Some(TabMenuAction::AskKill) | None => None,
    }
    .unwrap();
    shell.run_tab_menu_command(id, command);
    fixture
        .window
        .until("loaded the card", |shell| {
            shell
                .catalog_editor_view()
                .is_some_and(|view| view.look.is_some())
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tab_renames_with_its_project_and_follows_its_title_choice() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    assert_eq!(
        label(&fixture.window.shell, "alpha").as_deref(),
        Some("alpha")
    );
    edit_from_tab_menu(&mut fixture, "alpha").await;
    command(
        &mut fixture,
        CatalogEditorCommand::TabTitle(ProjectTerminalTabTitle::ProjectName),
    );
    until_look_saved(&mut fixture).await;
    let name = project(&mut fixture, "ALP")
        .await
        .display_name()
        .to_string();
    fixture
        .window
        .until("named the project in its tab", |shell| {
            label(shell, "alpha").as_deref() == Some(name.as_str())
        })
        .await;

    command(
        &mut fixture,
        CatalogEditorCommand::EditProject(ProjectEdit::DisplayName("Alpine".to_owned())),
    );
    command(&mut fixture, CatalogEditorCommand::Save);
    until_succeeded(&mut fixture, "Saved Alpine.").await;
    fixture
        .window
        .until("renamed the tab", |shell| {
            label(shell, "alpha").as_deref() == Some("Alpine")
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quake_renames_a_tab_with_its_project() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    fixture.window.shell.open_session(HostSession::local(
        SessionName::try_new("alpha".to_owned()).unwrap(),
    ));
    fixture
        .window
        .until("opened alpha", |shell| {
            shows(shell, "alpha", "ATTACHED alpha")
        })
        .await;
    edit_from_tab_menu(&mut fixture, "alpha").await;
    command(
        &mut fixture,
        CatalogEditorCommand::TabTitle(ProjectTerminalTabTitle::ProjectName),
    );
    until_look_saved(&mut fixture).await;
    command(
        &mut fixture,
        CatalogEditorCommand::EditProject(ProjectEdit::DisplayName("Alpine".to_owned())),
    );
    command(&mut fixture, CatalogEditorCommand::Save);
    until_succeeded(&mut fixture, "Saved Alpine.").await;
    fixture
        .window
        .until("renamed the tab", |shell| {
            label(shell, "alpha").as_deref() == Some("Alpine")
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn palette_rows_edit_profiles_and_projects_and_create_both() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let work = profile_id(fixture.work);
    fixture
        .window
        .shell
        .request_palette(PalettePage::Projects(work));
    fixture
        .window
        .until("listed Work's projects", |shell| {
            shell
                .palette_view()
                .is_some_and(|view| view.rows.iter().any(|row| row.key == RowKey::NewProject))
        })
        .await;
    for (key, target) in [
        (
            RowKey::Project(project_id("BET")),
            CatalogEditorTarget::Project(project_id("BET")),
        ),
        (RowKey::NewProject, CatalogEditorTarget::NewProject),
    ] {
        let rows = fixture.window.shell.palette_view().unwrap().rows;
        let index = rows.iter().position(|row| row.key == key).unwrap();
        let shell = &mut fixture.window.shell;
        shell.palette_command(PaletteCommand::Select(index));
        shell.palette_command(match key {
            RowKey::NewProject => PaletteCommand::Activate,
            _ => PaletteCommand::EditRow,
        });
        assert_eq!(view(shell).target, target);
        assert!(shell.palette_view().is_none(), "one card shows");
        assert!(shell.close_catalog_editor());
        shell.request_palette(PalettePage::Projects(work));
        fixture
            .window
            .until("listed Work's projects again", |shell| {
                shell
                    .palette_view()
                    .is_some_and(|view| view.rows.iter().any(|row| row.key == RowKey::NewProject))
            })
            .await;
    }

    fixture.window.shell.request_palette(PalettePage::Profiles);
    for (key, target) in [
        (RowKey::Profile(work), CatalogEditorTarget::Profile(work)),
        (RowKey::NewProfile, CatalogEditorTarget::NewProfile),
    ] {
        fixture
            .window
            .until("listed the profiles", |shell| {
                shell
                    .palette_view()
                    .is_some_and(|view| view.rows.iter().any(|row| row.key == RowKey::NewProfile))
            })
            .await;
        let shell = &mut fixture.window.shell;
        let rows = shell.palette_view().unwrap().rows;
        let index = rows.iter().position(|row| row.key == key).unwrap();
        shell.palette_command(PaletteCommand::Select(index));
        shell.palette_command(match key {
            RowKey::NewProfile => PaletteCommand::Activate,
            _ => PaletteCommand::EditRow,
        });
        assert_eq!(view(shell).target, target);
        assert!(shell.close_catalog_editor());
        shell.request_palette(PalettePage::Profiles);
    }
}
