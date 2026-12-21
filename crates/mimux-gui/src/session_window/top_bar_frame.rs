//! The session window's frame: its header and tab row across its full width as the [top bar], one
//! band of glass over the terminal stage with its side panel slot.
//!
//! [top bar]: crate::top_bar

use std::{
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gio, prelude::*};
use mimux_gui::{
    keybindings::Keybindings,
    window_shell::side_panel::{SidePanel, SidePanelSide},
};

use super::{
    SessionWindow, actions::tab_menu_hooks, expiry::Expiry, keyboard_return_handler, weak_handler,
};
use crate::{
    agents_column::AgentsColumn,
    glass_look::{self, GlassLook},
    overlay_layer::{OverlayLayer, PanelSide},
    side_panel_view::SidePanelView,
    tab_row::TabRow,
    top_bar,
    window_header::{HeaderPanelToggles, WindowHeader},
    window_view::{TopBarView, WINDOW_TITLE, WindowView},
};

const WINDOW_WIDTH_DEFAULT: i32 = 960;
const WINDOW_HEIGHT_DEFAULT: i32 = 600;
/// How long the tab row says why a tab move did not save.
const TAB_MOVE_FAILED_DURATION: Duration = Duration::from_secs(10);

/// The session window's header and tab row over the terminal's top edge.
pub(super) struct TopBarFrame {
    /// The band over the terminal stage, with the stage running up beneath it.
    band: libadwaita::ToolbarView,
    header: WindowHeader,
    tab_row: TabRow,
    /// Clears why a tab move failed once it has shown long enough.
    tab_move_failure_expiry: Expiry<u64>,
}

impl TopBarFrame {
    /// The header and tab row across the window's full width, as one band over the terminal
    /// stage with its side panel slot; toggling a panel leaves the header and tabs in place. The
    /// stage's overlays go below the band once [`Self::keep_overlays_below`] connects.
    pub(super) fn new(
        session: &Weak<SessionWindow>,
        application: &libadwaita::Application,
        profile_action: &gio::SimpleAction,
        stage: &gtk4::Overlay,
        layer: &OverlayLayer,
    ) -> (Self, gtk4::ApplicationWindow, SidePanelView) {
        let slot = SidePanelView::new(stage, SidePanelSide::End, WINDOW_WIDTH_DEFAULT);
        let header = WindowHeader::new(
            layer,
            format!("app.{}", profile_action.name()),
            profile_selector_handler(session.clone()),
            keyboard_return_handler(session.clone()),
            HeaderPanelToggles {
                agents: Box::new(weak_handler(session, |session, open| {
                    session.show_side_panel(SidePanel::Agents, open);
                })),
                branches: Box::new(weak_handler(session, |session, open| {
                    session.show_side_panel(SidePanel::Branches, open);
                })),
            },
        );
        header
            .tour
            .connect(weak_handler(session, |session, command| {
                session.shell.borrow_mut().agent_tour_command(command);
                session.refresh();
                session.return_keyboard();
            }));
        let tab_row = TabRow::new(layer, PanelSide::Below, tab_menu_hooks(session));
        tab_row.enable_drag(Rc::new(weak_handler(session, SessionWindow::move_tabs)));
        let content = top_bar::new(
            &[header.widget().upcast_ref(), tab_row.widget().upcast_ref()],
            slot.widget(),
            weak_handler(session, SessionWindow::top_bar_changed),
        );
        layer.set_child(&content);
        let window = libadwaita::ApplicationWindow::builder()
            .application(application)
            .title(WINDOW_TITLE)
            .default_width(WINDOW_WIDTH_DEFAULT)
            .default_height(WINDOW_HEIGHT_DEFAULT)
            .content(layer.widget())
            .build();
        glass_look::load_tint(&WidgetExt::display(&window), GlassLook::SMOKED);
        let frame = Self {
            band: content,
            header,
            tab_row,
            tab_move_failure_expiry: Expiry::new(weak_handler(
                session,
                SessionWindow::clear_tab_move_failure,
            )),
        };
        (frame, window.upcast(), slot)
    }

    /// Lays each of `stage`'s overlays that no placement connected so far claims below the band.
    pub(super) fn keep_overlays_below(&self, stage: &gtk4::Overlay) {
        top_bar::keep_overlays_below(&self.band, stage);
    }

    pub(super) fn band_height(&self) -> u32 {
        top_bar::height(&self.band)
    }

    /// Starts `column` below the band, following its height.
    pub(super) fn keep_column_below(&self, column: &Rc<AgentsColumn>) {
        let column = Rc::downgrade(column);
        self.band.connect_top_bar_height_notify(move |band| {
            if let Some(column) = column.upgrade() {
                column.set_top_inset(top_bar::height(band));
            }
        });
    }

    pub(super) fn show_shortcuts(&self, keybindings: &Keybindings) {
        self.header.show_shortcuts(keybindings);
    }

    /// Draws the header, with the Agents counts when the window offers the Agents sidebar, and
    /// the tab row.
    pub(super) fn show(&self, view: &WindowView, frame: &TopBarView) {
        self.header.show(view);
        self.header.tour.show(
            frame
                .agent_tour
                .as_ref()
                .filter(|_| view.connection_notice.is_none()),
        );
        self.tab_row.show(&view.tabs, &view.host_monograms);
        self.tab_row
            .show_shelves(&view.host_shelves, &view.host_monograms);
        self.tab_row.show_upload(view.upload_status.as_ref());
        let move_failure = frame.tab_move_failure.as_ref();
        self.tab_row
            .show_notice(move_failure.map_or("", |failure| failure.message.as_str()));
        if let Some(failure) = move_failure {
            self.tab_move_failure_expiry
                .expire_after(failure.id, TAB_MOVE_FAILED_DURATION);
        }
        if let Some(agents) = &view.agents {
            self.header.show_agents(
                agents.needing_owner,
                agents.to_review,
                view.start_panel == Some(SidePanel::Agents),
            );
        }
        self.header
            .show_branches(view.end_panel == Some(SidePanel::Branches));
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
