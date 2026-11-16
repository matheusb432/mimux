//! The quake's chrome: its tab row along the window's bottom edge, ending with the new-tab button
//! that toggles its session list, below a terminal that runs to the other edges, with its session
//! list and notice over that terminal, in an undecorated window the GNOME Shell extension docks.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk4::prelude::*;
use mimux_gui::{quake::list::QuakeList, window_shell::side_panel::SidePanelSide};

use super::{SessionWindow, actions::tab_menu_hooks, weak_handler};
use crate::{
    content_area::ContentArea,
    overlay_layer::{OverlayLayer, PanelSide},
    quake_notice::QuakeNotice,
    quake_overlay::QuakeOverlay,
    side_panel_view::SidePanelView,
    tab_actions::TabAction,
    tab_row::TabRow,
    window_role::WindowRole,
    window_view::{QuakeChromeView, WindowView},
};

/// The quake's size before the `quake-terminal` extension places it, as a right-docked column.
const QUAKE_WIDTH_DEFAULT: i32 = 640;
/// The quake is narrow, so its terminal yields more of its width to the side panel.
const QUAKE_TERMINAL_WIDTH_MIN_PX: i32 = 200;
const QUAKE_HEIGHT_DEFAULT: i32 = 800;
/// What the quake's empty page says while it holds no session, above the list that stays open.
const QUAKE_EMPTY_EXPLANATION: &str =
    "No sessions in the quake\nStart one or attach a running session from the list";

/// The quake's tab row below a terminal that runs to the other edges, and its session list over
/// that terminal.
pub(super) struct QuakeChrome {
    tab_row: TabRow,
    pub(super) overlay: Rc<QuakeOverlay>,
    pub(super) list: RefCell<QuakeList>,
    notice: QuakeNotice,
    /// The terminal's stage, which holds the resize handle on the window's inner edge.
    pub(super) stage: gtk4::Overlay,
}

impl QuakeChrome {
    pub(super) fn new(
        session: &Weak<SessionWindow>,
        application: &libadwaita::Application,
        stage: &gtk4::Overlay,
        content_area: &ContentArea,
        layer: &OverlayLayer,
    ) -> (Self, gtk4::ApplicationWindow, SidePanelView) {
        content_area.explain_empty(QUAKE_EMPTY_EXPLANATION);
        let notice = QuakeNotice::new();
        stage.add_overlay(notice.widget());
        let overlay =
            QuakeOverlay::new(Rc::new(weak_handler(session, SessionWindow::quake_command)));
        stage.add_overlay(overlay.widget());
        overlay.close_on_press_outside(stage);
        stage.set_width_request(QUAKE_TERMINAL_WIDTH_MIN_PX);
        let slot = SidePanelView::new(stage, SidePanelSide::End, QUAKE_WIDTH_DEFAULT);
        let tab_row = TabRow::new(layer, PanelSide::Above, tab_menu_hooks(session));
        tab_row.widget().add_css_class("bottom");
        tab_row.append_button(
            &gtk4::Button::builder()
                .icon_name("list-add-symbolic")
                .action_name(TabAction::New.detailed())
                .tooltip_text("New tab")
                .css_classes(["flat", "tab-row-new"])
                .build(),
        );
        let content = libadwaita::ToolbarView::new();
        content.set_content(Some(slot.widget()));
        content.add_bottom_bar(tab_row.widget());
        layer.set_child(&content);
        // No title bar, frame, rounded corners, or shadow: the extension docks the
        // bare terminal. A libadwaita window would draw its client-side frame anyway.
        let window = gtk4::ApplicationWindow::builder()
            .application(application)
            .title(WindowRole::Quake.launcher_name())
            .decorated(false)
            .default_width(QUAKE_WIDTH_DEFAULT)
            .default_height(QUAKE_HEIGHT_DEFAULT)
            .child(layer.widget())
            .build();
        let chrome = Self {
            tab_row,
            overlay,
            list: RefCell::new(QuakeList::default()),
            notice,
            stage: stage.clone(),
        };
        (chrome, window, slot)
    }

    /// Draws the tab row, the notice, and the session list; returns whether the list let the
    /// keyboard go now.
    pub(super) fn show(&self, view: &WindowView, chrome: &QuakeChromeView) -> bool {
        self.tab_row.show(&view.tabs, &view.host_monograms);
        self.tab_row.show_upload(view.upload_status.as_ref());
        self.notice.show(&chrome.status_message);
        self.overlay.show(
            chrome.list.as_ref(),
            view.palette.is_none(),
            &view.host_monograms,
        )
    }
}
