use std::time::{Duration, Instant};

use mimux_gui::window_shell::catalog_editor::{
    CatalogEditorConfirmation, ExtensionsView, LookChoices, NewProfileView, ProjectAvailability,
    ProjectDetailsView, ProjectEdit, TabTitleChoice, TextFieldView,
};
use mimux_models::{
    ProjectColor, ProjectIcon, ProjectId, ProjectQuickReadMode,
    project::{
        terminal_tab_title::ProjectTerminalTabTitle, upload_directory::ProjectUploadDirectoryKind,
    },
    terminal_layout::ProjectTerminalLayout,
};

use super::*;

const WAIT_MAX: Duration = Duration::from_secs(5);

/// Runs the main loop until `done`, for at most [`WAIT_MAX`].
fn run_until(done: impl Fn() -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + WAIT_MAX;
    while !done() && Instant::now() < deadline {
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    done()
}

struct Opened {
    card: Rc<CatalogEditorOverlay>,
    commands: Rc<RefCell<Vec<CatalogEditorCommand>>>,
    window: gtk4::Window,
}

impl Opened {
    fn new(view: &CatalogEditorView) -> Self {
        gtk4::init().unwrap();
        let commands: Rc<RefCell<Vec<CatalogEditorCommand>>> = Rc::default();
        let layer = OverlayLayer::new();
        let card = CatalogEditorOverlay::new(
            &layer,
            CatalogEditorHandlers {
                command: Rc::new({
                    let commands = Rc::clone(&commands);
                    move |command| commands.borrow_mut().push(command)
                }),
                choose_folder: Rc::new(|| {}),
            },
        );
        let stage = gtk4::Overlay::builder()
            .child(&gtk4::Box::builder().vexpand(true).build())
            .build();
        stage.add_overlay(card.widget());
        layer.set_child(&stage);
        let window = gtk4::Window::builder()
            .default_width(900)
            .default_height(700)
            .child(layer.widget())
            .build();
        window.present();
        card.show(Some(view), false);
        let opened = Self {
            card,
            commands,
            window,
        };
        assert!(run_until(
            || opened.card.holds_keyboard() && opened.focus().width() > 0
        ));
        opened
    }

    #[track_caller]
    fn focus(&self) -> gtk4::Widget {
        gtk4::prelude::GtkWindowExt::focus(&self.window).unwrap()
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn view(target: CatalogEditorTarget) -> CatalogEditorView {
    CatalogEditorView {
        target,
        title: "Atlas".to_owned(),
        page: CatalogEditorPage::Details,
        load_failure: None,
        look: None,
        project: None,
        profile: None,
        new_profile: None,
        notice: None,
        confirmation: None,
        unsaved: Vec::new(),
        pending: false,
        hints: Vec::new(),
    }
}

fn project_view(page: CatalogEditorPage) -> CatalogEditorView {
    let field = |text: &str| TextFieldView {
        text: text.to_owned(),
        error: None,
    };
    CatalogEditorView {
        page,
        look: Some(LookView {
            icon: ProjectIcon::try_new("rocket".to_owned()).unwrap(),
            color: ProjectColor::from_rgb(0x45, 0xc4, 0xa0),
            choices: LookChoices::Project {
                color_override: Some(ProjectColor::from_rgb(0x45, 0xc4, 0xa0)),
                inherited_color: ProjectColor::from_rgb(0xf4, 0x77, 0),
                tab_title: ProjectTerminalTabTitle::Icon,
                tab_titles: vec![TabTitleChoice {
                    title: ProjectTerminalTabTitle::Icon,
                    label: "Icon",
                }],
            },
            can_undo: true,
            saving: false,
        }),
        project: Some(ProjectDetailsView {
            project_id: field("ATL"),
            display_name: field("Atlas"),
            directory: field("/work/atlas"),
            session_name: field("atlas"),
            quick_read_mode: ProjectQuickReadMode::Include,
            extensions: Some(ExtensionsView {
                names: vec!["md".to_owned()],
                text: String::new(),
            }),
            upload_directory_kind: ProjectUploadDirectoryKind::Relative,
            upload_directory: field("uploads"),
            hides_git_ignored: true,
            push_notifications: true,
            terminal_layout: ProjectTerminalLayout::default(),
            layouts: Vec::new(),
            availability: Some(ProjectAvailability::Active),
            joins_profile: None,
        }),
        ..view(CatalogEditorTarget::Project(
            ProjectId::try_new("ATL".to_owned()).unwrap(),
        ))
    }
}

fn confirmation() -> CatalogEditorConfirmation {
    CatalogEditorConfirmation {
        title: "Delete Atlas?".to_owned(),
        messages: vec!["Its folder stays.".to_owned()],
        verb: "Delete project".to_owned(),
        destructive: true,
    }
}

#[test]
#[ignore = "requires GTK on a private display"]
fn showing_a_view_runs_no_command_and_an_edit_runs_one() {
    let opened = Opened::new(&project_view(CatalogEditorPage::Details));
    let mut renamed = project_view(CatalogEditorPage::Details);
    if let Some(project) = &mut renamed.project {
        project.display_name.text = "Orbit".to_owned();
        project.hides_git_ignored = false;
        project.extensions = Some(ExtensionsView {
            names: Vec::new(),
            text: "rs".to_owned(),
        });
    }
    opened.card.show(Some(&renamed), false);
    opened
        .card
        .show(Some(&project_view(CatalogEditorPage::Look)), false);
    assert_eq!(*opened.commands.borrow(), []);

    opened
        .card
        .show(Some(&project_view(CatalogEditorPage::Details)), false);
    let text = opened.focus().downcast::<gtk4::Text>().unwrap();
    text.set_text("Harbor");
    assert_eq!(
        opened.commands.borrow().last(),
        Some(&CatalogEditorCommand::EditProject(
            ProjectEdit::DisplayName("Harbor".to_owned())
        ))
    );
}

#[test]
#[ignore = "requires GTK on a private display"]
fn the_keyboard_stays_within_the_card_and_within_its_confirmation() {
    let opened = Opened::new(&project_view(CatalogEditorPage::Details));
    let first = opened.focus();
    let steps = (1..60).find(|_| {
        opened.card.move_focus(true);
        assert!(opened.card.holds_keyboard());
        opened.focus() == first
    });
    assert!(steps.is_some(), "Tab goes around the card");
    for _ in 0..steps.unwrap() {
        opened.card.move_focus(false);
    }
    assert_eq!(opened.focus(), first, "Shift+Tab goes back the same way");

    first.grab_focus();
    let asking = CatalogEditorView {
        confirmation: Some(confirmation()),
        ..project_view(CatalogEditorPage::Details)
    };
    opened.card.show(Some(&asking), false);
    let cancel = opened.focus().downcast::<gtk4::Button>().unwrap();
    assert_eq!(cancel.label().as_deref(), Some("Cancel"));
    assert!(run_until(|| cancel.width() > 0));
    assert!(opened.card.key_context().unwrap().confirming);
    for expected in ["Delete project", "Cancel"] {
        opened.card.move_focus(true);
        let button = opened.focus().downcast::<gtk4::Button>().unwrap();
        assert_eq!(button.label().as_deref(), Some(expected));
    }
    opened
        .card
        .show(Some(&project_view(CatalogEditorPage::Details)), false);
    assert_eq!(opened.focus(), first, "the keyboard goes back");
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_card_closed_by_its_confirmation_takes_edits_when_it_opens_again() {
    let asking = CatalogEditorView {
        confirmation: Some(confirmation()),
        ..project_view(CatalogEditorPage::Details)
    };
    let opened = Opened::new(&asking);
    assert!(opened.card.show(None, false));
    assert!(!opened.card.is_open());
    let creating = CatalogEditorView {
        new_profile: Some(NewProfileView {
            name: TextFieldView::default(),
        }),
        ..view(CatalogEditorTarget::NewProfile)
    };
    opened.card.show(Some(&creating), false);
    assert!(run_until(|| opened.card.holds_keyboard()));
    let text = opened.focus().downcast::<gtk4::Text>().unwrap();
    assert!(text.is_sensitive());
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_search_is_cleared_into_its_field_and_undoes_its_own_text_first() {
    let opened = Opened::new(&project_view(CatalogEditorPage::Look));
    let context = || opened.card.key_context().unwrap();
    assert!(!context().searching && !context().text_edited);
    opened.card.search("anc");
    assert!(context().searching && context().text_edited);
    opened.card.move_focus(true);
    assert!(context().searching && !context().text_edited);
    opened.card.clear_search();
    assert!(!context().searching);
    assert!(opened.focus().is::<gtk4::Text>());
}
