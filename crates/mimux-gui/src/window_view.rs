//! What the session window draws, read from the [`WindowShell`] in one borrow, so widget updates
//! never hold the shell while GTK emits signals that change it.

use gtk4::glib;
use mimux_gui::{
    tab_terminal::{AttachmentState, TabTerminal},
    window_shell::{
        DesktopStatus, TabStop, WindowShell,
        host_monogram::HostMonograms,
        lost_server::{LostServerView, SERVER_UNREACHABLE},
        palette::PaletteView,
        profile_selector::ProfileSelectorRow,
        row::{HostBadge, TabLabel, TabRowEntry},
        side_panel::SidePanel,
        tabs::{NativeTabId, SETTINGS_SUMMARY},
        uploads::{DropCardView, UploadStatusView},
    },
};
use mimux_models::ProfileId;
use tokio::sync::watch;

use crate::terminal_surface::ShownTerminal;

/// The window title while no session tab is shown.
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
    pub(crate) title: String,
    /// [`SERVER_UNREACHABLE`] while the server is lost.
    pub(crate) subtitle: String,
    pub(crate) profile_selector: Vec<ProfileSelectorRow>,
    pub(crate) profile_id: Option<ProfileId>,
    pub(crate) profile_name: Option<String>,
    /// Shown over the page, hiding the tabs' status cards, while the server is lost.
    pub(crate) lost_server: Option<LostServerView>,
    /// Shown over the page, which dims while a terminal shows behind it.
    pub(crate) palette: Option<PaletteView>,
    /// Shown over the terminal while files hover over it.
    pub(crate) drop_card: Option<DropCardView>,
    /// Shown at the tab row's end while a batch uploads and once it finished.
    pub(crate) upload_status: Option<UploadStatusView>,
    pub(crate) host_monograms: HostMonograms,
    /// The panel the right-side slot shows.
    pub(crate) side_panel: Option<SidePanel>,
}

impl WindowView {
    pub(crate) fn new(shell: &WindowShell) -> Self {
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
        let settings = shell.tabs().settings();
        let (title, subtitle) = match tabs.iter().find(|entry| entry.selected) {
            Some(entry) => (
                entry.label.primary.clone(),
                connection_problem(status).unwrap_or_else(|| {
                    if Some(entry.id) == settings {
                        SETTINGS_SUMMARY.to_owned()
                    } else {
                        session_subtitle(&entry.label, entry.host.as_ref())
                    }
                }),
            ),
            None => (WINDOW_TITLE.to_owned(), status.message.clone()),
        };
        let subtitle = if lost_server.is_some() {
            SERVER_UNREACHABLE.to_owned()
        } else {
            subtitle
        };
        Self {
            tabs,
            surfaces,
            page,
            terminal,
            title,
            subtitle,
            profile_selector: shell.profile_selector(),
            profile_id: status.profile_id,
            profile_name: status.profile_name().map(str::to_owned),
            palette: shell.palette_view(),
            drop_card: shell.drop_card(),
            upload_status: shell.upload_status().cloned(),
            lost_server,
            host_monograms: host_monograms(shell),
            side_panel: shell.side_panel(),
        }
    }

    pub(crate) const fn server_lost(&self) -> bool {
        self.lost_server.is_some()
    }
}

fn host_monograms(shell: &WindowShell) -> HostMonograms {
    let remote = shell
        .catalog()
        .map(|catalog| {
            catalog
                .remote_hosts
                .iter()
                .map(|sessions| sessions.host.to_string())
                .collect()
        })
        .unwrap_or_default();
    HostMonograms::new(gtk4::glib::host_name().to_string(), remote)
}

/// The desktop's message while it is disconnected, which matters more than the shown session.
fn connection_problem(status: &DesktopStatus) -> Option<String> {
    (!status.connected && !status.message.is_empty()).then(|| status.message.clone())
}

/// Names the program the session runs and where, such as `claude on this machine`.
fn session_subtitle(label: &TabLabel, host: Option<&HostBadge>) -> String {
    let place = match host {
        None => "this machine".to_owned(),
        Some(HostBadge {
            host,
            offline: false,
        }) => host.as_ref().to_owned(),
        Some(HostBadge {
            host,
            offline: true,
        }) => format!("{}, offline", host.as_ref()),
    };
    match &label.program {
        Some(program) => format!("{program} on {place}"),
        None => place,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TabStep {
    Previous,
    Next,
}

/// The tab `step` reaches from `current`, wrapping around; from no tab, the first or last.
pub(crate) fn adjacent_tab<T: Copy + PartialEq>(
    tabs: &[T],
    current: Option<T>,
    step: TabStep,
) -> Option<T> {
    let last = tabs.len().checked_sub(1)?;
    let index = match (
        current.and_then(|current| tabs.iter().position(|tab| *tab == current)),
        step,
    ) {
        (None, TabStep::Next) => 0,
        (None, TabStep::Previous) => last,
        (Some(index), TabStep::Next) => {
            if index == last {
                0
            } else {
                index + 1
            }
        }
        (Some(index), TabStep::Previous) => index.checked_sub(1).unwrap_or(last),
    };
    tabs.get(index).copied()
}

#[cfg(test)]
mod tests {
    use mimux_models::{HostSession, RemoteHost, SessionName};

    use super::*;

    fn host(name: &str, offline: bool) -> HostBadge {
        HostBadge {
            host: RemoteHost::try_new(name.to_owned()).unwrap(),
            offline,
        }
    }

    #[test]
    fn subtitles_name_the_program_and_where_it_runs() {
        let local = HostSession::local(SessionName::try_new("atlas".to_owned()).unwrap());
        let claude = TabLabel::new(&local, "atlas | claude");
        let bare = TabLabel::new(&local, "atlas");
        assert_eq!(session_subtitle(&claude, None), "claude on this machine");
        assert_eq!(session_subtitle(&bare, None), "this machine");
        assert_eq!(
            session_subtitle(&claude, Some(&host("laptop", false))),
            "claude on laptop"
        );
        assert_eq!(
            session_subtitle(&bare, Some(&host("laptop", true))),
            "laptop, offline"
        );
    }

    #[test]
    fn only_a_disconnected_desktop_replaces_the_subtitle() {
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
    fn stepping_wraps_around_and_starts_from_either_end() {
        let tabs = [1, 2, 3];
        assert_eq!(adjacent_tab(&tabs, Some(3), TabStep::Next), Some(1));
        assert_eq!(adjacent_tab(&tabs, Some(1), TabStep::Previous), Some(3));
        assert_eq!(adjacent_tab(&tabs, Some(2), TabStep::Next), Some(3));
        assert_eq!(adjacent_tab(&tabs, None, TabStep::Next), Some(1));
        assert_eq!(adjacent_tab(&tabs, None, TabStep::Previous), Some(3));
        assert_eq!(adjacent_tab::<u8>(&[], None, TabStep::Next), None);
    }
}
