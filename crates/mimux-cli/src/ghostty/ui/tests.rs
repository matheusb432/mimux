//! Fixtures shared by the settings picker's tests: a catalog state, a picker, key presses, and
//! rendered text.

use crossterm::event::KeyEvent;
use mimux_models::{TerminalTabTitleMode, ghostty::InheritedAppearance};
use mimux_wire::ghostty::{Catalog, ProfileEntry};
use ratatui::{Terminal, backend::TestBackend};

use super::*;

fn entry(session: &str, project_name: &str, live: bool) -> SessionEntry {
    SessionEntry {
        project: project_name.to_uppercase(),
        project_name: project_name.to_owned(),
        session: session.to_owned(),
        live,
        in_profile: true,
        color: "#5fb3a1".to_owned(),
        host: None,
        host_offer: false,
    }
}

fn state() -> State {
    State {
        schema_version: 1,
        profile: 1,
        catalog: Catalog {
            profiles: vec![
                ProfileEntry {
                    id: 1,
                    name: "Work".to_owned(),
                    color: "#ef72a8".to_owned(),
                },
                ProfileEntry {
                    id: 2,
                    name: "Home".to_owned(),
                    color: "#72a8ef".to_owned(),
                },
            ],
            sessions: vec![
                entry("mux", "Mux", true),
                entry("mux-1", "Mux", false),
                entry("mux-2", "Mux", false),
                entry("gtl", "Gateway", true),
                entry("gtl-1", "Gateway", true),
                entry("gtl-2", "Gateway", false),
            ],
        },
        tabs: vec!["mux".to_owned(), "gtl-1".to_owned()],
        stopped: Vec::new(),
        connected: true,
        message: "Synced".to_owned(),
        appearance: Appearance::default(),
        inherited: InheritedAppearance {
            font: None,
            font_size_points: 12,
            theme: None,
            padding_points: 2,
            opacity_percent: 100,
            shaders: Vec::new(),
            animate: mimux_models::ghostty::config::CustomShaderAnimation::Focused,
            shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
        },
        previewing: false,
        preview_owner: None,
        tab_title_mode: TerminalTabTitleMode::Name,
        remote_tabs: Vec::new(),
        remote_stopped: Vec::new(),
        offline_hosts: Vec::new(),
    }
}

pub(super) fn picker() -> Picker {
    let mut picker = Picker {
        port: ConfiguredServerPort::try_new(4848).unwrap(),
        keymap: Keymap::from_config(None, std::path::Path::new("config.toml")).unwrap(),
        choices: Choices {
            fonts: Vec::new(),
            themes: Vec::new(),
            shaders: shaders::tests::catalog(),
        },
        desktop: None,
        section: Section::Sessions,
        focus: Focus::Content,
        query: String::new(),
        session_matches: Vec::new(),
        chosen_offer_hosts: HashMap::new(),
        kill_pending: None,
        edited_window: DesktopWindow::Main,
        shader_editor: None,
        shader_rows_offset: 0,
        cursor_demo_tick: 0,
        projects_editor: None,
        server: None,
        pending: None,
        refresh_pending: false,
        projects_generation: 0,
        appearance_revision: 0,
        usage: UsageSection::new(None),
        pet: PetSection::new(None),
        ask: AskSection::new(
            std::path::PathBuf::from("/nonexistent/mimux/config.toml"),
            Vec::new(),
        ),
        selected_rows: [0; Section::ALL.len()],
        scroll_offsets: [0; Section::ALL.len()],
        notice: None,
        catalog_failure: None,
        refresh_failure: None,
        starting_desktop: false,
        animation_frame: 0,
        targets: Vec::new(),
        pointer: None,
    };
    picker.update(state());
    picker
}

fn press(picker: &mut Picker, code: KeyCode, modifiers: KeyModifiers) -> Option<PickerCommand> {
    picker.input(&Event::Key(KeyEvent::new(code, modifiers)))
}

fn type_text(picker: &mut Picker, text: &str) {
    for character in text.chars() {
        assert_eq!(
            press(picker, KeyCode::Char(character), KeyModifiers::NONE),
            None
        );
    }
}

fn row_text(picker: &mut Picker, row: usize) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let area = picker
        .targets
        .iter()
        .find_map(|(area, target)| (*target == Target::Row(row)).then_some(*area))
        .unwrap();
    let buffer = terminal.backend().buffer();
    area.positions()
        .map(|position| buffer[position].symbol())
        .collect()
}

fn screen_text(picker: &mut Picker) -> String {
    let (width, height) = (100, 32);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    Rect::new(0, 0, width, height)
        .rows()
        .map(|row| {
            row.positions()
                .map(|position| buffer[position].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn selected_session(picker: &Picker) -> Option<&str> {
    picker
        .selected_session()
        .map(|entry| entry.session.as_str())
}

mod appearance;
mod profiles;
mod project_rows;
mod sections;
mod sessions;
