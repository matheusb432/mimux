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
    ask::AskSection,
    keymap::{KeyChord, PickerCommand, Screen},
    pet::PetSection,
    profile_projects::ProfileProjectsEditor,
    requests::{PendingRequest, RequestKind},
    shaders::ShaderEditor,
    usage::{UsageFeedReceiver, UsageSection},
};
use crate::{config::UserConfig, error::Error};

mod ask;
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
    Ask,
}

impl Section {
    const ALL: [Self; 6] = [
        Self::Sessions,
        Self::Profiles,
        Self::Appearance,
        Self::Usage,
        Self::Pet,
        Self::Ask,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Sessions => 0,
            Self::Profiles => 1,
            Self::Appearance => 2,
            Self::Usage => 3,
            Self::Pet => 4,
            Self::Ask => 5,
        }
    }

    const fn screen(self) -> Screen {
        match self {
            Self::Sessions => Screen::Sessions,
            Self::Profiles => Screen::Profiles,
            Self::Appearance => Screen::Appearance,
            Self::Usage => Screen::Usage,
            Self::Pet => Screen::Pet,
            Self::Ask => Screen::Ask,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Sessions => "Sessions",
            Self::Profiles => "Profiles",
            Self::Appearance => "Appearance",
            Self::Usage => "Usage",
            Self::Pet => "Pet",
            Self::Ask => "Ask",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Sessions => Self::Profiles,
            Self::Profiles => Self::Appearance,
            Self::Appearance => Self::Usage,
            Self::Usage => Self::Pet,
            Self::Pet => Self::Ask,
            Self::Ask => Self::Sessions,
        }
    }

    const fn previous(self) -> Self {
        match self {
            Self::Sessions => Self::Ask,
            Self::Ask => Self::Pet,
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
    /// The Ask window's launcher, which the picker saves in Mimux's configuration itself.
    ask: AskSection,
    selected_rows: [usize; Section::ALL.len()],
    scroll_offsets: [usize; Section::ALL.len()],
    notice: Option<Notice>,
    /// Why the shader catalog did not load, shown once the desktop connects, since connecting
    /// clears earlier notices.
    catalog_failure: Option<String>,
    /// The failure the latest refresh showed, which a later answer clears.
    refresh_failure: Option<String>,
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
            super::PickerSection::Ask => Section::Ask,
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
        ask: AskSection::new(
            configuration.path().to_owned(),
            ask::path_launchers(&std::env::var_os("PATH").unwrap_or_default()),
        ),
        selected_rows: [0; Section::ALL.len()],
        scroll_offsets: [0; Section::ALL.len()],
        notice: catalog_failure.clone().map(Notice::Failure),
        catalog_failure,
        refresh_failure: None,
        starting_desktop: false,
        animation_frame: 0,
        targets: Vec::new(),
        pointer: None,
    };
    picker.pet.refresh();
    picker.ask.refresh();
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
            Section::Ask => 1,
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

    /// Selects the row of `session` on `host`, when the session list shows it.
    fn select_session(&mut self, host: Option<&String>, session: &str) {
        let Some(desktop) = &self.desktop else {
            return;
        };
        let sessions = &desktop.state.catalog.sessions;
        if let Some(row) = self.session_matches.iter().position(|matched| {
            sessions
                .get(matched.catalog_row)
                .is_some_and(|entry| entry.host.as_ref() == host && entry.session == session)
        }) {
            self.selected_rows[Section::Sessions.index()] = row;
        }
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
            MouseEventKind::ScrollUp if browsing && self.shader_editor.is_some() => {
                Some(PickerCommand::Up)
            }
            MouseEventKind::ScrollDown if browsing && self.shader_editor.is_some() => {
                Some(PickerCommand::Down)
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
        Box::pin(async move { super::launcher::start(port, &config).await })
    }

    fn finish_startup(&mut self, result: Result<(), Error>) {
        self.starting_desktop = false;
        match result {
            Ok(()) => self.refresh_pending = true,
            Err(error) => self.notice = Some(Notice::Failure(error.to_string())),
        }
    }

    fn run(&mut self, command: PickerCommand) {
        if let Err(error) = self.apply_command(command) {
            self.notice = Some(Notice::Failure(format!("{error:#}")));
        }
    }

    fn apply_command(&mut self, command: PickerCommand) -> anyhow::Result<()> {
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
            PickerCommand::ShowAsk => {
                self.section = Section::Ask;
                self.ask.refresh();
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
            Focus::Content if self.section == Section::Ask => self.cycle_ask_launcher(forward),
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
            Section::Ask => self.cycle_ask_launcher(true),
        }
        Ok(())
    }

    fn change_pet(&mut self, forward: bool, activate: bool) {
        if let Err(error) = self.pet.apply(self.selected_row(), forward, activate) {
            self.notice = Some(Notice::Failure(format!("{error:#}")));
        }
    }

    /// Saves the next or previous launcher, which the Ask window reads before its next
    /// conversation starts.
    fn cycle_ask_launcher(&mut self, forward: bool) {
        if let Err(error) = self.ask.cycle(forward) {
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
            redraw |= self.section == Section::Ask && self.ask.refresh();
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
        let selected_session = sessions_changed
            .then(|| {
                self.selected_session()
                    .map(|entry| (entry.host.clone(), entry.session.clone()))
            })
            .flatten();
        if let Some(desktop) = &mut self.desktop {
            if desktop.state == state {
                return false;
            }
            // An unedited draft follows appearance saved elsewhere, so saving it cannot undo
            // that save. While a preview shows, the appearance may be the preview's.
            let saved_elsewhere =
                desktop.state.preview_owner.is_none() && state.preview_owner.is_none();
            if saved_elsewhere && desktop.draft == desktop.state.appearance {
                desktop.draft = state.appearance.clone();
            }
            desktop.state = state;
        } else {
            self.choices.include(&state);
            self.notice = self.catalog_failure.take().map(Notice::Failure);
            self.desktop = Some(Connected {
                draft: state.appearance.clone(),
                state,
                preview_due: None,
            });
        }
        if sessions_changed {
            self.refresh_session_matches();
            if let Some((host, session)) = selected_session {
                self.select_session(host.as_ref(), &session);
            }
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
mod tests;
