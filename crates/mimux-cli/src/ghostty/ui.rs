use std::{collections::HashMap, future::Future, io, path::Path, pin::Pin, time::Duration};

use crossterm::{
    event::{
        DisableMouseCapture, EnableMouseCapture, Event, EventStream, KeyCode, KeyEvent,
        KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use futures_util::StreamExt as _;
use mimux_client::{
    MimuxClient, desktop_bus,
    local_server::{pet_state::PetStateDirectory, shader_catalog},
};
use mimux_models::{
    PROFILE_PROJECTS_MAX, ProfileProjectsDraftError,
    connections::ConfiguredServerPort,
    ghostty::{
        Appearance, DesktopWindow, FontFamily, FontSize, Opacity, Padding, ShaderStack, Theme,
        config::{CustomShaderAnimation, ShaderFrameRate},
        shader_catalog::ShaderCatalog,
    },
    terminal_catalog::search::{self, SessionMatch},
};
use mimux_wire::ghostty::{Action, OfflineHost, RemoteSessionEntry, SessionEntry, State};
use ratatui::layout::{Position, Rect};
use tokio::time::Instant;

pub(super) use self::keymap::Keymap;
use self::{
    keymap::{KeyChord, PickerCommand, Screen},
    pet::PetSection,
    profile_projects::ProfileProjectsEditor,
    requests::{PendingRequest, RequestKind},
    shaders::ShaderEditor,
    usage::{UsageFeedReceiver, UsageSection},
};
use crate::{config::UserConfig, error::Error};

mod cursor_demo;
mod keymap;
mod pet;
mod profile_projects;
mod requests;
mod shaders;
mod usage;
mod view;

const TICK_INTERVAL: Duration = Duration::from_millis(250);
const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(200);
const QUERY_LENGTH_MAX: usize = 64;
const FONT_LIST_TIMEOUT: Duration = Duration::from_secs(3);
/// Font families the picker offers at most, besides `monospace`.
const FONT_FAMILIES_MAX: usize = 2048;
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
    Usage,
    Pet,
}

impl Section {
    const ALL: [Self; 5] = [
        Self::Sessions,
        Self::Profiles,
        Self::Appearance,
        Self::Usage,
        Self::Pet,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Sessions => 0,
            Self::Profiles => 1,
            Self::Appearance => 2,
            Self::Usage => 3,
            Self::Pet => 4,
        }
    }

    const fn screen(self) -> Screen {
        match self {
            Self::Sessions => Screen::Sessions,
            Self::Profiles => Screen::Profiles,
            Self::Appearance => Screen::Appearance,
            Self::Usage => Screen::Usage,
            Self::Pet => Screen::Pet,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Sessions => "Sessions",
            Self::Profiles => "Profiles",
            Self::Appearance => "Appearance",
            Self::Usage => "Usage",
            Self::Pet => "Pet",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Sessions => Self::Profiles,
            Self::Profiles => Self::Appearance,
            Self::Appearance => Self::Usage,
            Self::Usage => Self::Pet,
            Self::Pet => Self::Sessions,
        }
    }

    const fn previous(self) -> Self {
        match self {
            Self::Sessions => Self::Pet,
            Self::Pet => Self::Usage,
            Self::Profiles => Self::Sessions,
            Self::Appearance => Self::Profiles,
            Self::Usage => Self::Appearance,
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
    /// The window whose values the rows below it edit; the picker's choice, outside the draft.
    EditedWindow,
    Font,
    FontSize,
    Theme,
    Padding,
    Opacity,
    Shader,
    Animation,
    ShaderFps,
    /// A server setting every client shares, applied without the appearance draft.
    TabTitle,
}

impl Field {
    const ALL: [Self; 10] = [
        Self::EditedWindow,
        Self::Font,
        Self::FontSize,
        Self::Theme,
        Self::Padding,
        Self::Opacity,
        Self::Shader,
        Self::Animation,
        Self::ShaderFps,
        Self::TabTitle,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Font => "Font",
            Self::FontSize => "Font size",
            Self::Theme => "Theme",
            Self::Padding => "Padding",
            Self::Opacity => "Opacity",
            Self::EditedWindow => "Editing",
            Self::Shader => "Shaders",
            Self::Animation => "Animation",
            Self::ShaderFps => "Shader rate",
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
    SelectProfile(usize),
    ProjectRow(usize),
    ToggleProject(usize),
    ShaderRole(usize),
    ShaderRow(usize),
    Command(PickerCommand),
}

/// The font families fontconfig lists, with `monospace`, sorted.
async fn font_families() -> Vec<String> {
    let mut command = tokio::process::Command::new("fc-list");
    command.args([":", "family"]).kill_on_drop(true);
    let mut fonts = vec!["monospace".to_owned()];
    if let Ok(Ok(output)) = tokio::time::timeout(FONT_LIST_TIMEOUT, command.output()).await
        && output.status.success()
    {
        fonts.extend(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.split(',').next())
                .filter(|font| !font.is_empty())
                .take(FONT_FAMILIES_MAX)
                .map(str::to_owned),
        );
    }
    fonts.sort();
    fonts.dedup();
    fonts
}

struct Choices {
    fonts: Vec<FontFamily>,
    themes: Vec<Theme>,
    shaders: ShaderCatalog,
}

impl Choices {
    /// Falls back to listing every shader file as an overlay when the catalog cannot be read,
    /// returning the reason.
    async fn load(configuration: &Path) -> (Self, Option<String>) {
        let shaders = shader_catalog::load_shader_catalog(configuration);
        let catalog_failure = shaders.failure.map(|failure| format!("{failure:#}"));
        let choices = Self {
            fonts: font_families()
                .await
                .into_iter()
                .filter_map(|font| FontFamily::try_new(font).ok())
                .collect(),
            themes: THEMES
                .iter()
                .filter_map(|theme| Theme::try_new((*theme).to_owned()).ok())
                .collect(),
            shaders: shaders.catalog,
        };
        (choices, catalog_failure)
    }

    /// Appends the desktop's current values missing from a catalog so cycling can return to them.
    fn include(&mut self, state: &State) {
        for window in DesktopWindow::ALL {
            let appearance = state.appearance.get(window);
            including(&mut self.fonts, [&appearance.font, &state.inherited.font]);
            including(
                &mut self.themes,
                [&appearance.theme, &state.inherited.theme],
            );
        }
    }
}

struct Connected {
    state: State,
    draft: Appearance,
    preview_due: Option<Instant>,
}

impl Connected {
    fn owns_preview(&self) -> bool {
        self.state.preview_owner == Some(std::process::id())
    }
}

/// Whether the desktop keeps a tab, attached or detached, for the row's session.
fn has_tab(state: &State, entry: &SessionEntry) -> bool {
    match &entry.host {
        None => state.tabs.contains(&entry.session),
        Some(host) => lists_remote(&state.remote_tabs, host, &entry.session),
    }
}

fn is_detached(state: &State, entry: &SessionEntry) -> bool {
    match &entry.host {
        None => state.stopped.contains(&entry.session),
        Some(host) => lists_remote(&state.remote_stopped, host, &entry.session),
    }
}

fn lists_remote(entries: &[RemoteSessionEntry], host: &str, session: &str) -> bool {
    entries
        .iter()
        .any(|entry| entry.host == host && entry.session == session)
}

/// The hosts offering the match's project, in catalog order.
fn offer_hosts(sessions: &[SessionEntry], matched: &SessionMatch) -> Vec<String> {
    matched
        .offer_rows
        .iter()
        .filter_map(|row| sessions.get(*row)?.host.clone())
        .collect()
}

/// Labels a remote session with its host, as `host: session`.
fn session_label(entry: &SessionEntry) -> String {
    entry.host.as_ref().map_or_else(
        || entry.session.clone(),
        |host| format!("{host}: {}", entry.session),
    )
}

/// The row's host when its latest session listing failed.
fn offline_host<'state>(state: &'state State, entry: &SessionEntry) -> Option<&'state OfflineHost> {
    let host = entry.host.as_ref()?;
    state
        .offline_hosts
        .iter()
        .find(|offline| &offline.host == host)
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
    /// The host whose offer each project's row shows, by project ID.
    chosen_offer_hosts: HashMap<String, String>,
    /// A session awaiting confirmation before it is killed.
    kill_pending: Option<SessionEntry>,
    /// The window whose values the Appearance section edits.
    edited_window: DesktopWindow,
    shader_editor: Option<ShaderEditor>,
    shader_rows_offset: usize,
    cursor_demo_tick: usize,
    projects_editor: Option<ProfileProjectsEditor>,
    /// Connects on first use for server-owned state, such as profile membership and the tab
    /// title mode, which the desktop only follows.
    server: Option<MimuxClient>,
    pending: Option<PendingRequest>,
    refresh_pending: bool,
    projects_generation: u64,
    appearance_revision: u64,
    /// Account visibility for the pet and mimux-gui, which the picker saves itself.
    usage: UsageSection,
    pet: PetSection,
    selected_rows: [usize; Section::ALL.len()],
    scroll_offsets: [usize; Section::ALL.len()],
    notice: Option<Notice>,
    starting_desktop: bool,
    animation_frame: usize,
    targets: Vec<(Rect, Target)>,
    pointer: Option<Position>,
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    keymap: Keymap,
    configuration: &UserConfig,
    section: super::PickerSection,
) -> anyhow::Result<()> {
    let (choices, catalog_failure) = Choices::load(configuration.path()).await;
    let mut picker = Picker {
        port,
        keymap,
        choices,
        desktop: None,
        section: match section {
            super::PickerSection::Sessions => Section::Sessions,
            super::PickerSection::Profiles => Section::Profiles,
            super::PickerSection::Appearance => Section::Appearance,
            super::PickerSection::Usage => Section::Usage,
            super::PickerSection::Pet => Section::Pet,
        },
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
        refresh_pending: true,
        projects_generation: 0,
        appearance_revision: 0,
        usage: UsageSection::new(PetStateDirectory::from_environment()),
        pet: PetSection::new(mimux_client::local_server::pet_control::runtime_directory()),
        selected_rows: [0; Section::ALL.len()],
        scroll_offsets: [0; Section::ALL.len()],
        notice: catalog_failure.map(Notice::Failure),
        starting_desktop: false,
        animation_frame: 0,
        targets: Vec::new(),
        pointer: None,
    };
    picker.pet.refresh();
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
    let bus = zbus::Connection::session().await?;
    let desktop_proxy = desktop_bus::proxy(&bus, picker.port).await?;
    let mut updates = desktop_proxy.receive_signal("StateChanged").await?;
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(TICK_INTERVAL);
    let mut cursor_demo_tick = tokio::time::interval(cursor_demo::TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    cursor_demo_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut refreshed_at = Instant::now();
    exit_on_hangup()?;
    let mut startup: Option<DesktopStartup> = None;
    let mut usage_feed = UsageFeedReceiver::default();
    let mut redraw = true;
    let mut quitting = false;
    loop {
        if picker.pending.is_none() {
            if quitting {
                break;
            }
            if !picker.send_due_preview() && picker.refresh_pending {
                picker.refresh();
            }
        }
        usage_feed.open_once(picker.section == Section::Usage, picker.port);
        if redraw {
            picker.draw(terminal)?;
            redraw = false;
        }
        let command = tokio::select! {
            Some(_) = updates.next() => {
                picker.refresh_pending = true;
                refreshed_at = Instant::now();
                None
            }
            complete = async {
                match picker.pending.as_mut() {
                    Some(request) => request.future.as_mut().await,
                    None => std::future::pending().await,
                }
            } => {
                picker.pending = None;
                match complete(picker) {
                    Ok(changed) => redraw |= changed,
                    Err(error) => {
                        picker.notice = Some(Notice::Failure(format!("{error:#}")));
                        redraw = true;
                    }
                }
                None
            }
            event = events.next(), if !quitting => match event {
                Some(Ok(event)) => {
                    let (command, changed) = picker.handle_input(&event);
                    redraw |= changed;
                    command
                }
                Some(Err(error)) => return Err(error.into()),
                None => Some(PickerCommand::Quit),
            },
            feed = usage_feed.next() => {
                redraw |= picker.follow_usage_feed(feed);
                None
            }
            started = async {
                match startup.as_mut() {
                    Some(startup) => startup.await,
                    None => std::future::pending().await,
                }
            } => {
                startup = None;
                picker.finish_startup(started);
                redraw = true;
                None
            }
            _ = cursor_demo_tick.tick(), if picker.shader_editor.is_some() => {
                picker.cursor_demo_tick = picker.cursor_demo_tick.wrapping_add(1);
                redraw = true;
                None
            }
            _ = tick.tick() => {
                redraw |= picker.tick(startup.is_none(), &mut refreshed_at);
                None
            }
        };
        if !quitting && picker.handle_command(command, &mut startup, configuration) {
            quitting = true;
            picker.prepare_to_quit();
            redraw = true;
        }
        tokio::task::consume_budget().await;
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

/// Exits on hangup or termination even while a desktop request is in flight, as when mimux-gui
/// closes its Settings tab. The desktop drops the preview of a picker that exited.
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
    fn draw(&mut self, terminal: &mut ratatui::DefaultTerminal) -> io::Result<()> {
        // Synchronized frames keep cursor shaders from trailing through redrawn cells.
        crossterm::queue!(terminal.backend_mut(), BeginSynchronizedUpdate)?;
        let drawn = terminal.draw(|frame| self.render(frame)).map(|_| ());
        let ended = crossterm::execute!(terminal.backend_mut(), EndSynchronizedUpdate);
        drawn?;
        ended
    }

    fn handle_input(&mut self, event: &Event) -> (Option<PickerCommand>, bool) {
        let hovered = self.hovered_target();
        let command = self.input(event);
        let changed = input_redraws(event) || hovered != self.hovered_target();
        (command, changed)
    }

    fn handle_command(
        &mut self,
        command: Option<PickerCommand>,
        startup: &mut Option<DesktopStartup>,
        configuration: &UserConfig,
    ) -> bool {
        match command {
            None => {}
            Some(PickerCommand::Cancel) if self.dismiss() => {}
            Some(PickerCommand::Quit | PickerCommand::Cancel) => return true,
            Some(PickerCommand::OpenDesktop) if startup.is_none() && self.desktop.is_none() => {
                *startup = Some(self.start_desktop(configuration));
            }
            Some(command) => self.run(command),
        }
        false
    }

    fn prepare_to_quit(&mut self) {
        if self
            .pending
            .as_ref()
            .is_some_and(|request| request.kind == RequestKind::Mutation)
        {
            self.notice = Some(Notice::Hint(
                "Finishing the current change before closing…".to_owned(),
            ));
        } else {
            self.pending = None;
        }
    }

    fn screen(&self) -> Screen {
        if self.desktop.is_none() {
            Screen::Disconnected
        } else if self.kill_pending.is_some() {
            Screen::ConfirmKill
        } else if self.shader_editor.is_some() {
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
            Section::Usage => self.usage.row_count(),
            Section::Pet => pet::Field::ALL.len(),
        }
    }

    fn select_row(&mut self, row: usize) {
        let last = self.row_count(self.section).saturating_sub(1);
        self.selected_rows[self.section.index()] = row.min(last);
    }

    fn session_matches(&self) -> &[SessionMatch] {
        &self.session_matches
    }

    fn selected_session_match(&self) -> Option<&SessionMatch> {
        self.session_matches()
            .get(self.selected_rows[Section::Sessions.index()])
    }

    fn selected_session(&self) -> Option<&SessionEntry> {
        let desktop = self.desktop.as_ref()?;
        let matched = self.selected_session_match()?;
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
            let sessions = &desktop.state.catalog.sessions;
            search::collapse_host_offers(sessions, search::rank(sessions, &self.query), |entry| {
                self.chosen_offer_hosts.get(&entry.project) == entry.host.as_ref()
            })
        });
    }

    /// Shows the selected offer's project on the next or previous host that offers it.
    fn cycle_offer_host(&mut self, forward: bool) {
        let Some(matched) = self.selected_session_match() else {
            return;
        };
        let Some(entry) = self.selected_session() else {
            return;
        };
        let Some(desktop) = &self.desktop else {
            return;
        };
        let hosts = offer_hosts(&desktop.state.catalog.sessions, matched);
        if hosts.len() < 2 {
            return;
        }
        let Some(host) = cycle(&hosts, entry.host.as_ref(), forward) else {
            return;
        };
        let project = entry.project.clone();
        self.chosen_offer_hosts.insert(project.clone(), host);
        self.refresh_session_matches();
        let Some(desktop) = &self.desktop else {
            return;
        };
        let sessions = &desktop.state.catalog.sessions;
        if let Some(row) = self.session_matches.iter().position(|matched| {
            sessions
                .get(matched.catalog_row)
                .is_some_and(|entry| entry.host_offer && entry.project == project)
        }) {
            self.select_row(row);
        }
    }

    /// Closes the kill confirmation or shader editor, clears the project filter, discards
    /// project changes, or clears the search; false when nothing was left to dismiss.
    fn dismiss(&mut self) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|request| request.kind == RequestKind::LoadProjects)
        {
            self.pending = None;
            self.projects_generation = self.projects_generation.wrapping_add(1);
            return true;
        }
        if self.kill_pending.take().is_some() {
            return true;
        }
        if self.shader_editor.take().is_some() {
            self.schedule_preview();
            return true;
        }
        if let Some(editor) = &mut self.projects_editor
            && !editor.filter().is_empty()
        {
            editor.set_filter(String::new());
            return true;
        }
        if let Some(editor) = self.projects_editor.take() {
            self.projects_generation = self.projects_generation.wrapping_add(1);
            if editor.dirty() {
                self.notice = Some(Notice::Hint(format!(
                    "Closed {}'s project draft.",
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
        self.pointer = Some(Position::new(mouse.column, mouse.row));
        let browsing = self.desktop.is_some() && self.kill_pending.is_none();
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let (_, target) = self.hovered_target()?;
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

    fn hovered_target(&self) -> Option<(Rect, Target)> {
        let position = self.pointer?;
        self.targets
            .iter()
            .rev()
            .find(|(area, _)| area.contains(position))
            .copied()
    }

    /// Clicking a row selects it; clicking the selected row activates it.
    fn click(&mut self, target: Target) -> Option<PickerCommand> {
        if let Some(editing) = &mut self.shader_editor {
            let catalog = &self.choices.shaders;
            match target {
                Target::ShaderRole(position) => editing.show_role(catalog, position),
                Target::ShaderRow(position) if position == editing.row_position() => {
                    return Some(PickerCommand::Toggle);
                }
                Target::ShaderRow(position) => editing.move_to_row(catalog, position),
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
            Target::SelectProfile(row) => {
                self.select_row(row);
                Some(PickerCommand::Toggle)
            }
            Target::Command(command) => Some(command),
            Target::Search
            | Target::ProjectRow(_)
            | Target::ToggleProject(_)
            | Target::ShaderRole(_)
            | Target::ShaderRow(_) => None,
        }
    }

    fn start_desktop(&mut self, configuration: &UserConfig) -> DesktopStartup {
        let config = configuration.path().to_owned();
        let port = self.port;
        self.notice = None;
        self.starting_desktop = true;
        Box::pin(async move { super::gui::start(port, &config).await })
    }

    fn finish_startup(&mut self, result: Result<(), Error>) {
        self.starting_desktop = false;
        match result {
            Ok(()) => self.refresh_pending = true,
            Err(error) => self.notice = Some(Notice::Failure(error.to_string())),
        }
    }

    fn run(&mut self, command: PickerCommand) {
        if let Err(error) = self.execute(command) {
            self.notice = Some(Notice::Failure(format!("{error:#}")));
        }
    }

    fn execute(&mut self, command: PickerCommand) -> anyhow::Result<()> {
        if self.desktop.is_none() {
            if command == PickerCommand::Refresh {
                self.refresh();
            }
            return Ok(());
        }
        if self.shader_editor.is_some() {
            return self.edit_shaders(command);
        }
        if self.projects_editor.is_some() {
            return self.edit_profile_projects(command);
        }
        match command {
            PickerCommand::NextSection => self.section = self.section.next(),
            PickerCommand::PreviousSection => self.section = self.section.previous(),
            PickerCommand::ShowSessions => self.section = Section::Sessions,
            PickerCommand::ShowProfiles => self.section = Section::Profiles,
            PickerCommand::ShowAppearance => self.section = Section::Appearance,
            PickerCommand::ShowUsage => self.section = Section::Usage,
            PickerCommand::ShowPet => {
                self.section = Section::Pet;
                self.pet.refresh();
            }
            PickerCommand::Up => self.move_up(),
            PickerCommand::Down => self.move_down(),
            PickerCommand::Left => self.move_sideways(false),
            PickerCommand::Right => self.move_sideways(true),
            PickerCommand::First => self.select_row(0),
            PickerCommand::Last => self.select_row(usize::MAX),
            PickerCommand::Activate => self.activate()?,
            PickerCommand::Toggle if self.section == Section::Profiles => {
                self.select_profile(self.selected_row());
            }
            PickerCommand::EditProjects => self.open_profile_projects()?,
            PickerCommand::CloseSession => self.close_selected_session(),
            PickerCommand::KillSession => self.request_kill(),
            PickerCommand::Confirm => self.confirm_kill(),
            PickerCommand::Reset => self.inherit(),
            PickerCommand::Save => self.save(),
            PickerCommand::Revert => self.revert(),
            PickerCommand::Refresh => self.send(Action::Refresh),
            PickerCommand::Quit
            | PickerCommand::Cancel
            | PickerCommand::Toggle
            | PickerCommand::MoveUp
            | PickerCommand::MoveDown
            | PickerCommand::OpenDesktop => {}
        }
        Ok(())
    }

    fn edit_shaders(&mut self, command: PickerCommand) -> anyhow::Result<()> {
        let Some(editor) = &mut self.shader_editor else {
            return Ok(());
        };
        let catalog = &self.choices.shaders;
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
                if let Some(desktop) = &mut self.desktop {
                    desktop.draft.get_mut(self.edited_window).shaders = Some(stack);
                }
            }
            PickerCommand::Activate => self.shader_editor = None,
            PickerCommand::Save => {
                self.save();
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.schedule_preview();
        Ok(())
    }

    fn edit_profile_projects(&mut self, command: PickerCommand) -> anyhow::Result<()> {
        if self
            .pending
            .as_ref()
            .is_some_and(|request| request.kind == RequestKind::Mutation)
            && matches!(
                command,
                PickerCommand::Activate
                    | PickerCommand::MoveUp
                    | PickerCommand::MoveDown
                    | PickerCommand::Save
            )
        {
            self.notice = Some(Notice::Hint(
                "Wait for the current change to finish.".to_owned(),
            ));
            return Ok(());
        }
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
            PickerCommand::Save => self.save_profile_projects(),
            _ => {}
        }
        Ok(())
    }

    fn open_shader_editor(&mut self) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let catalog = &self.choices.shaders;
        let selection = match &desktop.draft.get(self.edited_window).shaders {
            Some(stack) => catalog.selection_of(stack),
            None => catalog.selection_of_paths(
                &desktop
                    .state
                    .inherited
                    .shaders
                    .iter()
                    .map(|shader| shader.path.clone())
                    .collect::<Vec<_>>(),
            ),
        };
        let Some(editor) = ShaderEditor::new(catalog, selection) else {
            self.notice = Some(Notice::Hint(
                "No shaders found in the Ghostty shader directory.".to_owned(),
            ));
            return;
        };
        self.shader_editor = Some(editor);
        self.cursor_demo_tick = 0;
        self.schedule_preview();
    }

    fn schedule_preview(&mut self) {
        self.appearance_revision = self.appearance_revision.wrapping_add(1);
        if let Some(desktop) = &mut self.desktop {
            desktop.preview_due = Some(Instant::now() + PREVIEW_DEBOUNCE);
        }
    }

    /// The draft, with the shader editor's highlighted shader standing in for its role.
    fn preview_appearance(&self) -> Option<Appearance> {
        let desktop = self.desktop.as_ref()?;
        let mut appearance = desktop.draft.clone();
        if let Some(editing) = &self.shader_editor {
            let catalog = &self.choices.shaders;
            if let Ok(stack) = editing.preview(catalog).stack(catalog) {
                appearance.get_mut(self.edited_window).shaders = Some(stack);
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

    fn move_sideways(&mut self, forward: bool) {
        match self.focus {
            Focus::Tabs if forward => self.section = self.section.next(),
            Focus::Tabs => self.section = self.section.previous(),
            Focus::Content if self.section == Section::Sessions => self.cycle_offer_host(forward),
            Focus::Content if self.section == Section::Usage => self.cycle_usage_choice(forward),
            Focus::Content if self.section == Section::Pet => self.change_pet(forward, false),
            Focus::Content => self.adjust(forward),
        }
    }

    fn activate(&mut self) -> anyhow::Result<()> {
        if self.focus == Focus::Tabs {
            self.focus = Focus::Content;
            return Ok(());
        }
        match self.section {
            Section::Sessions => self.open_selected_session(),
            Section::Profiles => return self.open_profile_projects(),
            Section::Appearance => self.adjust(true),
            Section::Usage => self.cycle_usage_choice(true),
            Section::Pet => self.change_pet(true, true),
        }
        Ok(())
    }

    fn change_pet(&mut self, forward: bool, activate: bool) {
        if let Err(error) = self.pet.apply(self.selected_row(), forward, activate) {
            self.notice = Some(Notice::Failure(format!("{error:#}")));
        }
    }

    /// Saves the selected account's next or previous choice, which the pet and mimux-gui take up
    /// from the saved file.
    fn cycle_usage_choice(&mut self, forward: bool) {
        let row = self.selected_row();
        if let Err(error) = self.usage.cycle(row, forward) {
            self.notice = Some(Notice::Failure(format!("{:#}", anyhow::Error::from(error))));
        }
    }

    /// Takes up the server's usage, keeping the Usage selection on a listed account; true when the
    /// section changed.
    fn follow_usage_feed(&mut self, feed: usage::UsageFeed) -> bool {
        let changed = self.usage.follow(feed);
        let row = &mut self.selected_rows[Section::Usage.index()];
        *row = (*row).min(self.usage.row_count().saturating_sub(1));
        changed
    }

    /// Animates the desktop startup and, while no startup runs, refreshes the desktop's state and
    /// the saved usage account choices every [`REFRESH_INTERVAL`]; true when a redraw is due.
    fn tick(&mut self, is_refresh_allowed: bool, refreshed_at: &mut Instant) -> bool {
        let mut redraw = false;
        if self.starting_desktop {
            self.animation_frame = self.animation_frame.wrapping_add(1);
            redraw = true;
        }
        if is_refresh_allowed && refreshed_at.elapsed() >= REFRESH_INTERVAL {
            *refreshed_at = Instant::now();
            self.refresh_pending = true;
            redraw |= self.section == Section::Usage && self.usage.follow_saved();
            redraw |= self.section == Section::Pet && self.pet.refresh();
        }
        redraw
    }

    fn request_kill(&mut self) {
        if self
            .selected_session()
            .is_some_and(|entry| !entry.in_profile)
        {
            self.notice = Some(Notice::Hint(
                "Add this project to the profile before managing its sessions.".to_owned(),
            ));
            return;
        }
        let Some(entry) = self.selected_session().cloned() else {
            return;
        };
        if entry.live {
            self.kill_pending = Some(entry);
        } else {
            self.notice = Some(Notice::Hint(format!(
                "{} is not running.",
                session_label(&entry)
            )));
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

    /// Sends a debounced preview, which lasts until this picker saves, reverts, or exits.
    fn send_due_preview(&mut self) -> bool {
        if self.pending.is_some() {
            return false;
        }
        match &mut self.desktop {
            Some(desktop) if desktop.preview_due.is_some_and(|due| due <= Instant::now()) => {
                desktop.preview_due = None;
            }
            _ => return false,
        }
        let Some(appearance) = self.preview_appearance() else {
            return false;
        };
        let action = Action::Preview {
            appearance: Box::new(appearance),
            owner: std::process::id(),
        };
        self.send(action);
        true
    }

    fn selected_field(&self) -> Option<Field> {
        if self.section != Section::Appearance {
            return None;
        }
        Field::ALL.get(self.selected_row()).copied()
    }

    fn adjust(&mut self, forward: bool) {
        match self.selected_field() {
            Some(Field::Shader) => {
                self.open_shader_editor();
                return;
            }
            Some(Field::TabTitle) => return self.cycle_tab_title(forward),
            Some(Field::EditedWindow) => {
                if let Some(window) = cycle(&DesktopWindow::ALL, Some(&self.edited_window), forward)
                {
                    self.edited_window = window;
                }
                return;
            }
            _ => {}
        }
        let (Some(field), Some(desktop)) = (self.selected_field(), self.desktop.as_mut()) else {
            return;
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
        let draft = desktop.draft.get_mut(self.edited_window);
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
                let points = draft
                    .padding
                    .as_ref()
                    .map_or(inherited.padding_points, |padding| *padding.as_ref());
                draft.padding = Padding::try_new(step(points, Padding::MIN, Padding::MAX))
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
            Field::EditedWindow | Field::Shader | Field::TabTitle => {}
            Field::Animation => {
                let current = draft.animate.unwrap_or(inherited.animate);
                draft.animate = cycle(&CustomShaderAnimation::CHOICES, Some(&current), forward);
            }
            Field::ShaderFps => {
                let current = draft.shader_fps.unwrap_or(inherited.shader_fps);
                draft.shader_fps = cycle(&ShaderFrameRate::CHOICES, Some(&current), forward);
            }
        }
        self.schedule_preview();
    }

    fn inherit(&mut self) {
        let (Some(field), Some(desktop)) = (self.selected_field(), self.desktop.as_mut()) else {
            return;
        };
        let draft = desktop.draft.get_mut(self.edited_window);
        match field {
            Field::EditedWindow | Field::TabTitle => return,
            Field::Font => draft.font = None,
            Field::FontSize => draft.font_size = None,
            Field::Theme => draft.theme = None,
            Field::Padding => draft.padding = None,
            Field::Opacity => draft.opacity = None,
            Field::Shader => draft.shaders = None,
            Field::Animation => draft.animate = None,
            Field::ShaderFps => draft.shader_fps = None,
        }
        self.schedule_preview();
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
    use anyhow::Context as _;
    use crossterm::event::KeyEvent;
    use mimux_models::{TerminalTabTitleMode, ghostty::InheritedAppearance};
    use mimux_wire::ghostty::{Catalog, ProfileEntry};
    use ratatui::{Terminal, backend::TestBackend};

    use super::{usage::UsageFeed, *};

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
            selected_rows: [0; Section::ALL.len()],
            scroll_offsets: [0; Section::ALL.len()],
            notice: None,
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

    #[test]
    fn search_cursor_stays_in_the_field_with_wide_and_combining_text() {
        for width in [38, 45, 100] {
            for query in [
                "界".repeat(64),
                "🦀".repeat(64),
                "e\u{301}".repeat(32),
                "a".repeat(64),
            ] {
                let mut picker = picker();
                type_text(&mut picker, &query);
                let mut terminal = Terminal::new(TestBackend::new(width, 18)).unwrap();
                terminal.draw(|frame| picker.render(frame)).unwrap();
                let cursor = terminal.get_cursor_position().unwrap();
                let search = picker
                    .targets
                    .iter()
                    .find_map(|(area, target)| matches!(target, Target::Search).then_some(*area))
                    .unwrap();
                assert!(
                    search.contains(cursor),
                    "{width} columns: {query:?}, cursor {cursor:?}, field {search:?}"
                );
                assert_eq!(terminal.backend().buffer()[cursor].symbol(), " ");
            }
        }
    }

    #[test]
    fn profiles_offer_enter_for_projects_and_space_for_activation() {
        let mut picker = picker();
        picker.section = Section::Profiles;
        assert_eq!(
            press(&mut picker, KeyCode::Enter, KeyModifiers::NONE),
            Some(PickerCommand::Activate)
        );
        assert_eq!(
            press(&mut picker, KeyCode::Char(' '), KeyModifiers::NONE),
            Some(PickerCommand::Toggle)
        );
        assert_eq!(picker.click(Target::Row(0)), Some(PickerCommand::Activate));
        assert_eq!(
            picker.click(Target::SelectProfile(1)),
            Some(PickerCommand::Toggle)
        );
        assert_eq!(picker.selected_row(), 1);
    }

    #[test]
    fn tab_gaps_and_underlines_are_clickable_and_hover_changes_only_the_target() {
        for (width, height) in [(38, 12), (45, 24), (100, 32)] {
            let mut picker = picker();
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| picker.render(frame)).unwrap();
            let tabs: Vec<_> = picker
                .targets
                .iter()
                .copied()
                .filter(|(_, target)| matches!(target, Target::Section(_)))
                .collect();
            let buffer = terminal.backend().buffer();
            let titles: String = (0..width)
                .map(|x| buffer[(x, tabs[0].0.y)].symbol().to_owned())
                .collect();
            for section in Section::ALL {
                assert!(
                    titles.contains(section.title())
                        || (section == Section::Appearance && titles.contains("Look")),
                    "{titles:?} at {width}"
                );
            }
            for pair in tabs.windows(2) {
                assert_eq!(pair[0].0.right(), pair[1].0.x);
            }
            for (area, target) in tabs {
                let before = terminal.backend().buffer().clone();
                let position = Position::new(area.right() - 1, area.bottom() - 1);
                let mouse = MouseEvent {
                    kind: MouseEventKind::Moved,
                    column: position.x,
                    row: position.y,
                    modifiers: KeyModifiers::NONE,
                };
                assert_eq!(picker.mouse(mouse), None);
                assert_eq!(picker.hovered_target(), Some((area, target)));
                terminal.draw(|frame| picker.render(frame)).unwrap();
                assert_ne!(
                    terminal.backend().buffer()[position].bg,
                    before[position].bg
                );
                assert_eq!(
                    terminal.backend().buffer()[(width - 1, 0)],
                    before[(width - 1, 0)]
                );
                picker.mouse(MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    ..mouse
                });
                assert_eq!(Target::Section(picker.section), target);
            }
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

    #[test]
    fn pet_settings_follow_the_pet_and_send_keyboard_and_mouse_changes() -> anyhow::Result<()> {
        use std::os::unix::net::UnixDatagram;

        use mimux_client::local_server::pet_control;
        use mimux_wire::pet::{
            Attachment, DeskRequest, DeskSettings, FloorChoice, Scale, WalkingChoice, WidgetScale,
            WidgetStyle,
        };

        let directory = tempfile::tempdir()?;
        let socket = UnixDatagram::bind(directory.path().join(pet_control::SOCKET_FILE_NAME))?;
        socket.set_read_timeout(Some(Duration::from_secs(1)))?;
        let settings = DeskSettings {
            is_pet_visible: true,
            is_usage_visible: true,
            scale: Scale::One,
            usage_style: WidgetStyle::Card,
            usage_attachment: Attachment::Free,
            is_usage_five_hour_shown: false,
            usage_scale: WidgetScale::ONE,
            floor: FloorChoice::ScreenBottom,
            walking: WalkingChoice::DefaultWidth,
        };
        let path = directory.path().join(pet_control::SETTINGS_FILE_NAME);
        std::fs::write(&path, serde_json::to_vec(&settings)?)?;
        let mut picker = picker();
        picker.pet = PetSection::new(Some(directory.path().to_owned()));
        picker.section = Section::Usage;
        let show = press(&mut picker, KeyCode::Char('5'), KeyModifiers::NONE).unwrap();
        picker.execute(show)?;
        assert_eq!(picker.section, Section::Pet);
        assert!(row_text(&mut picker, 0).contains("Shown"));
        picker.select_row(1);
        let change = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
        picker.execute(change)?;
        let mut bytes = [0; 1024];
        let count = socket.recv(&mut bytes)?;
        assert_eq!(
            serde_json::from_slice::<DeskRequest>(&bytes[..count])?,
            DeskRequest::SetScale {
                scale: Scale::OneAndHalf
            }
        );

        for (width, height) in [(38, 12), (45, 24), (100, 32)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            terminal.draw(|frame| picker.render(frame))?;
            let area = Rect::new(0, 0, width, height);
            assert!(
                picker
                    .targets
                    .iter()
                    .all(|(target, _)| target.intersection(area) == *target)
            );
        }
        let action = picker
            .click(Target::Adjust {
                row: 8,
                forward: true,
            })
            .unwrap();
        picker.execute(action)?;
        let count = socket.recv(&mut bytes)?;
        assert_eq!(
            serde_json::from_slice::<DeskRequest>(&bytes[..count])?,
            DeskRequest::SetUsageVisible { is_visible: false }
        );
        std::fs::write(
            &path,
            serde_json::to_vec(&DeskSettings {
                scale: Scale::Half,
                ..settings
            })?,
        )?;
        picker.pet.refresh();
        assert!(row_text(&mut picker, 1).contains("50%"));
        std::fs::remove_file(path)?;
        picker.pet.refresh();
        assert!(picker.pet.settings.is_none());
        assert!(picker.pet.apply(0, true, true).is_err());
        Ok(())
    }

    #[test]
    fn usage_lists_agent_rows_the_sidebar_and_a_lone_account_and_arrows_and_clicks_save_them()
    -> anyhow::Result<()> {
        use mimux_client::local_server::usage_display;
        use mimux_models::{agents::AgentHarness, claude_usage::ClaudeAccountName};
        use mimux_wire::usage_display::{AccountVisibility, SidebarAgentRows, SidebarUsageWindows};

        let home = tempfile::tempdir()?;
        let mut picker = picker();
        let (state, section) = usage::tests::section_in(&home);
        picker.usage = section;
        for _ in 0..2 {
            let next = press(&mut picker, KeyCode::Tab, KeyModifiers::NONE).unwrap();
            picker.execute(next)?;
        }
        let usage = press(&mut picker, KeyCode::Char('4'), KeyModifiers::NONE).unwrap();
        picker.execute(usage)?;
        assert_eq!(picker.section, Section::Usage);
        assert_eq!(picker.screen(), Screen::Usage);
        let agent_rows = row_text(&mut picker, 0);
        for expected in ["Agent rows", "Detailed", "how it ended"] {
            assert!(
                agent_rows.contains(expected),
                "{agent_rows:?} lacks {expected:?}"
            );
        }
        let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
        picker.execute(right)?;
        assert_eq!(
            usage_display::read_choices(&state).agent_rows,
            SidebarAgentRows::Compact
        );
        picker
            .usage
            .follow(UsageFeed::Following(usage::tests::snapshot(&[(
                "main",
                AgentHarness::ClaudeCode,
                usage::tests::sampled(),
            )])));
        let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
        picker.execute(down)?;
        let main = ClaudeAccountName::try_new("main".to_owned())?;
        let saved = || usage_display::read_accounts_shown(&state).visibility(&main);

        let sidebar = row_text(&mut picker, 1);
        for expected in ["Sidebar usage", "Fuller window", "whichever is fuller"] {
            assert!(sidebar.contains(expected), "{sidebar:?} lacks {expected:?}");
        }
        let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
        picker.execute(right)?;
        assert_eq!(
            usage_display::read_choices(&state).sidebar_windows,
            SidebarUsageWindows::WeekWithFiveHour
        );
        let week = row_text(&mut picker, 1);
        assert!(week.contains("Week, 5h beside"), "{week:?}");
        let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
        picker.execute(down)?;
        let shown = row_text(&mut picker, 2);
        for expected in ["main", "Claude", "Show", "shown · current"] {
            assert!(shown.contains(expected), "{shown:?} lacks {expected:?}");
        }
        let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
        picker.execute(right)?;
        assert_eq!(saved(), AccountVisibility::Hide);
        let hidden = row_text(&mut picker, 2);
        assert!(
            hidden.contains("Hide") && hidden.contains("hidden"),
            "{hidden:?}"
        );
        let previous = picker
            .targets
            .iter()
            .find_map(|(_, target)| {
                matches!(
                    target,
                    Target::Adjust {
                        row: 2,
                        forward: false
                    }
                )
                .then_some(*target)
            })
            .context("the row offers its previous choice")?;
        let left = picker.click(previous).unwrap();
        picker.execute(left)?;
        assert_eq!(saved(), AccountVisibility::Show);
        assert!(picker.notice.is_none());
        picker.selected_rows[Section::Usage.index()] = 4;
        picker.follow_usage_feed(UsageFeed::Following(usage::tests::snapshot(&[])));
        assert_eq!(picker.selected_row(), 0);
        Ok(())
    }

    #[test]
    fn each_project_shows_one_host_offer_that_arrows_move_between_hosts() {
        let mut picker = picker();
        let mut state = state();
        let offer = |host: &str, session: &str| SessionEntry {
            host: Some(host.to_owned()),
            host_offer: true,
            ..entry(session, "Mux", false)
        };
        state
            .catalog
            .sessions
            .splice(3..3, [offer("notebook", "mux-3"), offer("rig", "mux")]);
        state.offline_hosts.push(OfflineHost {
            host: "rig".to_owned(),
            reason: "cannot reach rig".to_owned(),
        });
        picker.update(state);
        assert_eq!(picker.session_matches().len(), 7);
        picker.select_row(3);
        let text = row_text(&mut picker, 3);
        assert!(text.contains("+ ◀ notebook ▶ mux-3"), "{text}");
        assert!(text.contains("↵ start"), "{text}");

        let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
        picker.execute(right).unwrap();
        assert_eq!(picker.selected_row(), 3);
        let text = row_text(&mut picker, 3);
        assert!(text.contains("+ ◀ rig ▶ mux"), "{text}");
        assert!(text.contains("◌ offline"), "{text}");
        picker.execute(PickerCommand::Activate).unwrap();
        assert!(
            picker.notice
                == Some(Notice::Failure(
                    "rig is unreachable: cannot reach rig".to_owned()
                ))
        );

        picker.set_query("rig".to_owned());
        assert_eq!(picker.session_matches().len(), 1);
        assert!(row_text(&mut picker, 0).contains("+ rig: mux"));
        picker.set_query(String::new());
        let left = press(&mut picker, KeyCode::Left, KeyModifiers::NONE).unwrap();
        picker.select_row(3);
        picker.execute(left).unwrap();
        assert!(row_text(&mut picker, 3).contains("notebook ▶ mux-3"));
    }

    #[test]
    fn remote_rows_carry_their_host_and_reflect_its_reachability() {
        let mut picker = picker();
        let mut state = state();
        state.catalog.sessions.extend([
            SessionEntry {
                host: Some("notebook".to_owned()),
                ..entry("mux-4", "Mux", true)
            },
            SessionEntry {
                host: Some("notebook".to_owned()),
                ..entry("gtl", "Gateway", true)
            },
            SessionEntry {
                host: Some("notebook".to_owned()),
                ..entry("mux-5", "Mux", false)
            },
        ]);
        state.remote_tabs.push(RemoteSessionEntry {
            host: "notebook".to_owned(),
            session: "gtl".to_owned(),
        });
        picker.update(state.clone());
        picker.set_query("notebook".to_owned());
        assert_eq!(picker.session_matches().len(), 3);
        let text = row_text(&mut picker, 0);
        assert!(text.contains("notebook: gtl"), "{text}");
        assert!(text.contains("↵ switch"), "{text}");
        let text = row_text(&mut picker, 1);
        assert!(text.contains("notebook: mux-4"), "{text}");
        assert!(text.contains("▸ running"), "{text}");
        picker.set_query("mux-5".to_owned());
        assert!(row_text(&mut picker, 0).contains("↵ start"));

        state.offline_hosts.push(OfflineHost {
            host: "notebook".to_owned(),
            reason: "cannot reach notebook".to_owned(),
        });
        picker.update(state);
        assert!(row_text(&mut picker, 0).contains("↵ attach"));
        picker.set_query("notebook".to_owned());
        assert!(row_text(&mut picker, 1).contains("◌ offline"));
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|frame| picker.render(frame)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert!(
            screen.contains("notebook is unreachable: cannot reach notebook"),
            "{screen}"
        );

        let kill = press(&mut picker, KeyCode::Char('k'), KeyModifiers::CONTROL).unwrap();
        picker.execute(kill).unwrap();
        assert_eq!(
            picker
                .kill_pending
                .as_ref()
                .and_then(|entry| entry.host.as_deref()),
            Some("notebook")
        );
    }

    #[test]
    fn outside_projects_are_searchable_dimmed_and_offer_to_add_and_open() {
        let mut picker = picker();
        let mut state = state();
        state.catalog.sessions[3].in_profile = false;
        picker.update(state);
        picker.set_query("gtl".to_owned());
        assert!(!picker.selected_session().unwrap().in_profile);
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|frame| picker.render(frame)).unwrap();
        let area = picker
            .targets
            .iter()
            .find_map(|(area, target)| (*target == Target::Row(0)).then_some(*area))
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert!(area.positions().any(|position| {
            buffer[position].symbol() == "g"
                && buffer[position]
                    .modifier
                    .contains(ratatui::style::Modifier::DIM)
        }));
        let text: String = area
            .positions()
            .map(|position| buffer[position].symbol())
            .collect();
        assert!(text.contains("add & open"), "{text}");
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
            picker.execute(command).unwrap();
        }
        assert_eq!(picker.screen(), Screen::Tabs);

        let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
        picker.execute(right).unwrap();
        assert_eq!(picker.section, Section::Profiles);
        let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
        picker.execute(down).unwrap();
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
        picker.kill_pending = Some(entry("gtl", "Gateway", true));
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
        picker.execute(kill).unwrap();
        assert_eq!(picker.kill_pending, None);
        assert!(matches!(picker.notice, Some(Notice::Hint(_))));

        picker.set_query("gtl-1".to_owned());
        picker.execute(kill).unwrap();
        assert_eq!(
            picker
                .kill_pending
                .as_ref()
                .map(|entry| entry.session.as_str()),
            Some("gtl-1")
        );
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
        picker.execute(add).unwrap();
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
        picker.execute(reorder).unwrap();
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
        window_shader_names(appearance, DesktopWindow::Main)
    }

    fn window_shader_names(appearance: &Appearance, window: DesktopWindow) -> Option<Vec<String>> {
        appearance.get(window).shaders.as_ref().map(|stack| {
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
    async fn leaving_the_shader_editor_keeps_selections_and_ends_browsing_previews() {
        let mut picker = picker();
        let stack = picker
            .choices
            .shaders
            .selection_of_paths(&[shaders::tests::shader_path("tail")])
            .stack(&picker.choices.shaders)
            .unwrap();
        let desktop = picker.desktop.as_mut().unwrap();
        desktop.state.appearance.main.shaders = Some(stack.clone());
        desktop.draft.main.shaders = Some(stack);
        picker.section = Section::Appearance;
        let shader_row = Field::ALL
            .iter()
            .position(|field| *field == Field::Shader)
            .unwrap();
        picker.select_row(shader_row);
        picker.execute(PickerCommand::Activate).unwrap();
        assert_eq!(picker.screen(), Screen::Shaders);

        assert_eq!(
            press(&mut picker, KeyCode::Char('r'), KeyModifiers::NONE),
            None
        );
        picker.execute(PickerCommand::Down).unwrap();
        let draft = &picker.desktop.as_ref().unwrap().draft;
        assert_eq!(shader_names(draft), Some(vec!["tail".to_owned()]));
        assert_eq!(
            shader_names(&picker.preview_appearance().unwrap()),
            Some(vec!["stardust".to_owned()])
        );

        assert!(picker.dismiss());
        assert_eq!(picker.screen(), Screen::Appearance);
        assert_eq!(
            shader_names(&picker.preview_appearance().unwrap()),
            Some(vec!["tail".to_owned()])
        );

        picker.execute(PickerCommand::Activate).unwrap();
        for command in [PickerCommand::Down, PickerCommand::Activate] {
            picker.execute(command).unwrap();
        }
        assert_eq!(picker.screen(), Screen::Appearance);
        assert_eq!(
            shader_names(&picker.desktop.as_ref().unwrap().draft),
            Some(vec!["tail".to_owned()])
        );
    }

    #[tokio::test]
    async fn selecting_a_shader_changes_the_draft_until_ctrl_s_saves_it_with_the_rest() {
        let mut picker = picker();
        let font_size = Some(FontSize::try_new(18).unwrap());
        picker.desktop.as_mut().unwrap().draft.main.font_size = font_size.clone();
        picker.section = Section::Appearance;
        let shader_row = Field::ALL
            .iter()
            .position(|field| *field == Field::Shader)
            .unwrap();
        picker.select_row(shader_row);
        picker.execute(PickerCommand::Activate).unwrap();
        for command in [PickerCommand::Down, PickerCommand::Toggle] {
            picker.execute(command).unwrap();
        }
        assert!(picker.pending.is_none());
        let draft = &picker.desktop.as_ref().unwrap().draft;
        assert_eq!(shader_names(draft), Some(vec!["tail".to_owned()]));
        assert_eq!(draft.main.font_size, font_size);
        assert_eq!(picker.screen(), Screen::Shaders);

        let save = press(&mut picker, KeyCode::Char('s'), KeyModifiers::CONTROL).unwrap();
        assert_eq!(save, PickerCommand::Save);
        picker.execute(save).unwrap();
        assert!(
            picker
                .pending
                .as_ref()
                .is_some_and(|request| request.kind == RequestKind::Mutation)
        );
        assert_eq!(picker.screen(), Screen::Shaders);
    }

    #[tokio::test]
    async fn appearance_rows_edit_the_window_the_window_row_selects() {
        let mut picker = picker();
        picker.section = Section::Appearance;
        let row = |field| Field::ALL.iter().position(|row| *row == field).unwrap();
        picker.select_row(row(Field::EditedWindow));
        picker.execute(PickerCommand::Right).unwrap();
        assert_eq!(picker.edited_window, DesktopWindow::Quake);
        picker.execute(PickerCommand::Reset).unwrap();
        assert_eq!(picker.edited_window, DesktopWindow::Quake);

        picker.select_row(row(Field::FontSize));
        picker.execute(PickerCommand::Left).unwrap();

        picker.select_row(row(Field::Shader));
        picker.execute(PickerCommand::Activate).unwrap();
        for command in [PickerCommand::Down, PickerCommand::Toggle] {
            picker.execute(command).unwrap();
        }
        assert!(picker.dismiss());
        picker.select_row(row(Field::Animation));
        picker.execute(PickerCommand::Right).unwrap();

        let draft = &picker.desktop.as_ref().unwrap().draft;
        assert_eq!(
            window_shader_names(draft, DesktopWindow::Quake),
            Some(vec!["tail".to_owned()])
        );
        assert!(draft.quake.animate.is_some());
        assert!(draft.quake.font_size.is_some());
        for window in [DesktopWindow::Main, DesktopWindow::Ask] {
            assert_eq!(
                *draft.get(window),
                mimux_models::ghostty::WindowAppearance::default()
            );
        }

        picker.execute(PickerCommand::Reset).unwrap();
        let draft = &picker.desktop.as_ref().unwrap().draft;
        assert_eq!(draft.quake.animate, None);
        assert!(draft.quake.shaders.is_some());
    }
}
