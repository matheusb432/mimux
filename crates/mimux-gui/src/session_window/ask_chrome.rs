//! The Ask window's chrome: a row naming its one conversation above a terminal that runs to the
//! other edges, and why a summon failed over that terminal, in an undecorated window that hides
//! once the conversation it showed ends.

use std::cell::Cell;

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::side_panel::SidePanelSide;

use crate::{
    ask_label::AskLabelRow,
    content_area::ContentArea,
    overlay_layer::OverlayLayer,
    quake_notice::QuakeNotice,
    side_panel_view::SidePanelView,
    terminal_config::TerminalConfig,
    window_role::WindowRole,
    window_view::{AskChromeView, WindowView},
};

/// The Ask window's default grid in columns and rows.
const ASK_GRID_DEFAULT: (u32, u32) = (120, 40);
/// About the height of the Ask window's label row, which its stylesheet sets.
const ASK_LABEL_ROW_HEIGHT_PX: i32 = 28;
/// What the Ask window's empty page says while no conversation shows.
const ASK_EMPTY_EXPLANATION: &str =
    "No conversation\nSummoning Ask shows the conversation of the project in view";

/// The Ask window's row naming the conversation above a terminal that runs to the other edges,
/// and why a summon failed over that terminal.
pub(super) struct AskChrome {
    label: AskLabelRow,
    notice: QuakeNotice,
    /// Whether the window showed a conversation at the last redraw, so it hides once that
    /// conversation's session ends.
    had_conversation: Cell<bool>,
    window: gtk4::ApplicationWindow,
}

impl AskChrome {
    /// The Ask window's undecorated window, sized as [`ask_window_size`] decides, with the label
    /// row above the terminal stage and the slot its Appearance panel opens in.
    pub(super) fn new(
        application: &libadwaita::Application,
        stage: &gtk4::Overlay,
        content_area: &ContentArea,
        layer: &OverlayLayer,
        (width, height): (i32, i32),
    ) -> (Self, gtk4::ApplicationWindow, SidePanelView) {
        content_area.explain_empty(ASK_EMPTY_EXPLANATION);
        let notice = QuakeNotice::new();
        stage.add_overlay(notice.widget());
        let slot = SidePanelView::new(stage, SidePanelSide::End, width);
        let label = AskLabelRow::new();
        let content = libadwaita::ToolbarView::new();
        content.add_top_bar(label.widget());
        content.set_content(Some(slot.widget()));
        layer.set_child(&content);
        // As the quake, a bare terminal: a libadwaita window would draw its client-side frame.
        let window = gtk4::ApplicationWindow::builder()
            .application(application)
            .title(WindowRole::Ask.launcher_name())
            .decorated(false)
            .default_width(width)
            .default_height(height)
            .child(layer.widget())
            .build();
        let chrome = Self {
            label,
            notice,
            had_conversation: Cell::new(false),
            window: window.clone(),
        };
        (chrome, window, slot)
    }

    /// Names the conversation and why a summon failed, and hides the window once the conversation
    /// it showed ended, unless the window is closing.
    pub(super) fn show(&self, view: &WindowView, chrome: &AskChromeView) {
        self.label.show(&chrome.label);
        self.notice.show(&chrome.status_message);
        if self.had_conversation.replace(chrome.has_conversation)
            && !chrome.has_conversation
            && !view.closing
        {
            eprintln!("hiding the window once its conversation ended");
            // After the redraw, which the window's new state may start again.
            glib::idle_add_local_once(glib::clone!(
                #[weak(rename_to = window)]
                self.window,
                move || window.minimize()
            ));
        }
    }
}

/// The Ask window's size in logical pixels before the user resizes it: an
/// [`ASK_GRID_DEFAULT`] grid of the configured font's cells within its padding, below the label
/// row.
pub(super) fn ask_window_size(terminal: &TerminalConfig) -> (i32, i32) {
    let metrics = terminal.initial_metrics();
    let scale = crate::application::expected_scale_factor().get();
    let (columns, rows) = ASK_GRID_DEFAULT;
    let padding = metrics.padding;
    let width = columns * metrics.cell.width() + padding.left + padding.right;
    let height = rows * metrics.cell.height() + padding.top + padding.bottom;
    let logical = |pixels: u32| i32::try_from(pixels / scale).unwrap_or(i32::MAX);
    (
        logical(width),
        logical(height).saturating_add(ASK_LABEL_ROW_HEIGHT_PX),
    )
}
