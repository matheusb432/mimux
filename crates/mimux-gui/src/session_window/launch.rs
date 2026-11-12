//! The window's side of its launch timing: the steps it sees itself, and the report once a painted
//! frame first showed a session's output.

use std::{rc::Rc, time::Instant};

use gtk4::{glib, prelude::*};
use mimux_gui::{tab_terminal::TabTerminal, window_shell::tabs::NativeTabId};

use super::SessionWindow;
use crate::launch_timing::{LaunchStep, ShownTerminalTimes};

impl SessionWindow {
    /// Records when the window maps, and reports the launch once a painted frame first showed a
    /// session's output.
    pub(super) fn follow_launch(self: &Rc<Self>) {
        if self.launch.borrow().is_none() {
            return;
        }
        self.window.connect_map(glib::clone!(
            #[weak(rename_to = session)]
            self,
            move |_| session.launch_step(LaunchStep::Mapped)
        ));
        let session = Rc::downgrade(self);
        self.content.on_first_output_painted(move |id, painted| {
            if let Some(session) = session.upgrade() {
                session.report_launch(id, painted);
            }
        });
    }

    pub(super) fn launch_step(&self, step: LaunchStep) {
        if let Some(timing) = self.launch.borrow_mut().as_mut() {
            timing.finish(step);
        }
    }

    /// Records the launch's steps that the window's shell shows finished.
    pub(super) fn follow_launch_shell(&self) {
        if let Some(timing) = self.launch.borrow_mut().as_mut() {
            timing.follow_shell(&self.shell.borrow());
        }
    }

    /// Logs the launch's timing now that tab `id`'s output painted at `painted`; a tab running a
    /// local program, such as the Settings tab, reports nothing.
    fn report_launch(&self, id: NativeTabId, painted: Instant) {
        let Some(mut timing) = self.launch.take() else {
            return;
        };
        if let Some(start) = self.content.renderer_start() {
            timing.finish_at(LaunchStep::RendererReady, start.finished);
            let work = timing.work_mut();
            work.renderer_setup = Some(start.setup);
            work.shader_compile = Some(start.shader_compile);
        }
        let shell = self.shell.borrow();
        let Some(tab) = shell.tabs().session(id) else {
            return;
        };
        let terminal = shell.terminal(id);
        let times = ShownTerminalTimes {
            attached: terminal.and_then(TabTerminal::first_attached),
            output_published: terminal.and_then(|terminal| terminal.frame().output_published()),
        };
        timing.report_drawn(tab.session(), times, painted);
    }
}
