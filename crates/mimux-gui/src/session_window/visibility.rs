//! Whether the window shows, from what GDK reports about its surface: its mapping, its toplevel
//! state, and the monitors the compositor shows it on.
//!
//! The toplevel state alone misses a minimized window under GNOME on Wayland. There GTK, from
//! 4.14 through at least 4.24, applies a configured state such as suspended only as it starts a
//! frame, and after drawing one waits for the compositor's frame callback, which GNOME Shell does
//! not send a window it hides. A window that draws anything once minimized, such as for losing
//! focus, goes on reporting itself shown until it is restored. GDK reports the compositor's
//! monitor leave events as they arrive, and they still say that it took the window off every
//! monitor, so [`SurfaceMonitors`] follows them. Under X11, GTK applies `_NET_WM_STATE_HIDDEN` as
//! it arrives.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk4::{gdk, glib, prelude::*};

use crate::once_timer::OnceTimer;

/// How long a surface stays off every monitor before it counts as off them: GNOME Shell takes a
/// window off its monitor and back within milliseconds while restoring it or opening the
/// overview.
const MONITORS_LEFT_SETTLE_DURATION: Duration = Duration::from_millis(250);

/// Whether the compositor shows a surface on some monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MonitorPresence {
    /// The surface has entered no monitor yet, as before the compositor first shows it.
    Unreported,
    OnMonitor,
    /// The surface left every monitor it entered, and has stayed off them for the settle duration.
    OffMonitors,
}

/// Whether the window shows: mapped, neither minimized nor suspended, and on a monitor once its
/// surface entered one.
pub(super) fn window_shown(
    mapped: bool,
    state: gdk::ToplevelState,
    monitors: MonitorPresence,
) -> bool {
    mapped
        && !state.intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED)
        && monitors != MonitorPresence::OffMonitors
}

/// Follows the monitors a surface is on, reporting its [`MonitorPresence`] as it changes.
pub(super) struct SurfaceMonitors<M> {
    entered: RefCell<Vec<M>>,
    presence: Cell<MonitorPresence>,
    settle: OnceTimer,
    settle_duration: Duration,
    changed: Box<dyn Fn(MonitorPresence)>,
}

impl SurfaceMonitors<gdk::Monitor> {
    /// Calls `changed` as the followed surface's presence changes.
    pub(super) fn for_surface(changed: impl Fn(MonitorPresence) + 'static) -> Rc<Self> {
        Self::new(MONITORS_LEFT_SETTLE_DURATION, changed)
    }

    /// Follows the monitors GDK reports `surface` entering and leaving.
    pub(super) fn follow(self: &Rc<Self>, surface: &gdk::Surface) {
        surface.connect_enter_monitor(glib::clone!(
            #[weak(rename_to = monitors)]
            self,
            move |_, monitor| monitors.enter(monitor.clone())
        ));
        surface.connect_leave_monitor(glib::clone!(
            #[weak(rename_to = monitors)]
            self,
            move |_, monitor| monitors.leave(monitor)
        ));
    }
}

impl<M: PartialEq + 'static> SurfaceMonitors<M> {
    fn new(settle_duration: Duration, changed: impl Fn(MonitorPresence) + 'static) -> Rc<Self> {
        Rc::new(Self {
            entered: RefCell::default(),
            presence: Cell::new(MonitorPresence::Unreported),
            settle: OnceTimer::default(),
            settle_duration,
            changed: Box::new(changed),
        })
    }

    pub(super) fn presence(&self) -> MonitorPresence {
        self.presence.get()
    }

    fn enter(&self, monitor: M) {
        {
            let mut entered = self.entered.borrow_mut();
            if !entered.contains(&monitor) {
                entered.push(monitor);
            }
        }
        self.settle.cancel();
        self.report(MonitorPresence::OnMonitor);
    }

    fn leave(self: &Rc<Self>, monitor: &M) {
        self.entered
            .borrow_mut()
            .retain(|entered| entered != monitor);
        if !self.entered.borrow().is_empty() || self.presence.get() != MonitorPresence::OnMonitor {
            return;
        }
        let monitors = Rc::downgrade(self);
        self.settle.start(self.settle_duration, move || {
            if let Some(monitors) = monitors.upgrade() {
                monitors.report(MonitorPresence::OffMonitors);
            }
        });
    }

    fn report(&self, presence: MonitorPresence) {
        if self.presence.replace(presence) != presence {
            (self.changed)(presence);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITERATIONS_MAX: usize = 1000;
    const SETTLE_DURATION_TEST: Duration = Duration::from_millis(5);

    fn reported_monitors() -> (Rc<SurfaceMonitors<u8>>, Rc<RefCell<Vec<MonitorPresence>>>) {
        let reports: Rc<RefCell<Vec<MonitorPresence>>> = Rc::default();
        let reported = Rc::clone(&reports);
        let monitors = SurfaceMonitors::new(SETTLE_DURATION_TEST, move |presence| {
            reported.borrow_mut().push(presence);
        });
        (monitors, reports)
    }

    /// Runs the main loop until `done`, within a bound so a report that never comes fails.
    fn run_until(context: &glib::MainContext, done: impl Fn() -> bool) {
        for _ in 0..ITERATIONS_MAX {
            if done() {
                return;
            }
            context.iteration(true);
        }
        assert!(done(), "the main loop ran out of iterations");
    }

    /// Runs the main loop past the settle duration.
    fn run_past_settle(context: &glib::MainContext) {
        let elapsed = Rc::new(Cell::new(false));
        let set = Rc::clone(&elapsed);
        glib::timeout_add_local_once(SETTLE_DURATION_TEST * 4, move || set.set(true));
        run_until(context, || elapsed.get());
    }

    #[test]
    fn a_minimized_or_suspended_window_is_hidden_whatever_its_monitors() {
        for state in [gdk::ToplevelState::MINIMIZED, gdk::ToplevelState::SUSPENDED] {
            for monitors in [MonitorPresence::Unreported, MonitorPresence::OnMonitor] {
                assert!(!window_shown(
                    true,
                    state | gdk::ToplevelState::FOCUSED,
                    monitors
                ));
            }
        }
    }

    #[test]
    fn a_window_off_every_monitor_is_hidden_while_its_state_still_says_shown() {
        let state = gdk::ToplevelState::FOCUSED;
        assert!(window_shown(true, state, MonitorPresence::OnMonitor));
        assert!(!window_shown(true, state, MonitorPresence::OffMonitors));
    }

    #[test]
    fn a_mapped_window_shows_before_its_surface_enters_a_monitor() {
        let state = gdk::ToplevelState::empty();
        assert!(window_shown(true, state, MonitorPresence::Unreported));
        assert!(!window_shown(false, state, MonitorPresence::Unreported));
        assert!(!window_shown(false, state, MonitorPresence::OnMonitor));
    }

    #[test]
    fn a_surface_off_its_last_monitor_counts_as_off_monitors_once_settled() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let (monitors, reports) = reported_monitors();
        monitors.enter(1);
        monitors.enter(2);
        monitors.leave(&1);
        run_past_settle(&context);
        assert_eq!(monitors.presence(), MonitorPresence::OnMonitor);

        monitors.leave(&2);
        assert_eq!(monitors.presence(), MonitorPresence::OnMonitor);
        run_until(&context, || {
            monitors.presence() == MonitorPresence::OffMonitors
        });
        monitors.enter(1);
        assert_eq!(
            *reports.borrow(),
            [
                MonitorPresence::OnMonitor,
                MonitorPresence::OffMonitors,
                MonitorPresence::OnMonitor
            ]
        );
    }

    #[test]
    fn a_surface_back_on_a_monitor_within_the_settle_reports_nothing() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let (monitors, reports) = reported_monitors();
        monitors.enter(1);
        monitors.leave(&1);
        monitors.enter(1);
        run_past_settle(&context);
        assert_eq!(monitors.presence(), MonitorPresence::OnMonitor);
        assert_eq!(*reports.borrow(), [MonitorPresence::OnMonitor]);
    }
}
