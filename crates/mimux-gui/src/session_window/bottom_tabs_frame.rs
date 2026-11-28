//! The quake's frame: its tab row along the window's bottom edge, below a terminal that runs to the
//! other edges, with its notice over that terminal, in an undecorated window the GNOME Shell
//! extension docks. The row ends with the needs-you strip, when the window offers the
//! [inbox](super::agents_inbox), and the new-tab button, which toggles the
//! [session list](super::session_list) when the window offers one.

use std::rc::Weak;

use gtk4::prelude::*;
use mimux_gui::window_shell::side_panel::SidePanelSide;

use super::{SessionWindow, actions::tab_menu_hooks, weak_handler};
use crate::{
    agents_inbox_sheet::InboxStrip,
    content_area::ContentArea,
    overlay_layer::{OverlayLayer, PanelSide},
    quake_notice::QuakeNotice,
    side_panel_view::SidePanelView,
    tab_actions::TabAction,
    tab_row::TabRow,
    window_role::WindowRole,
    window_view::{BottomTabsView, WindowView},
};

/// The quake's size before the extension places it, as a right-docked column.
const QUAKE_WIDTH_DEFAULT: i32 = 640;
/// The quake is narrow, so its terminal yields more of its width to the side panel.
pub(super) const QUAKE_TERMINAL_WIDTH_MIN_PX: i32 = 200;
const QUAKE_HEIGHT_DEFAULT: i32 = 800;
/// What the quake's empty page says while it holds no session, above the list that stays open.
const QUAKE_EMPTY_EXPLANATION: &str =
    "No sessions in the quake\nStart one or attach a running session from the list";

/// The quake's tab row below a terminal that runs to the other edges, and its notice over that
/// terminal.
pub(super) struct BottomTabsFrame {
    tab_row: TabRow,
    notice: QuakeNotice,
    /// Absent when the window offers no inbox.
    inbox_strip: Option<InboxStrip>,
}

impl BottomTabsFrame {
    pub(super) fn new(
        session: &Weak<SessionWindow>,
        application: &libadwaita::Application,
        stage: &gtk4::Overlay,
        content_area: &ContentArea,
        layer: &OverlayLayer,
        agents_inbox: bool,
    ) -> (Self, gtk4::ApplicationWindow, SidePanelView) {
        content_area.explain_empty(QUAKE_EMPTY_EXPLANATION);
        let notice = QuakeNotice::new();
        stage.add_overlay(notice.widget());
        stage.set_width_request(QUAKE_TERMINAL_WIDTH_MIN_PX);
        let slot = SidePanelView::new(stage, SidePanelSide::End, QUAKE_WIDTH_DEFAULT);
        let tab_row = TabRow::new(layer, PanelSide::Above, tab_menu_hooks(session));
        tab_row.widget().add_css_class("bottom");
        let inbox_strip = agents_inbox.then(|| {
            InboxStrip::new(std::rc::Rc::new(weak_handler(
                session,
                SessionWindow::inbox_command,
            )))
        });
        if let Some(strip) = &inbox_strip {
            tab_row.append_button(strip.widget());
        }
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
        (
            Self {
                tab_row,
                notice,
                inbox_strip,
            },
            window,
            slot,
        )
    }

    /// Draws the tab row and the notice.
    pub(super) fn show(&self, view: &WindowView, frame: &BottomTabsView) {
        self.tab_row.show(&view.tabs, &view.host_monograms);
        self.tab_row
            .show_shelves(&view.host_shelves, &view.host_monograms);
        self.tab_row.show_upload(view.upload_status.as_ref());
        self.notice.show(&frame.status_message);
        if let Some(strip) = &self.inbox_strip {
            strip.show(frame.inbox_strip.as_ref());
        }
    }
}
