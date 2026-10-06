use std::{future::Future, io, path::Path, pin::Pin, time::Duration};

use anyhow::Context as _;
use crossterm::{
    event::{
        DisableMouseCapture, EnableMouseCapture, Event, EventStream, KeyCode, KeyEvent,
        KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use futures_util::StreamExt as _;
use mimux_application::ghostty::save_desktop_draft::{self, SaveDesktopDraft};
use mimux_client::{MimuxClient, request};
use mimux_infra::ghostty::{
    controller::{Controller, DesktopRequestError},
    settings,
};
use mimux_models::{
    PROFILE_PROJECTS_MAX, ProfileId, ProfileProjectsDraftError, TerminalTabTitleMode,
    connections::ConfiguredServerPort,
    ghostty::{Appearance, FontFamily, FontSize, Opacity, Padding, ShaderStack, Theme},
};
use mimux_wire::{ghostty::SessionEntry, pb};
use ratatui::layout::{Position, Rect};
use tokio::time::Instant;

pub(super) use self::keymap::Keymap;
use self::{
    keymap::{KeyChord, PickerCommand, Screen},
    profile_projects::ProfileProjectsEditor,
    search::SessionMatch,
    shaders::{ShaderCatalog, ShaderEditor},
};
use super::desktop::{self, Action, State};
use crate::{config::UserConfig, error::Error};

mod cursor_demo;
mod keymap;
mod profile_projects;
mod search;
mod shaders;
mod view;

const TICK_INTERVAL: Duration = Duration::from_millis(250);
const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(200);
const PREVIEW_RENEWAL_INTERVAL: Duration = Duration::from_secs(5);
const QUERY_LENGTH_MAX: usize = 64;
const SHADER_CATALOG_BYTES_MAX: u64 = 1024 * 1024;
const THEMES: &[&str] = &[
    "Catppuccin Mocha",
    "Catppuccin Macchiato",
    "Catppuccin Latte",
    "Dracula",
    "Gruvbox Dark",
    "TokyoNight",
    "Adwaita Dark",
];

type DesktopStartup = Pin<Box<dyn Future<Output = Result<(), Error>>>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Section {
    Sessions,
    Profiles,
    Appearance,
}

impl Section {
    const ALL: [Self; 3] = [Self::Sessions, Self::Profiles, Self::Appearance];

    const fn index(self) -> usize {
        match self {
            Self::Sessions => 0,
            Self::Profiles => 1,
            Self::Appearance => 2,
        }
    }

    const fn screen(self) -> Screen {
        match self {
            Self::Sessions => Screen::Sessions,
            Self::Profiles => Screen::Profiles,
            Self::Appearance => Screen::Appearance,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Sessions => "Sessions",
            Self::Profiles => "Profiles",
            Self::Appearance => "Appearance",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Sessions => Self::Profiles,
            Self::Profiles => Self::Appearance,
            Self::Appearance => Self::Sessions,
        }
    }

    const fn previous(self) -> Self {
        match self {
            Self::Sessions => Self::Appearance,
            Self::Profiles => Self::Sessions,
            Self::Appearance => Self::Profiles,
        }
    }
}

/// Where arrow keys act: the section tab row or the selected section's content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Focus {
    Tabs,
    Content,
}

#[derive(Eq, PartialEq)]
enum Notice {
    Failure(String),
    Success(String),
    Hint(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Field {
    Font,
    FontSize,
    Theme,
    Padding,
    Opacity,
    Shader,
    Animation,
    /// A server setting every client shares, applied without the appearance draft.
    TabTitle,
}

impl Field {
    const ALL: [Self; 8] = [
        Self::Font,
        Self::FontSize,
        Self::Theme,
        Self::Padding,
        Self::Opacity,
        Self::Shader,
        Self::Animation,
        Self::TabTitle,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Font => "Font",
            Self::FontSize => "Font size",
            Self::Theme => "Theme",
            Self::Padding => "Padding",
            Self::Opacity => "Opacity",
            Self::Shader => "Shaders",
            Self::Animation => "Animation",
            Self::TabTitle => "Tab title",
        }
    }
}

/// A clickable region recorded while rendering; rows index the current section's list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Target {
    Section(Section),
    Search,
    Row(usize),
    Adjust { row: usize, forward: bool },
    Reset(usize),
    CloseSession(usize),
    EditProjects(usize),
    ProjectRow(usize),
    ToggleProject(usize),
    ShaderRole(usize),
    ShaderRow(usize),
    Command(PickerCommand),
}

struct Choices {
    fonts: Vec<FontFamily>,
    themes: Vec<Theme>,
    shaders: ShaderCatalog,
}

fn read_shader_catalog(
    catalog: &Path,
    files: &[std::path::PathBuf],
) -> anyhow::Result<ShaderCatalog> {
    let context = || format!("reading the shader catalog `{}`", catalog.display());
    let size = std::fs::metadata(catalog).with_context(context)?.len();
    anyhow::ensure!(
        size <= SHADER_CATALOG_BYTES_MAX,
        "the shader catalog `{}` is larger than 1 MiB",
        catalog.display()
    );
    let text = std::fs::read_to_string(catalog).with_context(context)?;
    ShaderCatalog::parse(&text, files).with_context(context)
}

/// The shader stack editor and the draft's stack when it opened, which cancelling restores.
struct ShaderEditing {
    editor: ShaderEditor,
    draft_before: Option<ShaderStack>,
}

impl Choices {
    /// Falls back to listing every shader file as an overlay when the catalog cannot be read,
    /// returning the reason.
    async fn load(shader_catalog: anyhow::Result<Option<&Path>>) -> (Self, Option<String>) {
        let files = settings::shaders();
        let (shaders, catalog_failure) = match shader_catalog.and_then(|catalog| {
            catalog
                .map(|catalog| read_shader_catalog(catalog, &files))
                .transpose()
        }) {
            Ok(Some(catalog)) => (catalog, None),
            Ok(None) => (ShaderCatalog::from_files(&files), None),
            Err(error) => (
                ShaderCatalog::from_files(&files),
                Some(format!("{error:#}")),
            ),
        };
        let choices = Self {
            fonts: settings::font_families()
                .await
                .into_iter()
                .filter_map(|font| FontFamily::try_new(font).ok())
                .collect(),
            themes: THEMES
                .iter()
                .filter_map(|theme| Theme::try_new((*theme).to_owned()).ok())
                .collect(),
            shaders,
        };
        (choices, catalog_failure)
    }

    /// Appends the desktop's current values missing from a catalog so cycling can return to them.
    fn include(&mut self, state: &State) {
        including(
            &mut self.fonts,
            [&state.appearance.font, &state.inherited.font],
        );
        including(
            &mut self.themes,
            [&state.appearance.theme, &state.inherited.theme],
        );
    }
}

struct Connected {
    state: State,
    draft: Appearance,
    preview_due: Option<Instant>,
    last_preview: Instant,
}

impl Connected {
    fn owns_preview(&self) -> bool {
        self.state.preview_owner == Some(std::process::id())
    }
}

struct Picker {
    port: ConfiguredServerPort,
    keymap: Keymap,
    choices: Choices,
    desktop: Option<Connected>,
    section: Section,
    focus: Focus,
    query: String,
    session_matches: Vec<SessionMatch>,
    /// A session awaiting confirmation before it is killed.
    kill_pending: Option<String>,
    shader_editing: Option<ShaderEditing>,
    shader_rows_offset: usize,
    cursor_demo_tick: usize,
    projects_editor: Option<ProfileProjectsEditor>,
    /// Connects on first use for server-owned state, such as profile membership and the tab
    /// title mode, which the desktop only follows.
    server: Option<MimuxClient>,
    selected_rows: [usize; 3],
    scroll_offsets: [usize; 3],
    notice: Option<Notice>,
    starting_desktop: bool,
    animation_frame: usize,
    targets: Vec<(Rect, Target)>,
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    keymap: Keymap,
    configuration: &UserConfig,
) -> anyhow::Result<()> {
    let shader_catalog = configuration.ghostty_shader_catalog();
    let (choices, catalog_failure) = Choices::load(
        shader_catalog
            .as_ref()
            .map(Option::as_deref)
            .map_err(|error| anyhow::anyhow!("{error}")),
    )
    .await;
    let mut picker = Picker {
        port,
        keymap,
        choices,
        desktop: None,
        section: Section::Sessions,
        focus: Focus::Content,
        query: String::new(),
        session_matches: Vec::new(),
        kill_pending: None,
        shader_editing: None,
        shader_rows_offset: 0,
        cursor_demo_tick: 0,
        projects_editor: None,
        server: None,
        selected_rows: [0; 3],
        scroll_offsets: [0; 3],
        notice: catalog_failure.map(Notice::Failure),
        starting_desktop: false,
        animation_frame: 0,
        targets: Vec::new(),
    };
    picker.refresh().await;
    let mut terminal = ratatui::init();
    let result = run_event_loop(&mut picker, &mut terminal, configuration).await;
    let _ = crossterm::execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    picker.release_preview().await;
    result
}

async fn run_event_loop(
    picker: &mut Picker,
    terminal: &mut ratatui::DefaultTerminal,
    configuration: &UserConfig,
) -> anyhow::Result<()> {
    capture_mouse()?;
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(TICK_INTERVAL);
    let mut cursor_demo_tick = tokio::time::interval(cursor_demo::TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    cursor_demo_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut refreshed_at = Instant::now();
    exit_on_hangup()?;
    let mut startup: Option<DesktopStartup> = None;
    let mut redraw = true;
    loop {
        if redraw {
            // Synchronized frames keep cursor shaders from trailing through redrawn cells.
            crossterm::queue!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
            let drawn = terminal.draw(|frame| picker.render(frame)).map(|_| ());
            let ended = crossterm::execute!(terminal.backend_mut(), EndSynchronizedUpdate);
            drawn?;
            ended?;
            redraw = false;
        }
        let command = tokio::select! {
            event = events.next() => match event {
                Some(Ok(event)) => {
                    redraw |= input_redraws(&event);
                    picker.input(&event)
                }
                Some(Err(error)) => return Err(error.into()),
                None => Some(PickerCommand::Quit),
            },
            started = async {
                match startup.as_mut() {
                    Some(startup) => startup.await,
                    None => std::future::pending().await,
                }
            } => {
                startup = None;
                picker.starting_desktop = false;
                redraw = true;
                match started {
                    Ok(()) => { picker.refresh().await; }
                    Err(error) => picker.notice = Some(Notice::Failure(error.to_string())),
                }
                None
            }
            _ = cursor_demo_tick.tick(), if picker.shader_editing.is_some() => {
                picker.cursor_demo_tick = picker.cursor_demo_tick.wrapping_add(1);
                redraw = true;
                None
            }
            _ = tick.tick() => {
                if picker.starting_desktop {
                    picker.animation_frame = picker.animation_frame.wrapping_add(1);
                    redraw = true;
                }
                if picker.send_due_preview().await {
                    redraw = true;
                } else if startup.is_none()
                    && refreshed_at.elapsed() >= REFRESH_INTERVAL
                {
                    refreshed_at = Instant::now();
                    redraw |= picker.refresh().await;
                }
                None
            }
        };
        match command {
            None => {}
            Some(PickerCommand::Cancel) if picker.dismiss() => {}
            Some(PickerCommand::Quit | PickerCommand::Cancel) => break,
            Some(PickerCommand::OpenDesktop) if startup.is_none() && picker.desktop.is_none() => {
                startup = picker.start_desktop(configuration);
            }
            Some(command) => picker.run(command).await,
        }
    }
    Ok(())
}

fn input_redraws(event: &Event) -> bool {
    match event {
        Event::Key(key) => key.kind != KeyEventKind::Release,
        Event::Mouse(mouse) => matches!(
            mouse.kind,
            MouseEventKind::Down(MouseButton::Left)
                | MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
        ),
        Event::Resize(_, _) => true,
        _ => false,
    }
}

/// Exits on hangup or termination even while a desktop request is in flight. Opening a session
/// closes the picker's tab, Ghostty waits for this process to exit before finishing that close,
/// and the desktop answers the open only after the close; waiting for the answer would deadlock.
/// An interrupted preview expires on its own.
fn exit_on_hangup() -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut hangup = signal(SignalKind::hangup())?;
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::spawn(async move {
        tokio::select! {
            _ = hangup.recv() => {}
            _ = terminate.recv() => {}
        }
        let _ = crossterm::execute!(io::stdout(), DisableMouseCapture);
        ratatui::restore();
        std::process::exit(0);
    });
    Ok(())
}

/// Enables mouse reporting and disables it again if the picker panics, since the terminal
/// restoration `ratatui::init` installs does not cover it.
fn capture_mouse() -> io::Result<()> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crossterm::execute!(io::stdout(), DisableMouseCapture);
        hook(info);
    }));
    crossterm::execute!(io::stdout(), EnableMouseCapture)
}

impl Picker {
    fn screen(&self) -> Screen {
        if self.desktop.is_none() {
            Screen::Disconnected
        } else if self.kill_pending.is_some() {
            Screen::ConfirmKill
        } else if self.shader_editing.is_some() {
            Screen::Shaders
        } else if self.projects_editor.is_some() {
            Screen::ProfileProjects
        } else if self.focus == Focus::Tabs {
            Screen::Tabs
        } else {
            self.section.screen()
        }
    }

    /// In Sessions and the project editor, typed characters search instead of running commands
    /// bound to them.
    fn accepts_text(&self) -> bool {
        (self.section == Section::Sessions || self.projects_editor.is_some())
            && self.desktop.is_some()
            && self.kill_pending.is_none()
    }

    /// Returns the first key that runs `command` on the current screen.
    fn working_key(&self, command: PickerCommand) -> Option<KeyChord> {
        let accepts_text = self.accepts_text();
        self.keymap
            .keys(command)
            .iter()
            .copied()
            .find(|key| !(accepts_text && key.types_text()))
    }

    fn selected_row(&self) -> usize {
        self.selected_rows[self.section.index()]
    }

    fn row_count(&self, section: Section) -> usize {
        let Some(desktop) = &self.desktop else {
            return 0;
        };
        match section {
            Section::Sessions => self.session_matches().len(),
            Section::Profiles => desktop.state.catalog.profiles.len(),
            Section::Appearance => Field::ALL.len(),
        }
    }

    fn select_row(&mut self, row: usize) {
        let last = self.row_count(self.section).saturating_sub(1);
        self.selected_rows[self.section.index()] = row.min(last);
    }

    fn session_matches(&self) -> &[SessionMatch] {
        &self.session_matches
    }

    fn selected_session(&self) -> Option<&SessionEntry> {
        let desktop = self.desktop.as_ref()?;
        let matched = self
            .session_matches()
            .get(self.selected_rows[Section::Sessions.index()])?;
        desktop.state.catalog.sessions.get(matched.catalog_row)
    }

    fn set_query(&mut self, query: String) {
        self.query = query;
        self.refresh_session_matches();
        self.selected_rows[Section::Sessions.index()] = 0;
        self.scroll_offsets[Section::Sessions.index()] = 0;
    }

    fn refresh_session_matches(&mut self) {
        self.session_matches = self.desktop.as_ref().map_or_else(Vec::new, |desktop| {
            search::rank(&desktop.state.catalog.sessions, &self.query)
        });
    }

    /// Closes the kill confirmation, cancels shader editing, clears the project filter, discards
    /// project changes, or clears the search; false when nothing was left to dismiss.
    fn dismiss(&mut self) -> bool {
        if self.kill_pending.take().is_some() {
            return true;
        }
        if let Some(editing) = self.shader_editing.take() {
            self.set_draft_shaders(editing.draft_before);
            return true;
        }
        if let Some(editor) = &mut self.projects_editor {
            if !editor.filter().is_empty() {
                editor.set_filter(String::new());
            } else if let Some(editor) = self.projects_editor.take()
                && editor.dirty()
            {
                self.notice = Some(Notice::Hint(format!(
                    "Discarded changes to {}'s projects.",
                    editor.profile().name()
                )));
            }
            return true;
        }
        if self.query.is_empty() {
            return false;
        }
        self.set_query(String::new());
        true
    }

    fn input(&mut self, event: &Event) -> Option<PickerCommand> {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    return Some(PickerCommand::Quit);
                }
                if !matches!(self.notice, Some(Notice::Failure(_))) {
                    self.notice = None;
                }
                if self.accepts_text() && self.type_into_search(*key) {
                    return None;
                }
                self.keymap.command(*key, self.screen())
            }
            Event::Mouse(mouse) => self.mouse(*mouse),
            _ => None,
        }
    }

    /// Applies a typed character or Backspace to the search and returns focus to the results.
    fn type_into_search(&mut self, key: KeyEvent) -> bool {
        if !KeyChord::from(key).types_text() {
            return false;
        }
        let mut query = self
            .projects_editor
            .as_ref()
            .map_or_else(|| self.query.clone(), |editor| editor.filter().to_owned());
        match key.code {
            KeyCode::Char(character) if query.chars().count() < QUERY_LENGTH_MAX => {
                query.push(character);
            }
            KeyCode::Backspace => {
                query.pop();
            }
            _ => return true,
        }
        self.focus = Focus::Content;
        match &mut self.projects_editor {
            Some(editor) => editor.set_filter(query),
            None => self.set_query(query),
        }
        true
    }

    fn mouse(&mut self, mouse: MouseEvent) -> Option<PickerCommand> {
        let browsing = self.desktop.is_some() && self.kill_pending.is_none();
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let position = Position::new(mouse.column, mouse.row);
                let target = self
                    .targets
                    .iter()
                    .rev()
                    .find(|(area, _)| area.contains(position))
                    .map(|(_, target)| *target)?;
                self.click(target)
            }
            MouseEventKind::ScrollUp if browsing => {
                match &mut self.projects_editor {
                    Some(editor) => editor.select_row(editor.selected_row().saturating_sub(1)),
                    None => self.select_row(self.selected_row().saturating_sub(1)),
                }
                None
            }
            MouseEventKind::ScrollDown if browsing => {
                match &mut self.projects_editor {
                    Some(editor) => editor.select_row(editor.selected_row().saturating_add(1)),
                    None => self.select_row(self.selected_row().saturating_add(1)),
                }
                None
            }
            _ => None,
        }
    }

    /// Clicking a row selects it; clicking the selected row activates it.
    fn click(&mut self, target: Target) -> Option<PickerCommand> {
        if let Some(editing) = &mut self.shader_editing {
            let catalog = &self.choices.shaders;
            match target {
                Target::ShaderRole(position) => editing.editor.show_role(catalog, position),
                Target::ShaderRow(position) if position == editing.editor.row_position() => {
                    return Some(PickerCommand::Toggle);
                }
                Target::ShaderRow(position) => editing.editor.move_to_row(catalog, position),
                Target::Command(command) => return Some(command),
                _ => return None,
            }
            self.schedule_preview();
            return None;
        }
        if let Some(editor) = &mut self.projects_editor {
            return match target {
                Target::ProjectRow(row) => {
                    let activate = editor.selected_row() == row;
                    editor.select_row(row);
                    activate.then_some(PickerCommand::Activate)
                }
                Target::ToggleProject(row) => {
                    editor.select_row(row);
                    Some(PickerCommand::Activate)
                }
                Target::Command(command) => Some(command),
                _ => None,
            };
        }
        if !matches!(target, Target::Command(_)) {
            self.focus = Focus::Content;
        }
        match target {
            Target::Section(section) => {
                self.section = section;
                None
            }
            Target::Row(row) => {
                let activate = self.selected_row() == row;
                self.select_row(row);
                activate.then_some(PickerCommand::Activate)
            }
            Target::Adjust { row, forward } => {
                self.select_row(row);
                Some(if forward {
                    PickerCommand::Right
                } else {
                    PickerCommand::Left
                })
            }
            Target::Reset(row) => {
                self.select_row(row);
                Some(PickerCommand::Reset)
            }
            Target::CloseSession(row) => {
                self.select_row(row);
                Some(PickerCommand::CloseSession)
            }
            Target::EditProjects(row) => {
                self.select_row(row);
                Some(PickerCommand::EditProjects)
            }
            Target::Command(command) => Some(command),
            Target::Search
            | Target::ProjectRow(_)
            | Target::ToggleProject(_)
            | Target::ShaderRole(_)
            | Target::ShaderRow(_) => None,
        }
    }

    fn start_desktop(&mut self, configuration: &UserConfig) -> Option<DesktopStartup> {
        let binary = match super::binary::resolve(None, configuration) {
            Ok(binary) => binary,
            Err(error) => {
                self.notice = Some(Notice::Failure(error.to_string()));
                return None;
            }
        };
        let config = configuration.path().to_owned();
        let port = self.port;
        self.notice = None;
        self.starting_desktop = true;
        Some(Box::pin(async move {
            super::open::start_for_picker(port, &binary, &config).await
        }))
    }

    async fn run(&mut self, command: PickerCommand) {
        if let Err(error) = self.execute(command).await {
            self.notice = Some(Notice::Failure(format!("{error:#}")));
        }
    }

    async fn execute(&mut self, command: PickerCommand) -> anyhow::Result<()> {
        if self.desktop.is_none() {
            if command == PickerCommand::Refresh {
                self.refresh().await;
            }
            return Ok(());
        }
        if self.shader_editing.is_some() {
            return self.edit_shaders(command).await;
        }
        if self.projects_editor.is_some() {
            return self.edit_profile_projects(command).await;
        }
        match command {
            PickerCommand::NextSection => self.section = self.section.next(),
            PickerCommand::PreviousSection => self.section = self.section.previous(),
            PickerCommand::ShowSessions => self.section = Section::Sessions,
            PickerCommand::ShowProfiles => self.section = Section::Profiles,
            PickerCommand::ShowAppearance => self.section = Section::Appearance,
            PickerCommand::Up => self.move_up(),
            PickerCommand::Down => self.move_down(),
            PickerCommand::Left => self.move_sideways(false).await?,
            PickerCommand::Right => self.move_sideways(true).await?,
            PickerCommand::First => self.select_row(0),
            PickerCommand::Last => self.select_row(usize::MAX),
            PickerCommand::Activate => self.activate().await?,
            PickerCommand::EditProjects => self.open_profile_projects().await?,
            PickerCommand::CloseSession => self.close_selected_session().await?,
            PickerCommand::KillSession => self.request_kill(),
            PickerCommand::Confirm => self.confirm_kill().await?,
            PickerCommand::Reset => self.inherit(),
            PickerCommand::Save => self.save().await?,
            PickerCommand::Revert => self.revert().await?,
            PickerCommand::Refresh => self.send(Action::Refresh).await?,
            PickerCommand::Quit
            | PickerCommand::Cancel
            | PickerCommand::Toggle
            | PickerCommand::MoveUp
            | PickerCommand::MoveDown
            | PickerCommand::OpenDesktop => {}
        }
        Ok(())
    }

    async fn edit_shaders(&mut self, command: PickerCommand) -> anyhow::Result<()> {
        let Some(editing) = &mut self.shader_editing else {
            return Ok(());
        };
        let catalog = &self.choices.shaders;
        let editor = &mut editing.editor;
        match command {
            PickerCommand::Up => editor.move_row(catalog, false),
            PickerCommand::Down => editor.move_row(catalog, true),
            PickerCommand::Left => editor.move_role(catalog, false),
            PickerCommand::Right => editor.move_role(catalog, true),
            PickerCommand::First => editor.move_to_row(catalog, 0),
            PickerCommand::Last => editor.move_to_row(catalog, usize::MAX),
            PickerCommand::Toggle => {
                if !editor.select_highlighted(catalog) {
                    self.notice = Some(Notice::Hint(format!(
                        "A stack holds at most {} shaders.",
                        ShaderStack::LENGTH_MAX
                    )));
                    return Ok(());
                }
                let stack = editor.selection.stack(catalog)?;
                self.set_draft_shaders(Some(stack));
                return Ok(());
            }
            PickerCommand::Activate => self.shader_editing = None,
            PickerCommand::Save => return self.save().await,
            _ => return Ok(()),
        }
        self.schedule_preview();
        Ok(())
    }

    async fn edit_profile_projects(&mut self, command: PickerCommand) -> anyhow::Result<()> {
        let Some(editor) = &mut self.projects_editor else {
            return Ok(());
        };
        match command {
            PickerCommand::Up => editor.select_row(editor.selected_row().saturating_sub(1)),
            PickerCommand::Down => editor.select_row(editor.selected_row().saturating_add(1)),
            PickerCommand::First => editor.select_row(0),
            PickerCommand::Last => editor.select_row(usize::MAX),
            PickerCommand::MoveUp => editor.move_selected(true),
            PickerCommand::MoveDown => editor.move_selected(false),
            PickerCommand::Activate => match editor.toggle_selected() {
                Err(ProfileProjectsDraftError::CapacityReached) => {
                    self.notice = Some(Notice::Hint(format!(
                        "A profile holds at most {PROFILE_PROJECTS_MAX} projects."
                    )));
                }
                result => result?,
            },
            PickerCommand::Save => self.save_profile_projects().await?,
            _ => {}
        }
        Ok(())
    }

    async fn open_profile_projects(&mut self) -> anyhow::Result<()> {
        let Some(profile_id) = self
            .desktop
            .as_ref()
            .and_then(|desktop| desktop.state.catalog.profiles.get(self.selected_row()))
            .map(|profile| profile.id)
        else {
            return Ok(());
        };
        let client = self.server().await?;
        let editor = ProfileProjectsEditor::load(&client, ProfileId::try_new(profile_id)?).await?;
        self.projects_editor = Some(editor);
        self.focus = Focus::Content;
        Ok(())
    }

    /// Saves and closes the editor, then refreshes the desktop's sessions from the new membership.
    async fn save_profile_projects(&mut self) -> anyhow::Result<()> {
        let client = self.server().await?;
        let Some(editor) = &mut self.projects_editor else {
            return Ok(());
        };
        let name = editor.profile().name().to_string();
        match editor.save(&client).await {
            Ok(false) => {
                self.notice = Some(Notice::Hint("No project changes to save.".to_owned()));
            }
            Ok(true) => {
                self.projects_editor = None;
                self.send(Action::Refresh).await.with_context(|| {
                    format!("Saved {name}'s projects, but the desktop kept its old sessions")
                })?;
                self.notice = Some(Notice::Success(format!("Saved {name}'s projects.")));
            }
            Err(error) => {
                // The save failure is the one to report; a failed reload leaves the draft as is.
                let _ = editor.reload(&client).await;
                return Err(error.context(format!("Saving {name}'s projects failed")));
            }
        }
        Ok(())
    }

    async fn server(&mut self) -> Result<MimuxClient, Error> {
        if let Some(client) = &self.server {
            return Ok(client.clone());
        }
        let client = crate::rpc::connect(self.port).await?;
        self.server = Some(client.clone());
        Ok(client)
    }

    fn open_shader_editor(&mut self) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let catalog = &self.choices.shaders;
        let selection = match &desktop.draft.shaders {
            Some(stack) => catalog.selection_of(stack),
            None => catalog.selection_of_names(&desktop.state.inherited.shader_names),
        };
        let Some(editor) = ShaderEditor::new(catalog, selection) else {
            self.notice = Some(Notice::Hint(
                "No shaders found in the Ghostty shader directory.".to_owned(),
            ));
            return;
        };
        self.shader_editing = Some(ShaderEditing {
            editor,
            draft_before: desktop.draft.shaders.clone(),
        });
        self.cursor_demo_tick = 0;
        self.schedule_preview();
    }

    fn set_draft_shaders(&mut self, shaders: Option<ShaderStack>) {
        if let Some(desktop) = &mut self.desktop {
            desktop.draft.shaders = shaders;
        }
        self.schedule_preview();
    }

    fn schedule_preview(&mut self) {
        if let Some(desktop) = &mut self.desktop {
            desktop.preview_due = Some(Instant::now() + PREVIEW_DEBOUNCE);
        }
    }

    /// The draft, with the shader editor's highlighted shader standing in for its role.
    fn preview_appearance(&self) -> Option<Appearance> {
        let desktop = self.desktop.as_ref()?;
        let mut appearance = desktop.draft.clone();
        if let Some(editing) = &self.shader_editing {
            let catalog = &self.choices.shaders;
            if let Ok(stack) = editing.editor.preview(catalog).stack(catalog) {
                appearance.shaders = Some(stack);
            }
        }
        Some(appearance)
    }

    /// Moving up past the first row reaches the section tabs.
    fn move_up(&mut self) {
        match self.selected_row().checked_sub(1) {
            Some(row) => self.select_row(row),
            None => self.focus = Focus::Tabs,
        }
    }

    fn move_down(&mut self) {
        match self.focus {
            Focus::Tabs => self.focus = Focus::Content,
            Focus::Content => self.select_row(self.selected_row().saturating_add(1)),
        }
    }

    async fn move_sideways(&mut self, forward: bool) -> anyhow::Result<()> {
        match self.focus {
            Focus::Tabs if forward => self.section = self.section.next(),
            Focus::Tabs => self.section = self.section.previous(),
            Focus::Content => self.adjust(forward).await?,
        }
        Ok(())
    }

    async fn activate(&mut self) -> anyhow::Result<()> {
        if self.focus == Focus::Tabs {
            self.focus = Focus::Content;
            return Ok(());
        }
        match self.section {
            Section::Sessions => self.open_selected_session().await,
            Section::Profiles => self.select_profile(self.selected_row()).await,
            Section::Appearance => self.adjust(true).await,
        }
    }

    /// Switches the desktop's profile and returns to its sessions.
    async fn select_profile(&mut self, row: usize) -> anyhow::Result<()> {
        let Some(profile) = self
            .desktop
            .as_ref()
            .and_then(|desktop| desktop.state.catalog.profiles.get(row))
            .map(|profile| profile.id)
        else {
            return Ok(());
        };
        self.send(Action::Profile { profile }).await?;
        self.section = Section::Sessions;
        self.set_query(String::new());
        Ok(())
    }

    /// Opens the highlighted search result, which the desktop creates when it is not running.
    async fn open_selected_session(&mut self) -> anyhow::Result<()> {
        let Some(session) = self.selected_session().map(|entry| entry.session.clone()) else {
            self.notice = Some(Notice::Hint(if self.query.is_empty() {
                "This profile has no project sessions.".to_owned()
            } else {
                format!("No session in this profile matches “{}”.", self.query)
            }));
            return Ok(());
        };
        self.send(Action::Open { session }).await?;
        self.set_query(String::new());
        Ok(())
    }

    async fn close_selected_session(&mut self) -> anyhow::Result<()> {
        let Some((session, has_tab)) = self.selected_session().map(|entry| {
            (
                entry.session.clone(),
                self.desktop
                    .as_ref()
                    .is_some_and(|desktop| desktop.state.tabs.contains(&entry.session)),
            )
        }) else {
            return Ok(());
        };
        if !has_tab {
            self.notice = Some(Notice::Hint(format!("{session} has no open tab.")));
            return Ok(());
        }
        self.send(Action::Close { session }).await
    }

    fn request_kill(&mut self) {
        let Some((session, live)) = self
            .selected_session()
            .map(|entry| (entry.session.clone(), entry.live))
        else {
            return;
        };
        if live {
            self.kill_pending = Some(session);
        } else {
            self.notice = Some(Notice::Hint(format!("{session} is not running.")));
        }
    }

    async fn confirm_kill(&mut self) -> anyhow::Result<()> {
        let Some(session) = self.kill_pending.take() else {
            return Ok(());
        };
        self.send(Action::Kill {
            session: session.clone(),
        })
        .await?;
        self.notice = Some(Notice::Success(format!("Killed {session}.")));
        Ok(())
    }

    async fn save(&mut self) -> anyhow::Result<()> {
        let Some(desktop) = &self.desktop else {
            return Ok(());
        };
        let state = save_desktop_draft::execute(
            SaveDesktopDraft {
                appearance: desktop.draft.clone(),
                owner: std::process::id(),
            },
            &Controller::new(self.port.get()),
        )
        .await?;
        self.update(state);
        self.notice = Some(Notice::Success("Saved appearance.".to_owned()));
        if let Some(desktop) = &mut self.desktop {
            desktop.preview_due = None;
        }
        Ok(())
    }

    async fn revert(&mut self) -> anyhow::Result<()> {
        self.send(Action::Revert {
            owner: std::process::id(),
        })
        .await?;
        if let Some(desktop) = &mut self.desktop {
            desktop.draft = desktop.state.appearance.clone();
            desktop.preview_due = None;
        }
        Ok(())
    }

    /// Sends a desktop action, switching to the disconnected screen when the desktop is gone.
    async fn send(&mut self, action: Action) -> anyhow::Result<()> {
        match desktop::send(self.port.get(), action).await {
            Ok(state) => {
                self.update(state);
                self.notice = None;
                Ok(())
            }
            Err(DesktopRequestError::NotRunning) => {
                self.disconnect();
                Ok(())
            }
            Err(DesktopRequestError::Failed(error)) => Err(error),
        }
    }

    async fn refresh(&mut self) -> bool {
        match desktop::state(self.port).await {
            Ok(state) => self.update(state),
            Err(DesktopRequestError::NotRunning) => self.disconnect(),
            Err(DesktopRequestError::Failed(error)) => {
                let notice = Some(Notice::Failure(format!("Desktop unavailable: {error:#}")));
                let changed = self.notice != notice;
                self.notice = notice;
                changed
            }
        }
    }

    fn disconnect(&mut self) -> bool {
        let was_connected = self.desktop.take().is_some();
        let had_confirmation = self.kill_pending.take().is_some();
        self.session_matches.clear();
        was_connected || had_confirmation
    }

    fn update(&mut self, state: State) -> bool {
        let sessions_changed = self
            .desktop
            .as_ref()
            .is_none_or(|desktop| desktop.state.catalog.sessions != state.catalog.sessions);
        if let Some(desktop) = &mut self.desktop {
            if desktop.state == state {
                return false;
            }
            desktop.state = state;
        } else {
            self.choices.include(&state);
            self.notice = None;
            self.desktop = Some(Connected {
                draft: state.appearance.clone(),
                state,
                preview_due: None,
                last_preview: Instant::now(),
            });
        }
        if sessions_changed {
            self.refresh_session_matches();
        }
        for section in Section::ALL {
            let last = self.row_count(section).saturating_sub(1);
            let row = &mut self.selected_rows[section.index()];
            *row = (*row).min(last);
        }
        true
    }

    /// Sends a debounced preview, or renews this picker's preview before the desktop expires it.
    async fn send_due_preview(&mut self) -> bool {
        let now = Instant::now();
        match &mut self.desktop {
            Some(desktop)
                if desktop.preview_due.is_some_and(|due| due <= now)
                    || (desktop.owns_preview()
                        && now.duration_since(desktop.last_preview)
                            >= PREVIEW_RENEWAL_INTERVAL) =>
            {
                desktop.preview_due = None;
                desktop.last_preview = now;
            }
            _ => return false,
        }
        let Some(appearance) = self.preview_appearance() else {
            return false;
        };
        let action = Action::Preview {
            appearance,
            owner: std::process::id(),
        };
        if let Err(error) = self.send(action).await {
            self.notice = Some(Notice::Failure(format!("{error:#}")));
        }
        true
    }

    async fn release_preview(&self) {
        if self.desktop.as_ref().is_some_and(Connected::owns_preview) {
            let _ = desktop::send(
                self.port.get(),
                Action::Revert {
                    owner: std::process::id(),
                },
            )
            .await;
        }
    }

    fn selected_field(&self) -> Option<Field> {
        if self.section != Section::Appearance {
            return None;
        }
        Field::ALL.get(self.selected_row()).copied()
    }

    async fn adjust(&mut self, forward: bool) -> anyhow::Result<()> {
        match self.selected_field() {
            Some(Field::Shader) => {
                self.open_shader_editor();
                return Ok(());
            }
            Some(Field::TabTitle) => return self.cycle_tab_title(forward).await,
            _ => {}
        }
        let (Some(field), Some(desktop)) = (self.selected_field(), self.desktop.as_mut()) else {
            return Ok(());
        };
        let step = |value: u16, minimum: u16, maximum: u16| {
            if forward {
                value.saturating_add(1)
            } else {
                value.saturating_sub(1)
            }
            .clamp(minimum, maximum)
        };
        let inherited = &desktop.state.inherited;
        let draft = &mut desktop.draft;
        match field {
            Field::Font => {
                let current = draft.font.as_ref().or(inherited.font.as_ref());
                draft.font = cycle(&self.choices.fonts, current, forward).or(draft.font.take());
            }
            Field::FontSize => {
                let points = draft
                    .font_size
                    .as_ref()
                    .map_or(inherited.font_size_points, |size| *size.as_ref());
                draft.font_size = FontSize::try_new(step(points, FontSize::MIN, FontSize::MAX))
                    .ok()
                    .or(draft.font_size.take());
            }
            Field::Theme => {
                let current = draft.theme.as_ref().or(inherited.theme.as_ref());
                draft.theme = cycle(&self.choices.themes, current, forward).or(draft.theme.take());
            }
            Field::Padding => {
                let pixels = draft
                    .padding
                    .as_ref()
                    .map_or(inherited.padding_pixels, |padding| *padding.as_ref());
                draft.padding = Padding::try_new(step(pixels, Padding::MIN, Padding::MAX))
                    .ok()
                    .or(draft.padding.take());
            }
            Field::Opacity => {
                let percent = draft
                    .opacity
                    .as_ref()
                    .map_or(inherited.opacity_percent, |opacity| *opacity.as_ref());
                draft.opacity = Opacity::try_new(step(percent, Opacity::MIN, Opacity::MAX))
                    .ok()
                    .or(draft.opacity.take());
            }
            Field::Shader | Field::TabTitle => {}
            Field::Animation => draft.animate = Some(!draft.animate.unwrap_or(inherited.animate)),
        }
        desktop.preview_due = Some(Instant::now() + PREVIEW_DEBOUNCE);
        Ok(())
    }

    async fn cycle_tab_title(&mut self, forward: bool) -> anyhow::Result<()> {
        let Some(desktop) = &self.desktop else {
            return Ok(());
        };
        let modes = TerminalTabTitleMode::ALL;
        let Some(mode) = cycle(&modes, Some(&desktop.state.tab_title_mode), forward) else {
            return Ok(());
        };
        self.server()
            .await?
            .system_settings()
            .set_terminal_tab_title_mode(request(pb::SetTerminalTabTitleModeRequest {
                terminal_tab_title_mode: i32::from(pb::TerminalTabTitleMode::from(mode)),
            }))
            .await
            .map_err(|status| crate::rpc::error(&status))?;
        // The desktop follows the server's settings stream; show the choice before it reports it.
        if let Some(desktop) = &mut self.desktop {
            desktop.state.tab_title_mode = mode;
        }
        Ok(())
    }

    fn inherit(&mut self) {
        let (Some(field), Some(desktop)) = (self.selected_field(), self.desktop.as_mut()) else {
            return;
        };
        let draft = &mut desktop.draft;
        match field {
            Field::TabTitle => return,
            Field::Font => draft.font = None,
            Field::FontSize => draft.font_size = None,
            Field::Theme => draft.theme = None,
            Field::Padding => draft.padding = None,
            Field::Opacity => draft.opacity = None,
            Field::Shader => draft.shaders = None,
            Field::Animation => draft.animate = None,
        }
        desktop.preview_due = Some(Instant::now() + PREVIEW_DEBOUNCE);
    }
}

fn including<T: Clone + PartialEq>(items: &mut Vec<T>, current: [&Option<T>; 2]) {
    for value in current.into_iter().flatten() {
        if !items.contains(value) {
            items.push(value.clone());
        }
    }
}

/// Starts from the first or last item when `current` is not among `items`.
fn cycle<T: Clone + PartialEq>(items: &[T], current: Option<&T>, forward: bool) -> Option<T> {
    let position = current.and_then(|current| items.iter().position(|item| item == current));
    let next = match (position, forward) {
        (Some(index), true) => (index + 1) % items.len(),
        (Some(index), false) => (index + items.len() - 1) % items.len(),
        (None, true) => 0,
        (None, false) => items.len().checked_sub(1)?,
    };
    items.get(next).cloned()
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyEvent;
    use mimux_models::ghostty::InheritedAppearance;
    use mimux_wire::ghostty::{Catalog, ProfileEntry};
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    fn entry(session: &str, project_name: &str, live: bool) -> SessionEntry {
        SessionEntry {
            project: project_name.to_uppercase(),
            project_name: project_name.to_owned(),
            session: session.to_owned(),
            live,
            color: "#5fb3a1".to_owned(),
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
                padding_pixels: 2,
                opacity_percent: 100,
                shader_names: Vec::new(),
                animate: true,
            },
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::Name,
        }
    }

    fn picker() -> Picker {
        let mut picker = Picker {
            port: ConfiguredServerPort::try_new(4848).unwrap(),
            keymap: Keymap::from_config(None, std::path::Path::new("config.toml")).unwrap(),
            choices: Choices {
                fonts: Vec::new(),
                themes: Vec::new(),
                shaders: ShaderCatalog::parse(shaders::tests::CATALOG, &shaders::tests::files())
                    .unwrap(),
            },
            desktop: None,
            section: Section::Sessions,
            focus: Focus::Content,
            query: String::new(),
            session_matches: Vec::new(),
            kill_pending: None,
            shader_editing: None,
            shader_rows_offset: 0,
            cursor_demo_tick: 0,
            projects_editor: None,
            server: None,
            selected_rows: [0; 3],
            scroll_offsets: [0; 3],
            notice: None,
            starting_desktop: false,
            animation_frame: 0,
            targets: Vec::new(),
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

    fn selected_session(picker: &Picker) -> Option<&str> {
        picker
            .selected_session()
            .map(|entry| entry.session.as_str())
    }

    #[test]
    fn typing_searches_even_with_keys_bound_to_commands() {
        let mut picker = picker();
        type_text(&mut picker, "gtl-1");
        assert_eq!(selected_session(&picker), Some("gtl-1"));

        press(&mut picker, KeyCode::Backspace, KeyModifiers::NONE);
        press(&mut picker, KeyCode::Backspace, KeyModifiers::NONE);
        type_text(&mut picker, "q");
        assert_eq!(picker.query, "gtlq");
        assert_eq!(selected_session(&picker), None);
        assert_eq!(
            press(&mut picker, KeyCode::Enter, KeyModifiers::NONE),
            Some(PickerCommand::Activate)
        );
    }

    #[test]
    fn unchanged_desktop_snapshots_do_not_request_another_frame() {
        let mut picker = picker();
        assert!(!picker.update(state()));

        let mut changed = state();
        changed.message = "Reconnecting".to_owned();
        changed.connected = false;
        assert!(picker.update(changed.clone()));
        assert!(!picker.update(changed));

        assert!(picker.disconnect());
        assert!(!picker.disconnect());
        assert!(picker.update(state()));
    }

    #[test]
    fn catalog_refresh_updates_filtered_choices_and_clamps_the_selected_row() {
        let mut picker = picker();
        type_text(&mut picker, "gtl");
        picker.select_row(2);
        assert_eq!(selected_session(&picker), Some("gtl-2"));

        let mut changed = state();
        changed
            .catalog
            .sessions
            .retain(|entry| entry.session != "gtl-2");
        picker.update(changed);
        assert_eq!(selected_session(&picker), Some("gtl-1"));

        let mut changed = state();
        changed.catalog.sessions = vec![entry("notes", "Gateway gtl", false)];
        picker.update(changed);
        assert_eq!(selected_session(&picker), Some("notes"));

        picker.disconnect();
        assert_eq!(selected_session(&picker), None);
        picker.update(state());
        assert_eq!(selected_session(&picker), Some("gtl"));
        assert_eq!(picker.query, "gtl");
    }

    #[tokio::test]
    async fn arrows_climb_to_the_section_tabs_and_typing_returns_to_the_search() {
        let mut picker = picker();
        for command in [PickerCommand::Down, PickerCommand::Up, PickerCommand::Up] {
            picker.execute(command).await.unwrap();
        }
        assert_eq!(picker.screen(), Screen::Tabs);

        let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
        picker.execute(right).await.unwrap();
        assert_eq!(picker.section, Section::Profiles);
        let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
        picker.execute(down).await.unwrap();
        assert_eq!(picker.screen(), Screen::Profiles);

        picker.section = Section::Sessions;
        picker.focus = Focus::Tabs;
        type_text(&mut picker, "m");
        assert_eq!(picker.screen(), Screen::Sessions);
        assert_eq!(picker.query, "m");
    }

    #[test]
    fn escape_closes_the_confirmation_then_clears_the_search_then_quits() {
        let mut picker = picker();
        type_text(&mut picker, "gtl");
        picker.kill_pending = Some("gtl".to_owned());
        assert_eq!(
            press(&mut picker, KeyCode::Esc, KeyModifiers::NONE),
            Some(PickerCommand::Cancel)
        );

        assert!(picker.dismiss());
        assert_eq!(picker.query, "gtl");
        assert!(picker.dismiss());
        assert_eq!(picker.query, "");
        assert!(!picker.dismiss());
    }

    #[tokio::test]
    async fn killing_requires_a_running_session_and_confirmation() {
        let mut picker = picker();
        type_text(&mut picker, "mux-1");
        let kill = press(&mut picker, KeyCode::Char('k'), KeyModifiers::CONTROL).unwrap();
        picker.execute(kill).await.unwrap();
        assert_eq!(picker.kill_pending, None);
        assert!(matches!(picker.notice, Some(Notice::Hint(_))));

        picker.set_query("gtl-1".to_owned());
        picker.execute(kill).await.unwrap();
        assert_eq!(picker.kill_pending.as_deref(), Some("gtl-1"));
        assert_eq!(picker.screen(), Screen::ConfirmKill);
        assert_eq!(
            press(&mut picker, KeyCode::Char('q'), KeyModifiers::NONE),
            None
        );
        assert_eq!(
            press(&mut picker, KeyCode::Enter, KeyModifiers::NONE),
            Some(PickerCommand::Confirm)
        );

        let mut terminal = Terminal::new(TestBackend::new(84, 24)).unwrap();
        terminal.draw(|frame| picker.render(frame)).unwrap();
        let commands: Vec<Target> = picker.targets.iter().map(|(_, target)| *target).collect();
        assert_eq!(
            commands,
            [
                Target::Command(PickerCommand::Cancel),
                Target::Command(PickerCommand::Confirm)
            ]
        );
    }

    #[tokio::test]
    async fn the_project_editor_filters_reorders_and_discards_its_draft() {
        let mut picker = picker();
        picker.section = Section::Profiles;
        picker.projects_editor = Some(profile_projects::tests::editor());
        assert_eq!(picker.screen(), Screen::ProfileProjects);

        type_text(&mut picker, "web");
        assert_eq!(picker.query, "");
        let add = press(&mut picker, KeyCode::Enter, KeyModifiers::NONE).unwrap();
        picker.execute(add).await.unwrap();
        assert_eq!(
            press(&mut picker, KeyCode::Esc, KeyModifiers::NONE),
            Some(PickerCommand::Cancel)
        );
        assert!(picker.dismiss());
        let editor = picker.projects_editor.as_ref().unwrap();
        assert_eq!(editor.filter(), "");
        assert_eq!(editor.member_count(), 4);
        assert_eq!(editor.selected_entry().unwrap().project_id.as_ref(), "WEB");

        let reorder = press(&mut picker, KeyCode::Up, KeyModifiers::SHIFT).unwrap();
        picker.execute(reorder).await.unwrap();
        let editor = picker.projects_editor.as_ref().unwrap();
        assert_eq!(editor.selected_row(), 2);

        let mut terminal = Terminal::new(TestBackend::new(84, 24)).unwrap();
        terminal.draw(|frame| picker.render(frame)).unwrap();
        let targets: Vec<Target> = picker.targets.iter().map(|(_, target)| *target).collect();
        for target in [
            Target::ProjectRow(3),
            Target::ToggleProject(3),
            Target::Command(PickerCommand::Save),
        ] {
            assert!(targets.contains(&target), "{target:?}");
        }

        assert!(picker.dismiss());
        assert!(picker.projects_editor.is_none());
        assert!(matches!(picker.notice, Some(Notice::Hint(_))));
        assert_eq!(picker.screen(), Screen::Profiles);
    }

    fn shader_names(appearance: &Appearance) -> Option<Vec<String>> {
        appearance.shaders.as_ref().map(|stack| {
            stack
                .paths()
                .iter()
                .map(|path| {
                    path.as_ref()
                        .file_stem()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect()
        })
    }

    #[tokio::test]
    async fn the_shader_editor_previews_highlights_and_cancelling_restores_the_draft() {
        let mut picker = picker();
        picker.section = Section::Appearance;
        let shader_row = Field::ALL
            .iter()
            .position(|field| *field == Field::Shader)
            .unwrap();
        picker.select_row(shader_row);
        picker.execute(PickerCommand::Activate).await.unwrap();
        assert_eq!(picker.screen(), Screen::Shaders);

        for command in [
            PickerCommand::Down,
            PickerCommand::Toggle,
            PickerCommand::Down,
        ] {
            picker.execute(command).await.unwrap();
        }
        let draft = &picker.desktop.as_ref().unwrap().draft;
        assert_eq!(shader_names(draft), Some(vec!["tail".to_owned()]));
        assert_eq!(
            shader_names(&picker.preview_appearance().unwrap()),
            Some(vec!["stardust".to_owned()])
        );

        assert!(picker.dismiss());
        assert_eq!(picker.screen(), Screen::Appearance);
        assert_eq!(picker.desktop.as_ref().unwrap().draft.shaders, None);

        picker.execute(PickerCommand::Activate).await.unwrap();
        for command in [
            PickerCommand::Right,
            PickerCommand::Toggle,
            PickerCommand::Activate,
        ] {
            picker.execute(command).await.unwrap();
        }
        assert_eq!(picker.screen(), Screen::Appearance);
        assert_eq!(
            shader_names(&picker.desktop.as_ref().unwrap().draft),
            Some(vec!["fireflies".to_owned()])
        );
    }
}
