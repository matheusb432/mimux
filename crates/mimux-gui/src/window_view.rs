//! What the session window draws, its role's chrome included, read from the [`WindowShell`] in one
//! borrow, so widget updates never hold the shell while GTK emits signals that change it.

use gtk4::glib;
use mimux_gui::{
    quake::list::{QuakeContext, QuakeList, QuakeListView},
    tab_terminal::{AttachmentState, TabTerminal},
    window_shell::{
        DesktopStatus, TabStop, WindowShell,
        agents::{AgentResumePromptView, AgentsPanelView, current_agent_time},
        host_monogram::HostMonograms,
        lost_server::{LostServerView, SERVER_UNREACHABLE},
        palette::PaletteView,
        profile_selector::ProfileSelectorRow,
        row::TabRowEntry,
        side_panel::{SidePanel, SidePanelSide},
        tab_moves::TabMoveFailure,
        tabs::NativeTabId,
        task_picker::TaskPickerView,
        uploads::{DropCardView, UploadStatusView},
    },
};
use mimux_models::{HostSession, ProfileId};
use mimux_wire::usage_display::UsageDisplayChoices;
use tokio::sync::watch;

use crate::terminal_surface::ShownTerminal;

/// The window's title, which window lists show; the header leaves the shown session's name to
/// its tab.
pub(crate) const WINDOW_TITLE: &str = "Mimux";

/// The content area's page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Page {
    /// A session or Settings tab's terminal.
    Terminal(NativeTabId),
    /// The terminal background, under the palette while no tab is behind it.
    Empty,
}

pub(crate) struct SurfaceView {
    pub(crate) id: NativeTabId,
    pub(crate) stop: Option<TabStop>,
    /// Absent once the terminal stopped or the window is closing.
    pub(crate) attachment: Option<watch::Receiver<AttachmentState>>,
}

pub(crate) struct WindowView {
    pub(crate) tabs: Vec<TabRowEntry>,
    pub(crate) surfaces: Vec<SurfaceView>,
    pub(crate) page: Page,
    /// Absent without a shown tab, while the window closes, or when its terminal never
    /// started.
    pub(crate) terminal: Option<ShownTerminal<NativeTabId>>,
    /// What the header says about the connection: [`SERVER_UNREACHABLE`] while the server is
    /// lost, or the desktop's message while it is disconnected.
    pub(crate) connection_notice: Option<String>,
    pub(crate) profile_selector: Vec<ProfileSelectorRow>,
    pub(crate) profile_id: Option<ProfileId>,
    pub(crate) profile_name: Option<String>,
    /// Shown over the page, hiding the tabs' status cards, while the server is lost.
    pub(crate) lost_server: Option<LostServerView>,
    /// Shown over the page, which dims while a terminal shows behind it.
    pub(crate) palette: Option<PaletteView>,
    /// Shown over the stage, the palette included, which dims while a terminal shows behind it.
    pub(crate) task_picker: Option<TaskPickerView>,
    /// Shown over the terminal while files hover over it.
    pub(crate) drop_card: Option<DropCardView>,
    /// Shown at the tab row's end while a batch uploads and once it finished.
    pub(crate) upload_status: Option<UploadStatusView>,
    pub(crate) host_monograms: HostMonograms,
    /// The panel the sidebar at the window's start shows.
    pub(crate) start_panel: Option<SidePanel>,
    /// The panel the slot beside the terminal shows.
    pub(crate) end_panel: Option<SidePanel>,
    /// The window tears its shell down.
    pub(crate) closing: bool,
    pub(crate) chrome: ChromeView,
}

/// What the window reads for its role's chrome beside the shell.
#[derive(Clone, Copy)]
pub(crate) enum ChromeSource<'a> {
    Tabs {
        usage_choices: &'a UsageDisplayChoices,
    },
    Quake(&'a QuakeList),
    Ask,
}

/// What the role's chrome around the terminal draws.
pub(crate) enum ChromeView {
    Tabs(Box<TabsChromeView>),
    Quake(QuakeChromeView),
    Ask(AskChromeView),
}

/// What the session window's header, Agents sidebar, path hover, file viewer, and Resume
/// confirmation draw.
pub(crate) struct TabsChromeView {
    pub(crate) agents_needing_owner: usize,
    pub(crate) agents_to_review: usize,
    /// Absent while the Agents sidebar is closed.
    pub(crate) agents_panel: Option<AgentsPanelView>,
    pub(crate) tab_move_failure: Option<TabMoveFailure>,
    /// The shown tab and the session it shows, whose paths the window offers.
    pub(crate) shown_session: Option<(NativeTabId, HostSession)>,
    pub(crate) resume_prompt: Option<AgentResumePromptView>,
}

/// What the quake's notice and session list draw.
pub(crate) struct QuakeChromeView {
    pub(crate) status_message: String,
    /// Absent while the list is closed.
    pub(crate) list: Option<QuakeListView>,
}

/// What the Ask window's header bar and notice draw.
pub(crate) struct AskChromeView {
    /// The shown conversation's title; empty while none shows.
    pub(crate) label: String,
    /// What the window waits on, such as the conversation's start; empty otherwise.
    pub(crate) activity: String,
    pub(crate) status_message: String,
    pub(crate) has_conversation: bool,
}

impl WindowView {
    pub(crate) fn new(shell: &WindowShell, chrome: ChromeSource<'_>) -> Self {
        let status = shell.status();
        let tabs = shell.tab_row();
        let surfaces: Vec<_> = shell
            .surface_ids()
            .into_iter()
            .map(|id| SurfaceView {
                id,
                stop: shell.stop(id).cloned(),
                attachment: shell.terminal(id).map(TabTerminal::attachment),
            })
            .collect();
        let page = match shell.tabs().shown_in_row() {
            Some(id) if surfaces.iter().any(|surface| surface.id == id) => Page::Terminal(id),
            Some(_) | None => Page::Empty,
        };
        let terminal = match page {
            Page::Terminal(id) => shell.terminal(id).map(|terminal| ShownTerminal {
                id,
                frame: terminal.frame(),
                frame_updates: terminal.frame_updates(),
                input: terminal.input(),
            }),
            Page::Empty => None,
        };
        let lost_server = shell.lost_server(&glib::host_name());
        let connection_notice = if lost_server.is_some() {
            Some(SERVER_UNREACHABLE.to_owned())
        } else {
            connection_problem(status)
        };
        Self {
            tabs,
            surfaces,
            page,
            terminal,
            connection_notice,
            profile_selector: shell.profile_selector(),
            profile_id: status.profile_id,
            profile_name: status.profile_name().map(str::to_owned),
            palette: shell.palette_view(),
            task_picker: shell.task_picker_view(),
            drop_card: shell.drop_card(),
            upload_status: shell.upload_status().cloned(),
            lost_server,
            host_monograms: host_monograms(shell),
            start_panel: shell.side_panel(SidePanelSide::Start),
            end_panel: shell.side_panel(SidePanelSide::End),
            closing: shell.is_closing(),
            chrome: ChromeView::new(shell, chrome),
        }
    }

    pub(crate) const fn server_lost(&self) -> bool {
        self.lost_server.is_some()
    }
}

impl ChromeView {
    fn new(shell: &WindowShell, source: ChromeSource<'_>) -> Self {
        match source {
            ChromeSource::Tabs { usage_choices } => Self::Tabs(Box::new(TabsChromeView {
                agents_needing_owner: shell.agents_needing_owner(),
                agents_to_review: shell.agents_to_review(),
                agents_panel: shell
                    .shows_side_panel(SidePanel::Agents)
                    .then(|| shell.agents_panel(current_agent_time(), usage_choices)),
                tab_move_failure: shell.tab_move_failure().cloned(),
                shown_session: shown_session(shell),
                resume_prompt: shell.agent_resume_prompt(),
            })),
            ChromeSource::Quake(list) => Self::Quake(QuakeChromeView {
                status_message: shell.status().message.clone(),
                list: list.view(&QuakeContext::from_shell(shell)),
            }),
            ChromeSource::Ask => {
                let tabs = shell.tabs();
                Self::Ask(AskChromeView {
                    label: tabs
                        .shown_in_row()
                        .and_then(|id| tabs.session(id))
                        .map_or_else(String::new, |tab| tab.title().to_owned()),
                    activity: shell.status().activity.clone(),
                    status_message: shell.status().message.clone(),
                    has_conversation: !tabs.sessions().is_empty(),
                })
            }
        }
    }
}

/// The shown tab and the session it shows, while the tab has a terminal.
fn shown_session(shell: &WindowShell) -> Option<(NativeTabId, HostSession)> {
    let id = shell.tabs().shown_in_row()?;
    shell
        .terminal(id)
        .and(shell.tabs().session(id))
        .map(|tab| (id, tab.session().clone()))
}

fn host_monograms(shell: &WindowShell) -> HostMonograms {
    let remote = shell.catalog().map_or_default(|catalog| {
        catalog
            .remote_hosts
            .iter()
            .map(|sessions| sessions.host.to_string())
            .collect()
    });
    HostMonograms::new(gtk4::glib::host_name().to_string(), remote)
}

/// The desktop's message while it is disconnected.
fn connection_problem(status: &DesktopStatus) -> Option<String> {
    (!status.connected && !status.message.is_empty()).then(|| status.message.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_disconnected_desktop_has_a_connection_notice() {
        let status = |connected: bool, message: &str| DesktopStatus {
            connected,
            message: message.to_owned(),
            ..DesktopStatus::default()
        };
        assert_eq!(
            connection_problem(&status(false, "Reconnecting")),
            Some("Reconnecting".to_owned())
        );
        assert_eq!(connection_problem(&status(true, "Connected")), None);
        assert_eq!(connection_problem(&status(false, "")), None);
    }
}
