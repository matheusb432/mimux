//! The card that edits profiles and projects over the window's other cards.

#![allow(
    clippy::panic,
    reason = "a test stops at a menu without the item it runs"
)]

use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, Project, ProjectIcon,
    ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
    profiles::appearance::ProfileAppearance, rgb_color::preset_color::PresetColor,
};

use super::*;
use crate::window_shell::{
    catalog_editor::{
        CatalogEditorCommand, CatalogEditorOutcome, CatalogEditorReply, CatalogEditorRequest,
        CatalogEditorRequestKind, CatalogEditorTarget, ProfileEdit,
    },
    palette::{Notice, PaletteCommand, PaletteOutcome, PalettePage, PaletteReply, ProfileProjects},
    tab_menu::{KillStep, TabMenuAction},
};

fn editor_requests(window: &mut Window) -> Vec<CatalogEditorRequest> {
    std::iter::from_fn(|| window.events.try_recv().ok())
        .filter_map(|event| match event {
            ShellEvent::CatalogEditor(request) => Some(request),
            _ => None,
        })
        .collect()
}

/// A window whose card creates a profile named `name`, so a name leaves it unsaved.
fn window_creating_profile(name: &str) -> Window {
    let mut window = window_with_tabs(&["alpha"]);
    assert!(
        window
            .shell
            .open_catalog_editor(CatalogEditorTarget::NewProfile)
    );
    if !name.is_empty() {
        window
            .shell
            .catalog_editor_command(CatalogEditorCommand::EditProfile(ProfileEdit::Name(
                name.to_owned(),
            )));
    }
    while window.events.try_recv().is_ok() {}
    window
}

fn asks_to_discard(window: &Window) -> bool {
    window
        .shell
        .catalog_editor_view()
        .is_some_and(|view| view.confirmation.is_some())
}

#[test]
fn the_palette_and_the_task_picker_close_an_unchanged_card() {
    let mut window = window_creating_profile("");
    window.shell.request_picker();
    assert!(!window.shell.catalog_editor_shown());
    assert_eq!(window.events.try_recv().ok(), Some(ShellEvent::NewTab));

    let mut window = window_creating_profile("");
    assert!(window.shell.toggle_task_picker());
    assert!(!window.shell.catalog_editor_shown());
    assert!(window.shell.task_picker_shown());
}

#[test]
fn unsaved_details_ask_before_the_palette_or_the_task_picker_takes_their_place() {
    let mut window = window_creating_profile("Work");
    window.shell.request_new_tab_picker();
    assert!(asks_to_discard(&window));
    assert!(window.events.try_recv().is_err());
    window
        .shell
        .catalog_editor_command(CatalogEditorCommand::CancelConfirmation);
    assert!(window.shell.catalog_editor_shown());

    assert!(window.shell.open_task_picker());
    assert!(asks_to_discard(&window) && !window.shell.task_picker_shown());
    window
        .shell
        .catalog_editor_command(CatalogEditorCommand::Confirm);
    assert!(!window.shell.catalog_editor_shown());
    assert!(window.shell.task_picker_shown());

    let mut window = window_creating_profile("Work");
    assert!(!window.shell.close_catalog_editor());
    window.shell.request_picker();
    window
        .shell
        .catalog_editor_command(CatalogEditorCommand::Confirm);
    assert!(!window.shell.catalog_editor_shown());
    assert_eq!(window.events.try_recv().ok(), Some(ShellEvent::NewTab));
}

#[test]
fn a_picker_the_desktop_opens_waits_beneath_the_card() {
    let mut window = window_creating_profile("Work");
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.catalog_editor_shown());
    assert_eq!(window.shell.palette_view(), None);
    window
        .shell
        .catalog_editor_command(CatalogEditorCommand::Dismiss);
    window
        .shell
        .catalog_editor_command(CatalogEditorCommand::Confirm);
    assert!(window.shell.palette_shown());
}

/// The windows' reading of `project`, answered to the card that asked for it.
fn loaded(window: &mut Window, project: Project) {
    let [load] = editor_requests(window).try_into().unwrap();
    window
        .shell
        .handle(ShellCommand::CatalogEditor(CatalogEditorReply {
            id: load.id,
            outcome: CatalogEditorOutcome::LoadedProject {
                project: Box::new(project),
                layouts: Vec::new(),
            },
        }));
}

fn alpha() -> Project {
    Project::new(
        project_id("ALP"),
        ProjectName::try_new("Alpha".to_owned()).unwrap(),
        ProjectMuxSessionName::try_new("alpha".to_owned()).unwrap(),
        ProjectPath::try_new("/work/alpha".into()).unwrap(),
        None,
        ProjectStatus::Active,
    )
}

#[test]
fn a_closing_window_sends_the_waiting_look_and_stays_until_the_desktop_stopped() {
    let mut window = window(None, WindowCapabilities::MAIN);
    let target = CatalogEditorTarget::Project(project_id("ALP"));
    assert!(window.shell.open_catalog_editor(target));
    loaded(&mut window, alpha());
    for icon in ["rocket", "bug"] {
        window
            .shell
            .catalog_editor_command(CatalogEditorCommand::Icon(
                ProjectIcon::try_new(icon.to_owned()).unwrap(),
            ));
    }
    let [_saving] = editor_requests(&mut window).try_into().unwrap();
    window.shell.teardown();
    let Ok(ShellEvent::CatalogEditor(CatalogEditorRequest {
        kind: CatalogEditorRequestKind::SaveProjectLook { look, .. },
        ..
    })) = window.events.try_recv()
    else {
        panic!("the waiting look is sent first");
    };
    assert_eq!(look.replacement.icon.as_str(), "bug");
    assert_eq!(
        window.events.try_recv().ok(),
        Some(ShellEvent::WindowClosing)
    );
    assert!(!window.shell.retired());
    window.shell.desktop_stopped();
    assert!(window.shell.retired());
}

#[test]
fn unsaved_project_changes_in_the_palette_keep_it_over_the_card() {
    let mut window = window_with_tabs(&["alpha"]);
    let profile_id = ProfileId::try_new(1).unwrap();
    window
        .shell
        .request_palette(PalettePage::Projects(profile_id));
    window.render(RenderRequest::CreatePickerTab);
    let request = std::iter::from_fn(|| window.events.try_recv().ok())
        .find_map(|event| match event {
            ShellEvent::Palette(request) => Some(request),
            _ => None,
        })
        .unwrap();
    let profile = Profile::try_new(
        profile_id,
        ProfileName::try_new("Work".to_owned()).unwrap(),
        [],
        ProfileFileFilter::ProfileProjects,
        ProfileAppearance::try_new("code", &PresetColor::Pink.rgb().to_string()).unwrap(),
    )
    .unwrap();
    window.shell.handle(ShellCommand::Palette(PaletteReply {
        id: request.id,
        outcome: PaletteOutcome::ProfileProjects(ProfileProjects {
            profile,
            projects: vec![alpha()],
        }),
    }));
    window.shell.palette_command(PaletteCommand::Activate);
    assert!(
        window
            .shell
            .open_catalog_editor(CatalogEditorTarget::NewProfile)
    );
    assert!(!window.shell.catalog_editor_shown());
    let palette = window.shell.palette_view().unwrap();
    assert_eq!(
        palette.notice,
        Some(Notice::Hint(
            "Save the project changes with Ctrl+S, or press Esc to discard them.".to_owned()
        ))
    );
}

#[test]
fn the_card_takes_the_place_of_the_task_picker() {
    let mut window = window_with_tabs(&["alpha"]);
    assert!(window.shell.open_task_picker());
    assert!(
        window
            .shell
            .open_catalog_editor(CatalogEditorTarget::Project(project_id("ALP")))
    );
    assert!(!window.shell.task_picker_shown());
}

#[test]
fn a_tab_menu_edits_the_tabs_project_in_both_windows() {
    for capabilities in [WindowCapabilities::MAIN, WindowCapabilities::QUAKE] {
        let mut window = window(None, capabilities);
        window.render(|reply| {
            RenderRequest::UpdateTabs(
                NativeTabUpdate {
                    close: Vec::new(),
                    create: vec![session_tab("alpha", Some("ALP"))],
                    order: vec!["1:alpha".to_owned()],
                },
                reply,
            )
        });
        let tab = window.session("alpha");
        let menu = window.shell.tab_menu(tab, KillStep::Offered).unwrap();
        let Some(TabMenuAction::Run(command)) = menu
            .items
            .into_iter()
            .find(|item| item.label == "Edit project…")
            .and_then(|item| item.action)
        else {
            panic!("the menu offers no project");
        };
        window.shell.run_tab_menu_command(tab, command);
        let view = window.shell.catalog_editor_view().unwrap();
        assert_eq!(view.target, CatalogEditorTarget::Project(project_id("ALP")));
        let requests = editor_requests(&mut window);
        assert!(matches!(
            requests.as_slice(),
            [CatalogEditorRequest {
                kind: CatalogEditorRequestKind::LoadProject(_),
                ..
            }]
        ));
    }
}
