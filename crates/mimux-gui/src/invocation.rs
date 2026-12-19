use std::{
    ffi::OsString,
    num::{NonZeroU16, NonZeroU64},
    path::PathBuf,
};

use clap::{Args, Parser, Subcommand, ValueEnum};
use mimux_models::{
    HostSession, RemoteHost, SessionName, connections::ConfiguredServerPort,
    ghostty::config::ShaderFrameRate,
};

use crate::{dev_glass_light::GlassLightPreset, dev_tab_glow::TabGlowPreset};

#[path = "../../cli_version.rs"]
mod cli_version;

/// Opens the native Mimux terminal for a local server, or raises the one already open.
#[derive(Debug, Parser)]
#[command(name = "mimux-gui", version = cli_version::VERSION.as_str())]
pub(crate) struct Invocation {
    /// Local server port. Defaults to `MIMUX_PORT`, then `server.port` in the Mimux
    /// configuration, then the server's default.
    #[arg(long, global = true)]
    pub port: Option<ConfiguredServerPort>,
    /// Profile to select, by name or id. A running window switches to it. The quake and Ask
    /// windows have no profile of their own.
    #[arg(long)]
    pub profile: Option<String>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Reports whether the window for the port is running.
    Status,
    /// Closes the window for the port and waits until it exits.
    Stop,
    /// Shows a session in the window for the port as the Agents panel's Open does: selects its
    /// tab, reattaches a stopped one, or opens it, adding its project to the profile. Raises the
    /// running window, or starts one that opens the session once it restored its tabs.
    Open(OpenArguments),
    /// Opens the next distinct agent tab needing you, as `open` does. Starts with the first
    /// when no pending tab has focus. Leaves the windows alone when none needs you.
    Pending,
    /// Opens the Settings tab in the main window.
    Settings,
    /// Opens the quake window for the port, a drop-down terminal with its own sessions that
    /// Mimux's GNOME Shell extension docks and toggles, or raises the one already open. Without
    /// the extension it is an ordinary window, which a desktop keybinding can raise.
    Quake(QuakeArguments),
    /// Opens the Ask window for the port, which holds a Claude Code conversation for each project
    /// and a plain one, or raises the one already open.
    Ask(AskArguments),
    /// Opens the git window for the port, which shows the git module's projects and the diffs
    /// `gtl diff` opens, or raises the one already open.
    Git(GitArguments),
    /// Development only: draws invented state without a server.
    #[command(flatten)]
    Development(DevelopmentCommand),
    /// Internal: links custom shaders and draws their pictures for the window that started it,
    /// answering on standard output what it asks on standard input until that closes.
    #[command(name = "shader-workshop", hide = true)]
    ShaderWorkshop(ShaderWorkshopArguments),
}

#[derive(Debug, Args)]
pub(crate) struct ShaderWorkshopArguments {
    #[command(flatten)]
    pub source: ShaderWorkshopSource,
    /// The DRM device file of the GPU the window draws on, which the workshop links on so the
    /// window can load its program binaries.
    #[arg(long)]
    pub drm_node: Option<PathBuf>,
}

/// The configuration the window reads.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub(crate) struct ShaderWorkshopSource {
    /// The window reads the user's Ghostty configuration with the appearance choices in this
    /// file.
    #[arg(long, conflicts_with = "config")]
    pub appearance: Option<PathBuf>,
    /// The window reads only this Ghostty configuration file.
    #[arg(long)]
    pub config: Option<PathBuf>,
}

/// Commands that draw invented state without a server, for development checks.
#[derive(Debug, Subcommand)]
pub(crate) enum DevelopmentCommand {
    /// Development only: draws the Agents sidebar with invented agents, without a server, and
    /// writes it to a PNG file.
    #[command(name = "dev-agents", hide = true)]
    Agents(DevAgentsArguments),
    /// Development only: draws the tab row with invented sessions, opens one tab's menu, without a
    /// server, and writes the window with its menu to a PNG file.
    #[command(name = "dev-tab-menu", hide = true)]
    TabMenu(DevTabMenuArguments),
    /// Development only: draws the tab row with invented project tabs, without a server, drags
    /// them with input emulated through GNOME's remote desktop, and writes the window mid-drag
    /// and after each drop to PNG files.
    #[command(name = "dev-tab-drag", hide = true)]
    TabDrag(DevTabDragArguments),
    /// Development only: runs a program on a local pseudo-terminal in a window that draws it as
    /// a session tab does, configured only by one Ghostty configuration file and without a
    /// server. The window closes when the program exits.
    #[command(name = "dev-terminal", hide = true)]
    Terminal(DevTerminalArguments),
    /// Development only: draws invented terminal text in a window in the private GNOME Shell of
    /// `gnome-shell/harness/session.sh`, or in a Hyprland session, and fails unless the screen
    /// shows the terminal's frame pixel for pixel.
    #[command(name = "dev-scale-check", hide = true)]
    ScaleCheck(DevScaleCheckArguments),
    /// Development only: draws the Ask window's header bar over invented conversation text,
    /// without a server, and writes the window to a PNG file.
    #[command(name = "dev-ask", hide = true)]
    Ask(DevAskArguments),
    /// Development only: records the private GNOME Shell's monitor to a `WebM` file while a
    /// command runs, through Mutter's screen cast and the session's `PipeWire`.
    #[command(name = "dev-record", hide = true)]
    Record(DevRecordArguments),
    /// Development only: opens the task picker on invented pwf tasks and options over invented
    /// terminal text, without a server, and writes the window to a PNG file.
    #[command(name = "dev-task-picker", hide = true)]
    TaskPicker(DevTaskPickerArguments),
    /// Development only: measures how long the GTK main thread spends drawing the terminal in
    /// the session window's chrome under a load, and whether the window misses refreshes, and
    /// writes its frame log, draw log, and report into a directory.
    #[command(name = "dev-frame-budget", hide = true)]
    FrameBudget(DevFrameBudgetArguments),
}

#[derive(Debug, Args)]
pub(crate) struct DevTaskPickerArguments {
    /// What the picker shows.
    #[arg(long, value_enum)]
    pub scene: DevTaskPickerScene,
    /// How strongly the shown tab glows, from a named look; without it, as the window draws it.
    #[arg(long, value_enum)]
    pub tab_glow: Option<TabGlowPreset>,
    /// Where to write the picture.
    #[arg(long)]
    pub output: PathBuf,
    /// The light on the glass.
    #[arg(long, value_enum, default_value_t)]
    pub glass_light: GlassLightPreset,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum DevTaskPickerScene {
    /// The tasks with the first highlighted and its preview beside them.
    Default,
    /// Two tasks marked, several snippets, an agent, an effort, a model, and a prompt chosen, and
    /// another project's task refused a mark.
    Options,
    /// pwf's server does not answer, so neither tasks nor options read.
    Failed,
    /// The default scene in a window too narrow for the preview.
    Narrow,
    /// The options scene in a small window, which the card shrinks into.
    Small,
    /// A title two tasks still match, with Page Down on the New task row after them and pwf's
    /// draft of it in the preview.
    NewTitle,
    /// A title with a shorthand body that no task matches, so the New task row is alone, with
    /// pwf's draft of it.
    NewShorthand,
    /// The shorthand while the shown tab is outside every project, which blocks the New task row.
    NewOutside,
    /// The shorthand with two tasks marked, which the new task joins, and options chosen.
    NewMarked,
    /// After Alt+Enter added the title: the search cleared and the new task listed.
    NewAdded,
    /// After Ctrl+Enter on the shorthand, whose add got no answer from pwf.
    NewFailed,
    /// Two tasks marked, then a search that hides both.
    Marked,
    /// Alt+G on a task whose pwf group holds a task an agent runs, which stays unmarked.
    MarkedGroup,
}

#[derive(Debug, Args)]
pub(crate) struct DevAskArguments {
    /// Where to write the picture.
    #[arg(long)]
    pub output: PathBuf,
    /// Draws a conversation that is starting: the header says so over an empty terminal.
    #[arg(long)]
    pub starting: bool,
    /// The light on the glass.
    #[arg(long, value_enum, default_value_t)]
    pub glass_light: GlassLightPreset,
}

#[derive(Debug, Args)]
pub(crate) struct DevAgentsArguments {
    /// Which invented agents to draw.
    #[arg(long, value_enum)]
    pub scene: DevAgentsScene,
    /// The sidebar's width in logical pixels.
    #[arg(long, default_value_t = 340)]
    pub width: i32,
    /// Panel scenes: how strongly the shown tab glows, from a named look; without it, as the
    /// window draws it.
    #[arg(long, value_enum)]
    pub tab_glow: Option<TabGlowPreset>,
    /// What the catalog editor shows in its panel scene.
    #[arg(long, value_enum, default_value_t)]
    pub catalog_editor: DevCatalogEditorState,
    /// How rows mark their running subagents.
    #[arg(long, value_enum, default_value_t)]
    pub subagent_mark: crate::dev_agents::DevSubagentMark,
    /// Where to write the picture.
    #[arg(long)]
    pub output: PathBuf,
    /// Glass scenes: the blur's radius in logical pixels, as CSS `blur()` takes it.
    #[arg(long)]
    pub blur_radius: Option<f32>,
    /// Glass scenes: the Kawase passes that reach the radius.
    #[arg(long)]
    pub blur_passes: Option<u8>,
    /// Glass scenes: the blurred picture's saturation, as CSS `saturate()` takes it.
    #[arg(long)]
    pub saturation: Option<f32>,
    /// Glass scenes: the blurred picture's brightness, as CSS `brightness()` takes it.
    #[arg(long)]
    pub brightness: Option<f32>,
    /// Glass scenes: the tint over the blurred picture, a CSS color.
    #[arg(long)]
    pub tint: Option<String>,
    /// Glass scenes with a shader: a custom shader file that runs instead of the invented
    /// landscape; repeat it to chain shaders in order, as Ghostty's `custom-shader` does.
    #[arg(long = "shader")]
    pub shaders: Vec<PathBuf>,
    /// Glass scenes: the terminal runs no custom shader, so the glass tints its flat background
    /// and panels and cards turn opaque.
    #[arg(long)]
    pub plain: bool,
    /// Glass scenes: a stylesheet loaded over the window's own, such as an audition's tuning.
    #[arg(long)]
    pub stylesheet: Option<PathBuf>,
    /// Glass scenes: drags the column's edge with input emulated through GNOME's remote desktop,
    /// which needs a GNOME Shell of its own, writes what each drawn frame showed to this file, and
    /// fails if the edge strays from the pointer or the grid reflows other than once as the drag
    /// ends.
    #[arg(long)]
    pub drag_log: Option<PathBuf>,
    /// The light on the glass.
    #[arg(long, value_enum, default_value_t)]
    pub glass_light: GlassLightPreset,
}

/// A state of the card that edits profiles and projects.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, ValueEnum)]
pub(crate) enum DevCatalogEditorState {
    /// A project's look, with a color of its own.
    #[default]
    ProjectLook,
    /// The look after a choice saved, which Undo steps back.
    ProjectUndo,
    /// The look after a save failed.
    LookFailure,
    ProjectDetails,
    /// Details with fields that do not parse, and the extensions quick read includes.
    FieldErrors,
    DeleteProject,
    /// A folder and session change asking before it saves.
    FolderWarning,
    /// A profile's look, searching, with a color and an icon other profiles use.
    ProfileLook,
    /// A profile's details, renamed to a name another profile has.
    ProfileDetails,
    /// A project to create, once its folder is chosen.
    NewProject,
    NewProfile,
    LoadFailure,
    /// A look in a window as short as a low quake.
    ShortLook,
    /// Details in a window as short as a low quake.
    ShortDetails,
    /// A delete confirmation in a window as short as a low quake.
    ShortDelete,
}

impl DevCatalogEditorState {
    /// The window's size in logical pixels.
    pub(crate) const fn window_size(self) -> (i32, i32) {
        match self {
            Self::ShortLook | Self::ShortDetails | Self::ShortDelete => (1000, 420),
            _ => (1000, 820),
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum DevAgentsScene {
    /// Agents that need the owner, threads to review, working agents with one delegating, and
    /// the folded Closed list, in Detailed rows.
    Triage,
    /// Nothing needs the owner; the rows' rings show low, mid, high, and unknown context shares,
    /// and their task links end their last lines.
    Calm,
    /// The triage agents in Compact rows.
    Compact,
    /// Threads to review that ended, one offering Resume, and the Closed list open.
    Review,
    /// The Closed list open on a search, showing the older threads it found and offering more.
    ClosedSearch,
    /// A host that is not connected, whose last known threads are stale.
    Stale,
    /// The Resume confirmation over the stage.
    Resume,
    /// More agents than fit.
    Busy,
    /// No agents at all.
    Empty,
    /// The needs-you zone empties and fills again, and a row's pin moves it twice before the row
    /// leaves, all after their timers fired.
    Reopen,
    /// The column over a stage, where a working agent comes to need the owner with a long ask
    /// that changes while the column narrows and widens, ending on an ask cut short at its last
    /// line in a narrow column; fails when a row or zone spills out of its box.
    Arrival,
    /// A draw panics once, and the sidebar starts over.
    Restart,
    /// Every draw panics, and the sidebar stops at its limit.
    RestartLimit,
    /// The triage agents in the glass column over a terminal running an animated shader.
    GlassTriage,
    /// The calm agents in the glass column over a terminal running an animated shader.
    GlassCalm,
    /// The triage agents in Compact rows in the glass column over the animated shader.
    GlassCompact,
    /// The Resume confirmation over the glass column and the animated shader.
    GlassResume,
    /// The calm agents in the glass column over a terminal without a shader.
    GlassPlain,
    /// Agents with a title and a tool call far wider than the window in the glass column over a
    /// terminal without a shader, which cuts them short at its edge.
    GlassLong,
    /// The triage agents in the open column of the session window's own frame, its top bar
    /// showing invented tabs, over the window's empty stage, so the picture shows the column's
    /// width and its place below the bar as the window lays them out.
    SessionWindow,
    /// The Branches panel alone at the side panel slot's opening width, over sixteen invented
    /// projects, those with something to see first, one saying what its push did.
    BranchesPanel,
    /// The Branches panel with Push all asking to confirm what it pushes and leaves out.
    BranchesPanelConfirm,
    /// The session window's own frame with the triage agents' column and the Branches panel open
    /// beside the empty stage.
    BranchesWindow,
    /// The triage agents' glass column in the session window's chrome over the animated shader,
    /// with no panel open, so nothing covers the header, the tab row, or the column.
    PanelChrome,
    /// The same window with the usage details open beside the column over the animated shader.
    PanelUsage,
    /// The same window with a question's options open beside the column.
    PanelAnswers,
    /// The same window with the header's profile selector open.
    PanelProfile,
    /// The same window with the menu of a tab whose session runs two agents open.
    PanelTabMenu,
    /// The same window with the Appearance panel beside the terminal and its Animation choices
    /// open.
    PanelAppearance,
    /// The same window with the Appearance panel beside the terminal and its shader strip open
    /// on invented landscapes, the one after the kept one highlighted, with their pictures
    PanelShaders,
    /// The same window with the Agents column closed and the session palette open on invented
    /// sessions.
    PanelPalette,
    /// The same window with the session palette on its Profiles page.
    PanelPaletteProfiles,
    /// The same window, sized for the state, with the catalog editor in the `--catalog-editor`
    /// state.
    PanelCatalogEditor,
    /// The same window with the Agents column closed and the task picker open on invented tasks.
    PanelTaskPicker,
    /// The same window, with GTK's animations on, showing in turn project tabs and a tab outside
    /// every project, then in the background and active again, writing pictures of the rested
    /// glows beside the output, then a quake window's with a project tab and the tab outside
    /// every project shown.
    PanelTabGlow,
    /// The same window with the Agents column closed and the shown tab showing its session's
    /// scratch companion, so the terminal's frame and the tab's scratch pill show.
    PanelScratch,
    /// The quake at `--width` with its needs-you strip counting waits and a failed turn, the sheet
    /// closed.
    InboxStrip,
    /// The quake with its needs-you strip counting only a failed turn.
    InboxStripFailed,
    /// The quake's needs-you sheet open on a permission request and its screen's last lines.
    InboxPermission,
    /// The sheet open on a single-select question.
    InboxQuestion,
    /// The sheet open on a question whose answer was typed into its still open dialog.
    InboxTyped,
    /// The sheet open on a failed turn.
    InboxFailed,
}

#[derive(Debug, Args)]
pub(crate) struct DevTabMenuArguments {
    /// Which tab's menu to open.
    #[arg(long, value_enum)]
    pub scene: DevTabMenuScene,
    /// How strongly the shown tab glows, from a named look; without it, as the window draws it.
    #[arg(long, value_enum)]
    pub tab_glow: Option<TabGlowPreset>,
    /// Where to write the picture.
    #[arg(long)]
    pub output: PathBuf,
    /// The light on the glass.
    #[arg(long, value_enum, default_value_t)]
    pub glass_light: GlassLightPreset,
}

#[derive(Debug, Args)]
pub(crate) struct DevTabDragArguments {
    /// The directory to write the pictures into.
    #[arg(long)]
    pub output: PathBuf,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum DevTabMenuScene {
    /// A running project session's tab, which offers a new session, Close, and Kill.
    Live,
    /// A stopped project session's tab, which offers Reopen instead of Kill.
    Stopped,
    /// A tab whose session runs two agents, a pinned session with a task.
    Agent,
    /// The live tab's menu after one click on Kill, asking to confirm.
    Kill,
    /// A tab on a host that stopped answering, whose actions say why they wait.
    Offline,
    /// The same tab shown, with the card that says its host is asleep or off and since when in
    /// place of a menu.
    HostUnavailable,
    /// The same tab shown, with the card that says its host announced it went to sleep, when, and
    /// why, in place of a menu.
    HostWentToSleep,
    /// The tab row while a host is asleep or off: its chip in place of its tabs.
    HostAway,
    /// The palette that chip opens, listing the host's tucked tabs.
    HostAwayTabs,
    /// One of those tabs shown on purpose, with the card that offers its project on this machine.
    HostAwayCard,
    /// The quake's session list with one row for the away host's tabs.
    HostAwayQuakeList,
    /// The tab row once that host answers again, its tabs back in their places.
    HostWoken,
    /// One of those tabs shown after its stream dropped as the host went to sleep, with the
    /// card that offers Wake and the project on this machine.
    HostAwayLostCard,
    /// One of those tabs shown after it stayed hidden, waiting to attach while the host sleeps,
    /// with the same card.
    HostAwayPausedCard,
    /// The quake's palette on its Hosts page, which offers to wake the away host.
    HostAwayQuakeHosts,
    /// The palette searched for the away host, whose row offering a new session there offers to
    /// wake it.
    HostAwaySessionRows,
    /// The card of a tab whose host this computer cannot wake, naming another host that can.
    HostAwayWaker,
    /// A stopped scratch session's tab in the quake, which offers Reopen, Close, and Kill.
    Quake,
    /// The agents tab's menu after one click on Kill, asking to confirm.
    AgentKill,
    /// The quake's stopped tab nearest its right edge, in a quake too short for the menu, which
    /// scrolls.
    QuakeShort,
    /// The quake's session list, opened on the shown tab, in place of a menu.
    QuakeList,
    /// The quake's session list after Ctrl+Delete on the shown tab, asking to confirm the kill.
    QuakeListKill,
}

#[derive(Debug, Args)]
pub(crate) struct OpenArguments {
    /// The session's multiplexer name.
    pub session: SessionName,
    /// The configured host that runs the session; without it, this machine.
    #[arg(long)]
    pub host: Option<RemoteHost>,
}

impl OpenArguments {
    pub fn into_session(self) -> HostSession {
        match self.host {
            Some(host) => HostSession::remote(host, self.session),
            None => HostSession::local(self.session),
        }
    }
}

#[derive(Debug, Args)]
pub(crate) struct QuakeArguments {
    /// Starts the quake for the GNOME Shell extension, which keeps it hidden until toggled: leaves
    /// a running quake as it is, and exits when the server does not answer instead of opening the
    /// recovery window.
    #[arg(long)]
    pub background: bool,
    #[command(subcommand)]
    pub command: Option<QuakeCommand>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum QuakeCommand {
    /// Starts or raises the quake and opens its needs-you inbox when it has entries.
    Inbox,
    /// Reports whether the quake window for the port is running.
    Status,
    /// Closes the quake window for the port and waits until it exits.
    Stop,
    /// Shows a session in the quake window for the port, adding it to the quake's sessions.
    /// Raises the running quake, or starts one that shows the session once it restored its own.
    Open(OpenArguments),
}

#[derive(Debug, Args)]
pub(crate) struct GitArguments {
    /// Leaves a running git window as it is, without raising it, and starts a new one minimized,
    /// as `gtl diff` does when `focus_window_on_diff` is off.
    #[arg(long)]
    pub background: bool,
    /// Development only: steps a new window through its flows against the port's server,
    /// writing a picture of each step into this directory, then exits.
    #[arg(long, hide = true, conflicts_with = "background")]
    pub scene: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<GitCommand>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum GitCommand {
    /// Reports whether the git window for the port is running.
    Status,
    /// Closes the git window for the port and waits until it exits.
    Stop,
}

#[derive(Debug, Args)]
pub(crate) struct AskArguments {
    /// Starts the Ask window for the GNOME Shell extension, which keeps it hidden until toggled,
    /// on no conversation: leaves a running Ask window as it is, and exits when the server does
    /// not answer instead of opening the recovery window.
    #[arg(long)]
    pub background: bool,
    #[command(subcommand)]
    pub command: Option<AskCommand>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum AskCommand {
    /// Hides the Ask window for the port while it has focus. Otherwise shows the conversation of
    /// the project whose tab the port's focused session or quake window shows, or the plain
    /// conversation, starting it when its session ended, and raises the window, starting one
    /// when none runs.
    Toggle,
    /// Reports whether the Ask window for the port is running.
    Status,
    /// Closes the Ask window for the port and waits until it exits.
    Stop,
}

#[derive(Debug, Args)]
pub(crate) struct DevRecordArguments {
    /// The `WebM` file the recording goes to.
    #[arg(long)]
    pub output: PathBuf,
    /// The command to run while recording, after `--`.
    #[arg(last = true, required = true)]
    pub command: Vec<OsString>,
}

#[derive(Debug, Args)]
pub(crate) struct DevTerminalArguments {
    /// The only Ghostty configuration file the window reads.
    #[arg(long)]
    pub config: PathBuf,
    /// Columns of the grid the window opens with.
    #[arg(long, default_value = "80")]
    pub columns: NonZeroU16,
    /// Rows of the grid the window opens with.
    #[arg(long, default_value = "24")]
    pub rows: NonZeroU16,
    /// Measures the animated shader's presented frames for this many seconds, prints how they
    /// meet `custom-shader-fps`, closes the window, and fails when they miss it.
    #[arg(long)]
    pub pacing_check_seconds: Option<NonZeroU64>,
    /// Turns a spinner over the terminal's corner during the pacing check, which keeps the
    /// window's frame clock painting every refresh.
    #[arg(long, requires = "pacing_check_seconds")]
    pub pacing_spinner: bool,
    /// The program to run and its arguments, after `--`.
    #[arg(last = true, required = true)]
    pub command: Vec<OsString>,
}

#[derive(Debug, Args)]
pub(crate) struct DevFrameBudgetArguments {
    /// What the terminal and the window do while the scene measures.
    #[arg(long, value_enum)]
    pub load: FrameLoad,
    /// How long the scene measures, once the window settled.
    #[arg(long, default_value = "10")]
    pub seconds: NonZeroU64,
    /// The directory the frame log, the draw log, and the report go into.
    #[arg(long)]
    pub output: PathBuf,
    /// Times the frames' stages on the CPU alone, without GL timer queries.
    #[arg(long)]
    pub cpu_only: bool,
    /// Blocks the main thread this many milliseconds once a second, between frames, to check that
    /// the scene counts the refreshes a stall misses.
    #[arg(long)]
    pub stall_ms: Option<NonZeroU64>,
    /// Runs this custom shader file over the terminal in place of the load's own shader, as the
    /// window runs a `custom-shader` of its configuration; repeat it to chain several in order.
    #[arg(long = "custom-shader", value_name = "PATH")]
    pub custom_shaders: Vec<PathBuf>,
    /// The custom shaders' `custom-shader-fps`: frames a second, or `off`.
    #[arg(long, requires = "custom_shaders")]
    pub custom_shader_fps: Option<ShaderFrameRate>,
    /// Presses and releases a key through the private GNOME Shell's harness about every this
    /// many milliseconds, up to a quarter earlier or later at random, while the scene records,
    /// and reports each key's time to the screen.
    #[arg(long)]
    pub type_interval_ms: Option<NonZeroU64>,
}

/// What the terminal and the window do while `dev-frame-budget` measures.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum FrameLoad {
    /// Invented text under a blinking cursor.
    Idle,
    /// Invented colored text written as fast as the terminal reads it.
    Flood,
    /// The idle text under an animated custom shader.
    Shader,
    /// The idle text under the animated shader, with the Agents column and the session palette
    /// opening and closing in turn, so their glass fades in and out.
    Glass,
    /// Bursts of CJK ideographs and emoji the terminal has not drawn before, which its font
    /// finds in fallback faces and rasterizes into growing atlases.
    Glyphs,
    /// The flood, the shader, and the glass's fades at once.
    Combined,
}

#[derive(Debug, Args)]
pub(crate) struct DevScaleCheckArguments {
    /// The directory to write the screen's terminal, its frame, and their differences into.
    #[arg(long)]
    pub output: PathBuf,
    /// After the first check, sets the window's monitor to this scale and checks again with the
    /// window open, into the output's `rescaled` directory: with `gdctl` in the private GNOME
    /// Shell, and in a Hyprland session with `hyprctl`, at the monitor's preferred mode and an
    /// automatic position, which the monitor keeps after the check.
    #[arg(long)]
    pub rescale: Option<f64>,
    /// Draws GTK's title bar and shadow around the window, which move the terminal on its
    /// surface.
    #[arg(long)]
    pub decorated: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_applies_to_subcommands_and_profiles_only_to_launches() {
        for arguments in [
            ["mimux-gui", "stop", "--port", "7700"],
            ["mimux-gui", "--port", "7700", "stop"],
        ] {
            let invocation = Invocation::try_parse_from(arguments).unwrap();
            assert!(matches!(invocation.command, Some(Command::Stop)));
            assert_eq!(invocation.port.map(ConfiguredServerPort::get), Some(7700));
        }
        assert!(Invocation::try_parse_from(["mimux-gui", "stop", "--profile", "work"]).is_err());
        assert!(Invocation::try_parse_from(["mimux-gui", "--port", "0"]).is_err());
    }

    #[test]
    fn the_quake_launches_or_reports_or_stops_its_own_window() {
        for arguments in [
            &["mimux-gui", "--port", "7700", "quake"][..],
            &["mimux-gui", "quake", "--port", "7700"],
        ] {
            let invocation = Invocation::try_parse_from(arguments).unwrap();
            assert!(matches!(
                invocation.command,
                Some(Command::Quake(QuakeArguments {
                    background: false,
                    command: None
                }))
            ));
            assert_eq!(invocation.port.map(ConfiguredServerPort::get), Some(7700));
        }
        let stop = Invocation::try_parse_from(["mimux-gui", "quake", "stop"]).unwrap();
        assert!(matches!(
            stop.command,
            Some(Command::Quake(QuakeArguments {
                command: Some(QuakeCommand::Stop),
                background: false,
            }))
        ));
        let background =
            Invocation::try_parse_from(["mimux-gui", "quake", "--background"]).unwrap();
        assert!(matches!(
            background.command,
            Some(Command::Quake(QuakeArguments {
                background: true,
                command: None
            }))
        ));
        let open = Invocation::try_parse_from([
            "mimux-gui",
            "--port",
            "7700",
            "quake",
            "open",
            "--host",
            "gus",
            "--",
            "-dash",
        ])
        .unwrap();
        let opened = match open.command {
            Some(Command::Quake(QuakeArguments {
                command: Some(QuakeCommand::Open(arguments)),
                ..
            })) => Some(arguments.into_session()),
            _ => None,
        };
        assert_eq!(
            opened,
            Some(HostSession::remote(
                RemoteHost::try_new("gus".to_owned()).unwrap(),
                SessionName::try_new("-dash".to_owned()).unwrap()
            ))
        );
    }

    #[test]
    fn the_ask_window_launches_toggles_reports_or_stops() {
        let command = |arguments: &[&str]| match Invocation::try_parse_from(arguments)
            .map(|invocation| invocation.command)
        {
            Ok(Some(Command::Ask(AskArguments { command, .. }))) => Ok(command),
            _ => Err(()),
        };
        assert!(matches!(
            command(&["mimux-gui", "--port", "7700", "ask"]),
            Ok(None)
        ));
        assert!(matches!(
            command(&["mimux-gui", "ask", "toggle", "--port", "7700"]),
            Ok(Some(AskCommand::Toggle))
        ));
        assert!(matches!(
            command(&["mimux-gui", "ask", "stop"]),
            Ok(Some(AskCommand::Stop))
        ));
        assert!(command(&["mimux-gui", "ask", "open", "alpha"]).is_err());
        assert!(matches!(
            Invocation::try_parse_from(["mimux-gui", "ask", "--background"])
                .unwrap()
                .command,
            Some(Command::Ask(AskArguments {
                background: true,
                command: None
            }))
        ));
    }

    #[test]
    fn open_names_a_session_on_this_machine_or_another_host() {
        let open = |arguments: &[&str]| match Invocation::try_parse_from(arguments)
            .map(|invocation| invocation.command)
        {
            Ok(Some(Command::Open(arguments))) => Some(arguments.into_session()),
            _ => None,
        };
        let alpha = SessionName::try_new("alpha".to_owned()).unwrap();
        assert_eq!(
            open(&["mimux-gui", "--port", "7700", "open", "alpha"]),
            Some(HostSession::local(alpha.clone()))
        );
        assert_eq!(
            open(&[
                "mimux-gui",
                "open",
                "alpha",
                "--host",
                "gus",
                "--port",
                "7700"
            ]),
            Some(HostSession::remote(
                RemoteHost::try_new("gus".to_owned()).unwrap(),
                alpha
            ))
        );
        assert_eq!(
            open(&["mimux-gui", "open", "--host", "gus", "--", "-dash"]),
            Some(HostSession::remote(
                RemoteHost::try_new("gus".to_owned()).unwrap(),
                SessionName::try_new("-dash".to_owned()).unwrap()
            ))
        );
        for invalid in [
            &["mimux-gui", "open"][..],
            &["mimux-gui", "open", "two words"],
            &["mimux-gui", "open", "alpha", "--host", "gus:22"],
            &["mimux-gui", "open", "alpha", "--profile", "work"],
        ] {
            assert!(
                Invocation::try_parse_from(invalid).is_err(),
                "{invalid:?} parsed"
            );
        }
    }

    #[test]
    fn the_development_terminal_takes_a_configuration_a_grid_and_a_command_after_dashes() {
        let invocation = Invocation::try_parse_from([
            "mimux-gui",
            "dev-terminal",
            "--config",
            "appearance.conf",
            "--columns",
            "100",
            "--",
            "/bin/sh",
            "-c",
            "exit",
        ])
        .unwrap();
        let arguments = match invocation.command {
            Some(Command::Development(DevelopmentCommand::Terminal(arguments))) => Some(arguments),
            _ => None,
        }
        .unwrap();
        assert_eq!(arguments.config, PathBuf::from("appearance.conf"));
        assert_eq!((arguments.columns.get(), arguments.rows.get()), (100, 24));
        assert_eq!(arguments.command, ["/bin/sh", "-c", "exit"]);
        for missing_command in [
            &["mimux-gui", "dev-terminal", "--config", "a.conf"][..],
            &["mimux-gui", "dev-terminal", "--config", "a.conf", "/bin/sh"],
        ] {
            assert!(Invocation::try_parse_from(missing_command).is_err());
        }
    }
}
