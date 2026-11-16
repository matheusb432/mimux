//! The session window's chrome: its header and tab row across its full width as the [top bar],
//! one band of glass over the terminal stage with its side panel slot, and the Agents column over
//! the stage's start edge below the band, with the file viewer and the Resume confirmation over
//! the stage.
//!
//! [top bar]: crate::top_bar

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gio, glib, prelude::*};
use mimux_client::local_server::{pet_state::PetStateDirectory, usage_display};
use mimux_gui::{
    path_hover::MarkedPath,
    session_files::SessionFiles,
    window_shell::{
        side_panel::{SidePanel, SidePanelSide},
        tabs::NativeTabId,
    },
};
use mimux_models::HostSession;
use mimux_wire::usage_display::UsageDisplayChoices;

use super::{Chrome, SessionWindow, actions::tab_menu_hooks, expiry::Expiry, weak_handler};
use crate::{
    agents_column::AgentsColumn,
    agents_panel::{AgentsPanelCommand, AgentsPanelHandler},
    agents_resume_modal::ResumeModal,
    agents_sidebar::AgentsSidebar,
    content_area::ContentArea,
    file_viewer_card::FileViewerCard,
    glass_look::{self, GlassLook},
    overlay_layer::{OverlayLayer, PanelSide},
    side_panel_view::SidePanelView,
    tab_row::TabRow,
    terminal_path_hover::{PathOpened, TerminalPathHover},
    top_bar,
    window_header::WindowHeader,
    window_view::{TabsChromeView, WINDOW_TITLE, WindowView},
};

const WINDOW_WIDTH_DEFAULT: i32 = 960;
const WINDOW_HEIGHT_DEFAULT: i32 = 600;
const TERMINAL_WIDTH_MIN_PX: u32 = 320;
/// How long the tab row says why a tab move did not save.
const TAB_MOVE_FAILED_DURATION: Duration = Duration::from_secs(10);

/// The session window's header and tab row over the terminal's top edge, and its Agents sidebar
/// below them, over the terminal's start edge.
pub(super) struct MainChrome {
    header: WindowHeader,
    tab_row: TabRow,
    pub(super) column: Rc<AgentsColumn>,
    pub(super) agents: Rc<AgentsSidebar>,
    /// Marks paths under the pointer while Ctrl is held and opens them in `viewer`.
    paths: Rc<TerminalPathHover>,
    pub(super) viewer: Rc<FileViewerCard>,
    /// Confirms a Resume over the whole stage.
    pub(super) resume: Rc<ResumeModal>,
    /// The usage account choices the Agents sidebar's foot follows, read again as their file
    /// changes and on the sidebar's periodic redraw rather than at every redraw.
    pub(super) usage_choices: RefCell<UsageDisplayChoices>,
    _usage_choices_monitor: Option<gio::FileMonitor>,
    /// Clears why a tab move failed once it has shown long enough.
    tab_move_failure_expiry: Expiry<u64>,
}

/// Where the main window's terminal shows: its stage, and the content area within the stage,
/// with the width the Agents column remembered.
#[derive(Clone, Copy)]
pub(super) struct MainStage<'a> {
    pub(super) stage: &'a gtk4::Overlay,
    pub(super) content: &'a ContentArea,
    pub(super) column_width: u32,
}

impl MainChrome {
    /// The session window's header and tab row across its full width, as one band over the
    /// terminal stage with its side panel slot, and the Agents column over the stage's start edge;
    /// toggling either panel leaves the header and tabs in place. Paths Ctrl+clicked in the
    /// terminal open in a file viewer over the stage, the column included.
    pub(super) fn new(
        session: &Weak<SessionWindow>,
        application: &libadwaita::Application,
        profile_action: &gio::SimpleAction,
        stage: MainStage<'_>,
        layer: &OverlayLayer,
        files: SessionFiles,
    ) -> (Self, gtk4::ApplicationWindow, SidePanelView) {
        let MainStage {
            stage,
            content: content_area,
            column_width,
        } = stage;
        let slot = SidePanelView::new(stage, SidePanelSide::End, WINDOW_WIDTH_DEFAULT);
        let header = WindowHeader::new(
            layer,
            format!("app.{}", profile_action.name()),
            profile_selector_handler(session.clone()),
            keyboard_return_handler(session.clone()),
            weak_handler(session, |session, open| {
                session.show_side_panel(SidePanel::Agents, open);
            }),
        );
        let tab_row = TabRow::new(layer, PanelSide::Below, tab_menu_hooks(session));
        tab_row.enable_drag(Rc::new(weak_handler(session, SessionWindow::move_tabs)));
        let agents = AgentsSidebar::new(layer, agents_handler(session.clone()));
        // The column lies over the terminal's cards and below the file viewer, the drop card, and
        // the palette.
        let column = AgentsColumn::new(
            stage,
            Rc::clone(&agents),
            column_width,
            TERMINAL_WIDTH_MIN_PX,
            Rc::new(weak_handler(session, SessionWindow::column_changed)),
        );
        let viewer = FileViewerCard::new(
            files.clone(),
            Rc::new(keyboard_return_handler(session.clone())),
        );
        stage.add_overlay(viewer.widget());
        let resume = Rc::new(ResumeModal::new(&agents_handler(session.clone())));
        stage.add_overlay(resume.widget());
        let paths = content_area.hover_paths(files, path_open_handler(session.clone()));
        let usage_choices_monitor = watch_usage_display_choices(session.clone());
        let content = top_bar::new(
            &[header.widget().upcast_ref(), tab_row.widget().upcast_ref()],
            slot.widget(),
            weak_handler(session, SessionWindow::top_bar_changed),
        );
        top_bar::keep_overlays_below(&content, stage);
        layer.set_child(&content);
        let window = libadwaita::ApplicationWindow::builder()
            .application(application)
            .title(WINDOW_TITLE)
            .default_width(WINDOW_WIDTH_DEFAULT)
            .default_height(WINDOW_HEIGHT_DEFAULT)
            .content(layer.widget())
            .build();
        glass_look::load_tint(&WidgetExt::display(&window), GlassLook::SMOKED);
        let chrome = Self {
            header,
            tab_row,
            column,
            agents,
            paths,
            viewer,
            resume,
            usage_choices: RefCell::new(usage_display::choices()),
            _usage_choices_monitor: usage_choices_monitor,
            tab_move_failure_expiry: Expiry::new(weak_handler(
                session,
                SessionWindow::clear_tab_move_failure,
            )),
        };
        (chrome, window.upcast(), slot)
    }

    /// Draws the header, the tab row, and an open Agents sidebar, and has the file viewer, the
    /// path hover, and the Resume confirmation follow the shown tab; returns whether the Resume
    /// confirmation let the keyboard go now.
    pub(super) fn show(&self, view: &WindowView, chrome: &TabsChromeView) -> bool {
        self.header.show(view);
        self.tab_row.show(&view.tabs, &view.host_monograms);
        self.tab_row.show_upload(view.upload_status.as_ref());
        let move_failure = chrome.tab_move_failure.as_ref();
        self.tab_row
            .show_notice(move_failure.map_or("", |failure| failure.message.as_str()));
        if let Some(failure) = move_failure {
            self.tab_move_failure_expiry
                .expire_after(failure.id, TAB_MOVE_FAILED_DURATION);
        }
        if let Some(panel) = &chrome.agents_panel {
            self.agents.show(panel);
        }
        self.header.show_agents(
            chrome.agents_needing_owner,
            chrome.agents_to_review,
            view.start_panel == Some(SidePanel::Agents),
        );
        self.viewer
            .follow_tab(chrome.shown_session.as_ref().map(|(tab, _)| *tab));
        self.paths.set_session(chrome.shown_session.clone());
        self.resume.show(chrome.resume_prompt.as_ref())
    }
}

/// Asks the desktop for the profile selector's summaries as it opens.
fn profile_selector_handler(session: Weak<SessionWindow>) -> impl Fn() + 'static {
    move || {
        if let Some(session) = session.upgrade() {
            session.shell.borrow().summarize_profiles();
        }
    }
}

/// Returns the keyboard after a header control lets it go, once GTK has finished closing that
/// control.
fn keyboard_return_handler(session: Weak<SessionWindow>) -> impl Fn() + 'static {
    move || {
        let session = session.clone();
        glib::idle_add_local_once(move || {
            if let Some(session) = session.upgrade() {
                session.return_keyboard();
            }
        });
    }
}

/// Runs the panel's commands; opening a session, as a row or the Resume confirmation does, gives
/// the keyboard back to the terminal, even when that session already showed, so typing reaches the
/// agent.
fn agents_handler(session: Weak<SessionWindow>) -> AgentsPanelHandler {
    let return_keyboard = keyboard_return_handler(session.clone());
    Rc::new(move |command| {
        let opens = matches!(
            command,
            AgentsPanelCommand::Open(_) | AgentsPanelCommand::ConfirmResume
        );
        if let Some(session) = session.upgrade() {
            session.agents_command(command);
        }
        if opens {
            return_keyboard();
        }
    })
}

fn path_open_handler(session: Weak<SessionWindow>) -> PathOpened {
    Rc::new(move |tab, host_session, marked| {
        if let Some(session) = session.upgrade() {
            session.open_path(tab, host_session, marked);
        }
    })
}

/// Redraws an open Agents panel once the settings picker or the pet saves usage display choices,
/// without waiting for its periodic redraw or a new usage sample.
fn watch_usage_display_choices(session: Weak<SessionWindow>) -> Option<gio::FileMonitor> {
    let state = PetStateDirectory::from_environment()?;
    let file = gio::File::for_path(usage_display::saved_path(&state));
    let monitor = file
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .inspect_err(|error| {
            eprintln!(
                "the Agents panel takes up usage account choices only on its periodic redraw: \
                 {error}"
            );
        })
        .ok()?;
    monitor.connect_changed(move |_, _, _, _| {
        let Some(session) = session.upgrade() else {
            return;
        };
        session.refresh_agents();
    });
    Some(monitor)
}

impl SessionWindow {
    /// Whether the file viewer shows, holding the keyboard.
    pub(super) fn viewer_open(&self) -> bool {
        match &self.chrome {
            Chrome::Main(main) => main.viewer.is_open(),
            Chrome::Quake(_) | Chrome::Ask(_) => false,
        }
    }

    /// Opens a path Ctrl+clicked in `tab`, which shows `session`, in the file viewer.
    fn open_path(&self, tab: NativeTabId, session: HostSession, marked: MarkedPath) {
        if let Chrome::Main(main) = &self.chrome {
            main.viewer.open(tab, session, marked.path);
        }
    }
}
