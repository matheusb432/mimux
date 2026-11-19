//! The main session window's own frame and features over an empty stage, without a shell or a
//! server behind them, so `mimux-gui dev-agents` draws invented state in the window's layout and
//! the window's tests lay it out. Their handlers reach no window, so what the window does beside
//! its chrome, such as moving the terminal's grid beside the Agents column, does not happen.

use std::rc::{Rc, Weak};

use gtk4::{gio, prelude::*};
use mimux_gui::{
    session_files::{SessionFiles, SessionFilesConnection},
    window_capabilities::WindowCapabilities,
    window_shell::side_panel::SidePanel,
};

use super::{Chrome, FrameInputs, WindowParts, stage::stage_and_layer};
use crate::{
    content_area::ContentArea,
    host_edge::HostEdgeBand,
    overlay_layer::OverlayLayer,
    style::{self, ChromeColors},
    terminal_config::TerminalConfig,
    window_view::WindowView,
};

pub(crate) struct ChromePreview {
    pub(super) chrome: Chrome,
    _layer: OverlayLayer,
    _host_edge: HostEdgeBand,
    _content: ContentArea,
    _style: style::Stylesheet,
    _files: SessionFilesConnection,
}

impl ChromePreview {
    /// The main session window's chrome in `config`'s font and colors, its Agents column
    /// `column_width` wide; `runtime` would run the file viewer's lookups, which nothing on the
    /// empty stage asks for.
    pub(crate) fn new(
        application: &libadwaita::Application,
        config: TerminalConfig,
        column_width: u32,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        let session = Weak::new();
        let colors = ChromeColors::from_config(&config.ghostty);
        let content = ContentArea::new(config, Rc::new(|_| {}), Rc::new(|_| {}));
        let (stage, layer, host_edge) = stage_and_layer(&session, &content);
        let profile_action = gio::SimpleAction::new("select-profile", None);
        let (files, files_connection) = SessionFiles::awaiting_server(runtime);
        let chrome = Chrome::new(
            WindowCapabilities::MAIN,
            &session,
            FrameInputs {
                application,
                profile_action: &profile_action,
                ask_size: (0, 0),
            },
            WindowParts {
                stage: &stage,
                layer: &layer,
                content: &content,
            },
            column_width,
            files,
        );
        let style = style::load(&WidgetExt::display(&chrome.window), colors);
        style::show_window_background(&chrome.window, colors);
        Self {
            chrome,
            _layer: layer,
            _host_edge: host_edge,
            _content: content,
            _style: style,
            _files: files_connection,
        }
    }

    pub(crate) const fn window(&self) -> &gtk4::ApplicationWindow {
        &self.chrome.window
    }

    /// Starts the side panel slot below the top bar, as the window does once its bar has a
    /// height.
    pub(crate) fn place_slot_below_top_bar(&self) {
        self.chrome
            .slot
            .set_top_inset(self.chrome.frame.top_bar_height());
    }

    /// Draws the frame, the Agents sidebar, and the Branches panel as `view` says, opening the
    /// Agents column while it shows the Agents panel and the slot with the panel it shows.
    pub(crate) fn show(&self, view: &WindowView) {
        self.chrome.frame.show(view);
        if let (Some(panel), Some(drawn)) = (&self.chrome.branches, &view.branches) {
            panel.show(drawn);
        }
        self.chrome.slot.show(view.end_panel);
        if let Some(agents) = &self.chrome.features.agents {
            if let Some(drawn) = &view.agents {
                agents.show(drawn);
            }
            agents
                .column
                .show(view.start_panel == Some(SidePanel::Agents));
        }
    }
}
