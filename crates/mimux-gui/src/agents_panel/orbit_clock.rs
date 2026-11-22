//! One animation clock for every turning orbit on a thread: a single timer redraws every
//! registered ring in the same tick, so the window paints once per tick however many rows turn,
//! and the timer runs only while a ring is registered.

use std::cell::RefCell;

use gtk4::{glib, prelude::*};

use super::subagent_mark::ORBIT_FRAME_INTERVAL;

thread_local! {
    static ORBIT_CLOCK: RefCell<OrbitClock> = RefCell::default();
}

/// Redraws `ring` on every tick of the shared clock, starting the clock when it is the first.
/// The caller registers each ring once and removes it with [`stop_turning`].
pub(super) fn start_turning(ring: &gtk4::Widget) {
    ORBIT_CLOCK.with_borrow_mut(|clock| {
        if clock.rings.insert(ring.downgrade()) == ClockStep::Start {
            clock.start();
        }
    });
}

/// Stops redrawing `ring`, stopping the clock when no ring remains.
pub(super) fn stop_turning(ring: &gtk4::Widget) {
    ORBIT_CLOCK.with_borrow_mut(|clock| {
        let step = clock
            .rings
            .retain(|member| member.upgrade().is_some_and(|member| &member != ring));
        if step == ClockStep::Stop {
            clock.stop();
        }
    });
}

#[derive(Default)]
struct OrbitClock {
    rings: TurningRings<glib::WeakRef<gtk4::Widget>>,
    timer: Option<glib::SourceId>,
}

impl OrbitClock {
    fn start(&mut self) {
        if self.timer.is_none() {
            self.timer = Some(glib::timeout_add_local(ORBIT_FRAME_INTERVAL, tick));
        }
    }

    fn stop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

/// Redraws every live ring whose window shows, and ends the timer once none remain.
fn tick() -> glib::ControlFlow {
    let rings = ORBIT_CLOCK.with_borrow_mut(|clock| {
        if clock.rings.retain(|ring| ring.upgrade().is_some()) == ClockStep::Stop {
            // Returning `Break` removes the source that is running this tick.
            clock.timer = None;
        }
        clock
            .rings
            .members
            .iter()
            .filter_map(glib::WeakRef::upgrade)
            .collect::<Vec<_>>()
    });
    if rings.is_empty() {
        return glib::ControlFlow::Break;
    }
    // Queued outside the borrow, so a redraw that reaches the registry finds it free.
    for ring in rings {
        let suspended = ring
            .root()
            .and_downcast::<gtk4::Window>()
            .is_some_and(|window| window.is_suspended());
        if !suspended {
            ring.queue_draw();
        }
    }
    glib::ControlFlow::Continue
}

/// What the clock's timer does after the registered rings change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ClockStep {
    /// The first ring arrived: the timer starts.
    Start,
    /// The last ring left: the timer stops.
    Stop,
    /// The timer keeps running, or keeps idle.
    Keep,
}

/// The rings the clock redraws.
#[derive(Debug)]
struct TurningRings<T> {
    members: Vec<T>,
}

impl<T> Default for TurningRings<T> {
    fn default() -> Self {
        Self {
            members: Vec::new(),
        }
    }
}

impl<T> TurningRings<T> {
    fn insert(&mut self, member: T) -> ClockStep {
        self.members.push(member);
        if self.members.len() == 1 {
            ClockStep::Start
        } else {
            ClockStep::Keep
        }
    }

    /// Keeps only the members `keep` accepts.
    fn retain(&mut self, keep: impl FnMut(&T) -> bool) -> ClockStep {
        let had_members = !self.members.is_empty();
        self.members.retain(keep);
        if had_members && self.members.is_empty() {
            ClockStep::Stop
        } else {
            ClockStep::Keep
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_starts_with_the_first_ring_and_stops_when_the_last_leaves() {
        let mut rings = TurningRings::default();
        assert_eq!(rings.insert(1), ClockStep::Start);
        assert_eq!(rings.insert(2), ClockStep::Keep);
        assert_eq!(rings.retain(|ring| *ring != 1), ClockStep::Keep);
        assert_eq!(rings.retain(|ring| *ring != 2), ClockStep::Stop);
        assert_eq!(rings.insert(3), ClockStep::Start);
    }

    #[test]
    fn an_idle_clock_stays_idle_when_nothing_leaves() {
        let mut rings = TurningRings::<u8>::default();
        assert_eq!(rings.retain(|_| false), ClockStep::Keep);
        assert_eq!(rings.insert(1), ClockStep::Start);
        assert_eq!(rings.retain(|_| true), ClockStep::Keep);
    }
}
