//! What the session window draws, its frame and the features it offers included, read from the
//! [`WindowShell`] in one borrow, so widget updates never hold the shell while GTK emits signals
//! that change it.

use gtk4::glib;
use mimux_gui::{
    quake::list::{QuakeContext, QuakeList, QuakeListView},
    tab_terminal::{AttachmentState, TabTerminal},
    window_capabilities::WindowLayout,
    window_shell::{
        DesktopStatus, TabStop, WindowShell,
        agents::{
            AgentResumePromptView, AgentsPanelView, BranchesView, current_agent_time,
            inbox::{InboxStripView, InboxView},
            tour::AgentTourView,
        },
        catalog_editor::CatalogEditorView,
        host_monogram::HostMonograms,
        host_shelf::HostShelf,
        host_wake::HostWakeOffer,
        lost_server::LostServerView,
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
use mimux_models::{HostSession, ProfileId, RemoteHost, RemoteHostUnavailable};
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
    /// Why the tab's host is away, as the server lists it, which the card of a disconnected
    /// terminal names.
    pub(crate) host_away: Option<RemoteHostUnavailable>,
    /// What the card of a tab whose host is away offers beside Retry, as its button says it.
    pub(crate) project_here: Option<String>,
    /// What the card of a tab whose host does not answer offers for waking it.
    pub(crate) wake: Option<SurfaceWake>,
}

/// The card's Wake: its button, while the window offers it, and what it says beside it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct SurfaceWake {
    /// The button's label, such as "Wake tower", while the card offers one.
    pub(crate) button: Option<String>,
    /// Whether a wake runs, which the button waits on.
    pub(crate) waking: bool,
    pub(crate) status: Option<String>,
}

impl SurfaceWake {
    pub(crate) fn new(host: &RemoteHost, offer: &HostWakeOffer) -> Self {
        let button = match offer {
            HostWakeOffer::Wake { .. } | HostWakeOffer::Waking(_) => Some(format!("Wake {host}")),
            HostWakeOffer::Refused(_) => None,
        };
        Self {
            button,
            waking: matches!(offer, HostWakeOffer::Waking(_)),
            status: offer.status().map(str::to_owned),
        }
    }
}

pub(crate) struct WindowView {
    pub(crate) tabs: Vec<TabRowEntry>,
    /// The away hosts whose tabs the row tucks away, which `tabs` leaves out.
    pub(crate) host_shelves: Vec<HostShelf>,
    pub(crate) surfaces: Vec<SurfaceView>,
    pub(crate) page: Page,
    /// The shown tab's terminal shows its session's scratch companion, which the content area
    /// frames.
    pub(crate) scratch_frame: bool,
    /// Absent without a shown tab, while the window closes, or when its terminal never
    /// started.
    pub(crate) terminal: Option<ShownTerminal<NativeTabId>>,
    /// What the header says about the connection: [`WindowShell::server_notice`] while the
    /// window cannot use its server, or the desktop's message while it is disconnected.
    pub(crate) connection_notice: Option<String>,
    /// The window cannot use its server, whether or not the lost-server panel shows.
    pub(crate) server_lost: bool,
    pub(crate) profile_selector: Vec<ProfileSelectorRow>,
    pub(crate) profile_id: Option<ProfileId>,
    /// Shown over the page, hiding the tabs' status cards, while the server is lost.
    pub(crate) lost_server: Option<LostServerView>,
    /// Shown over the page, which dims while a terminal shows behind it.
    pub(crate) palette: Option<PaletteView>,
    /// Shown over the stage, the palette included, which dims while a terminal shows behind it.
    pub(crate) task_picker: Option<TaskPickerView>,
    /// The card that edits profiles and projects, shown over the stage as the task picker is.
    pub(crate) catalog_editor: Option<CatalogEditorView>,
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
    /// The shown tab and the session whose terminal it shows, whose paths the window offers.
    pub(crate) shown_session: Option<(NativeTabId, HostSession)>,
    /// Absent when the window offers no Agents panel.
    pub(crate) agents: Option<AgentsView>,
    /// What the Branches panel draws; absent while it is closed.
    pub(crate) branches: Option<BranchesView>,
    /// Absent while the session list is closed, or when the window offers none.
    pub(crate) session_list: Option<QuakeListView>,
    /// The needs-you sheet; absent while it is closed, or when the window offers no inbox.
    pub(crate) inbox: Option<InboxView>,
    pub(crate) frame: FrameView,
}

/// What the window reads beside the shell for its frame and the features it offers.
#[derive(Clone, Copy)]
pub(crate) struct ViewSources<'a> {
    pub(crate) layout: WindowLayout,
    /// The usage account choices the Agents sidebar's foot follows; absent when the window offers
    /// no Agents panel.
    pub(crate) usage_choices: Option<&'a UsageDisplayChoices>,
    /// Absent when the window offers no session list.
    pub(crate) session_list: Option<&'a QuakeList>,
}

/// What the window's frame around the terminal draws.
pub(crate) enum FrameView {
    TopBar(TopBarView),
    BottomTabs(BottomTabsView),
    ConversationHeader(ConversationView),
}

/// What the session window's header and tab row draw beside the tabs.
pub(crate) struct TopBarView {
    pub(crate) agent_tour: Option<AgentTourView>,
    pub(crate) tab_move_failure: Option<TabMoveFailure>,
}

/// What a window says over its terminal; empty for nothing.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct FrameNotice {
    pub(crate) text: String,
    /// It names a failure, rather than only something worth knowing.
    pub(crate) failure: bool,
}

impl FrameNotice {
    fn from_status(status: &DesktopStatus) -> Self {
        Self {
            text: status.message.clone(),
            failure: !status.message.is_empty(),
        }
    }
}

/// What the quake's notice and needs-you strip draw.
pub(crate) struct BottomTabsView {
    pub(crate) notice: FrameNotice,
    /// Absent while nothing needs the owner, or when the window offers no inbox.
    pub(crate) inbox_strip: Option<InboxStripView>,
}

/// What the Ask window's header bar and notice draw.
pub(crate) struct ConversationView {
    /// The shown conversation's title; empty while none shows.
    pub(crate) label: String,
    /// What the window waits on, such as the conversation's start; empty otherwise.
    pub(crate) activity: String,
    pub(crate) notice: FrameNotice,
    pub(crate) has_conversation: bool,
}

/// What the Agents sidebar, its counts in the header, and the Resume confirmation draw.
pub(crate) struct AgentsView {
    pub(crate) needing_owner: usize,
    pub(crate) to_review: usize,
    /// Absent while the Agents sidebar is closed.
    pub(crate) panel: Option<AgentsPanelView>,
    pub(crate) resume_prompt: Option<AgentResumePromptView>,
}

impl WindowView {
    pub(crate) fn new(shell: &WindowShell, sources: ViewSources<'_>) -> Self {
        let status = shell.status();
        let tabs = shell.tab_row();
        let machine = glib::host_name();
        let surfaces: Vec<_> = shell
            .surface_ids()
            .into_iter()
            .map(|id| SurfaceView {
                id,
                stop: shell.stop(id).cloned(),
                attachment: shell.terminal(id).map(TabTerminal::attachment),
                host_away: shell.tab_host_away(id),
                project_here: shell
                    .project_here_offer(id)
                    .map(|offer| offer.label(&machine)),
                wake: shell
                    .tab_host_wake_offer(id)
                    .map(|(host, offer)| SurfaceWake::new(&host, &offer)),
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
        let scratch_frame =
            matches!(page, Page::Terminal(id) if shell.shown_companion(id).is_some());
        let lost_server = shell.lost_server(&glib::host_name());
        let server_lost = shell.server_lost();
        // The quake's sessions and their list wait for the server.
        let session_list = sources
            .session_list
            .filter(|_| !server_lost)
            .and_then(|list| list.view(&QuakeContext::from_shell(shell)));
        let connection_notice = shell
            .server_notice()
            .map(str::to_owned)
            .or_else(|| connection_problem(status));
        Self {
            tabs,
            host_shelves: shell.host_shelves(),
            surfaces,
            page,
            scratch_frame,
            terminal,
            connection_notice,
            server_lost,
            profile_selector: shell.profile_selector(),
            profile_id: status.profile_id,
            palette: shell.palette_view(),
            task_picker: shell.task_picker_view(),
            catalog_editor: shell.catalog_editor_view(),
            drop_card: shell.drop_card(),
            upload_status: shell.upload_status().cloned(),
            lost_server,
            host_monograms: host_monograms(shell),
            start_panel: shell.side_panel(SidePanelSide::Start),
            end_panel: shell.side_panel(SidePanelSide::End),
            closing: shell.is_closing(),
            shown_session: shell.shown_terminal_session(),
            agents: sources
                .usage_choices
                .map(|usage_choices| AgentsView::new(shell, usage_choices)),
            branches: shell
                .shows_side_panel(SidePanel::Branches)
                .then(|| shell.branches_view(current_agent_time())),
            session_list,
            inbox: shell.agents_inbox_view(current_agent_time()),
            frame: FrameView::new(shell, sources.layout),
        }
    }
}

impl FrameView {
    /// Adds `notice`, which names no failure, after the status message of a frame that shows one,
    /// as the quake's and the Ask window's do, so neither hides the other.
    pub(crate) fn add_notice(&mut self, notice: &str) {
        let message = match self {
            Self::BottomTabs(view) => &mut view.notice.text,
            Self::ConversationHeader(view) => &mut view.notice.text,
            Self::TopBar(_) => return,
        };
        if !message.is_empty() {
            message.push_str("\n\n");
        }
        message.push_str(notice);
    }

    fn new(shell: &WindowShell, layout: WindowLayout) -> Self {
        match layout {
            WindowLayout::TopBar => Self::TopBar(TopBarView {
                agent_tour: shell.agent_tour(),
                tab_move_failure: shell.tab_move_failure().cloned(),
            }),
            WindowLayout::BottomTabs => Self::BottomTabs(BottomTabsView {
                notice: FrameNotice::from_status(shell.status()),
                inbox_strip: shell.agents_inbox_strip(),
            }),
            WindowLayout::ConversationHeader => {
                let tabs = shell.tabs();
                Self::ConversationHeader(ConversationView {
                    label: tabs
                        .shown_in_row()
                        .and_then(|id| tabs.session(id))
                        .map_or_else(String::new, |tab| tab.title().to_owned()),
                    activity: shell.status().activity.clone(),
                    notice: FrameNotice::from_status(shell.status()),
                    has_conversation: !tabs.sessions().is_empty(),
                })
            }
        }
    }
}

impl AgentsView {
    fn new(shell: &WindowShell, usage_choices: &UsageDisplayChoices) -> Self {
        Self {
            needing_owner: shell.agents_needing_owner(),
            to_review: shell.agents_to_review(),
            panel: shell
                .shows_side_panel(SidePanel::Agents)
                .then(|| shell.agents_panel(current_agent_time(), usage_choices)),
            resume_prompt: shell.agent_resume_prompt(),
        }
    }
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

    #[test]
    fn an_added_notice_follows_a_failure_and_alone_names_none() {
        let quake = |status_message: &str| {
            FrameView::BottomTabs(BottomTabsView {
                notice: FrameNotice::from_status(&DesktopStatus {
                    message: status_message.to_owned(),
                    ..DesktopStatus::default()
                }),
                inbox_strip: None,
            })
        };
        let notice = |frame: &FrameView| match frame {
            FrameView::BottomTabs(view) => Some((view.notice.text.clone(), view.notice.failure)),
            FrameView::TopBar(_) | FrameView::ConversationHeader(_) => None,
        };

        let mut alone = quake("");
        alone.add_notice("No extension");
        assert_eq!(notice(&alone), Some(("No extension".to_owned(), false)));

        let mut after = quake("Server lost");
        after.add_notice("No extension");
        assert_eq!(
            notice(&after),
            Some(("Server lost\n\nNo extension".to_owned(), true))
        );
    }
}
