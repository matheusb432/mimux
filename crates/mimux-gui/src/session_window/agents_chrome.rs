//! The Agents sidebar in its column over the stage's start edge, and the Resume confirmation over
//! the whole stage, for a window that offers the Agents panel.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk4::{gio, prelude::*};
use mimux_client::local_server::{pet_state::PetStateDirectory, usage_display};
use mimux_wire::usage_display::UsageDisplayChoices;

use super::{SessionWindow, keyboard_return_handler, weak_handler};
use crate::{
    agents_column::AgentsColumn,
    agents_panel::{AgentsPanelCommand, AgentsPanelHandler},
    agents_resume_modal::ResumeModal,
    agents_sidebar::AgentsSidebar,
    overlay_layer::OverlayLayer,
    window_view::AgentsView,
};

/// The narrowest the terminal gets beside the Agents column.
const TERMINAL_WIDTH_MIN_PX: u32 = 320;

pub(super) struct AgentsChrome {
    pub(super) column: Rc<AgentsColumn>,
    pub(super) sidebar: Rc<AgentsSidebar>,
    /// Confirms a Resume over the whole stage.
    pub(super) resume: Rc<ResumeModal>,
    /// The usage account choices the sidebar's foot follows, read again as their file changes
    /// and on the sidebar's periodic redraw rather than at every redraw.
    pub(super) usage_choices: RefCell<UsageDisplayChoices>,
    _usage_choices_monitor: Option<gio::FileMonitor>,
}

impl AgentsChrome {
    /// Adds the column over `stage`, `column_width` wide, above the overlays already there; the
    /// Resume confirmation goes over the stage with [`Self::add_resume`].
    pub(super) fn new(
        session: &Weak<SessionWindow>,
        stage: &gtk4::Overlay,
        layer: &OverlayLayer,
        column_width: u32,
    ) -> Self {
        let sidebar = AgentsSidebar::new(layer, agents_handler(session.clone()));
        let column = AgentsColumn::new(
            stage,
            Rc::clone(&sidebar),
            column_width,
            TERMINAL_WIDTH_MIN_PX,
            Rc::new(weak_handler(session, SessionWindow::column_changed)),
        );
        Self {
            column,
            sidebar,
            resume: Rc::new(ResumeModal::new(&agents_handler(session.clone()))),
            usage_choices: RefCell::new(usage_display::choices()),
            _usage_choices_monitor: watch_usage_display_choices(session.clone()),
        }
    }

    /// Adds the Resume confirmation over `stage`, above the overlays already there.
    pub(super) fn add_resume(&self, stage: &gtk4::Overlay) {
        stage.add_overlay(self.resume.widget());
    }

    /// Draws an open sidebar and the Resume confirmation; returns whether the confirmation let
    /// the keyboard go now.
    pub(super) fn show(&self, view: &AgentsView) -> bool {
        if let Some(panel) = &view.panel {
            self.sidebar.show(panel);
        }
        self.resume.show(view.resume_prompt.as_ref())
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
