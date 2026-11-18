//! Decides when the next frame draws.

use std::time::Duration;

use tokio::time::Instant;

const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const INPUT_BATCH_INTERVAL: Duration = Duration::from_millis(1);

/// Paces frames to one per `FRAME_INTERVAL`.
///
/// The frame that replaces a loading placeholder with content is the one exception: it draws
/// as soon as the content is applied, once however many placeholders it replaces.
pub(super) struct FramePacer {
    redraw: bool,
    frame_next: Instant,
    placeholder_replaced: bool,
}

impl FramePacer {
    pub const fn new(now: Instant) -> Self {
        Self {
            redraw: true,
            frame_next: now,
            placeholder_replaced: false,
        }
    }

    pub const fn wants_frame(&self) -> bool {
        self.redraw
    }

    /// When the wanted frame is due, or `None` when it is due now.
    pub const fn deadline(&self) -> Option<Instant> {
        if self.placeholder_replaced {
            None
        } else {
            Some(self.frame_next)
        }
    }

    pub const fn request_frame(&mut self) {
        self.redraw = true;
    }

    pub const fn task_applied(&mut self, placeholder_replaced: bool) {
        self.redraw = true;
        self.placeholder_replaced |= placeholder_replaced;
    }

    /// Coalesces input arriving together without extending a pending frame's deadline.
    pub fn input_applied(&mut self, changed: bool, now: Instant) {
        if changed && !self.redraw {
            self.frame_next = self.frame_next.max(now + INPUT_BATCH_INTERVAL);
        }
        self.redraw |= changed;
    }

    pub fn frame_drawn(&mut self, now: Instant) {
        self.redraw = false;
        self.placeholder_replaced = false;
        self.frame_next = now + FRAME_INTERVAL;
    }
}

/// Completes when a frame with `deadline` is due.
pub(super) async fn frame_due(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn_pacer() -> (FramePacer, Instant) {
        let drawn = Instant::now();
        let mut pacer = FramePacer::new(drawn);
        pacer.frame_drawn(drawn);
        (pacer, drawn)
    }

    #[test]
    fn the_first_frame_is_due_at_once() {
        let now = Instant::now();
        let pacer = FramePacer::new(now);
        assert!(pacer.wants_frame());
        assert_eq!(pacer.deadline(), Some(now));
    }

    #[test]
    fn a_task_without_a_placeholder_keeps_the_deadline() {
        let (mut pacer, drawn) = drawn_pacer();
        assert!(!pacer.wants_frame());
        pacer.task_applied(false);
        assert!(pacer.wants_frame());
        assert_eq!(pacer.deadline(), Some(drawn + FRAME_INTERVAL));
    }

    #[test]
    fn a_replaced_placeholder_draws_at_once_and_the_next_frame_keeps_the_interval() {
        let (mut pacer, _) = drawn_pacer();
        pacer.task_applied(true);
        assert!(pacer.wants_frame());
        assert_eq!(pacer.deadline(), None);

        let early = Instant::now();
        pacer.frame_drawn(early);
        assert!(!pacer.wants_frame());
        pacer.task_applied(false);
        assert_eq!(pacer.deadline(), Some(early + FRAME_INTERVAL));
    }

    #[test]
    fn a_burst_of_replaced_placeholders_draws_one_early_frame() {
        let (mut pacer, _) = drawn_pacer();
        pacer.task_applied(true);
        pacer.task_applied(true);
        pacer.task_applied(false);
        assert_eq!(pacer.deadline(), None);

        let early = Instant::now();
        pacer.frame_drawn(early);
        assert!(!pacer.wants_frame());
        pacer.task_applied(false);
        pacer.task_applied(false);
        assert_eq!(pacer.deadline(), Some(early + FRAME_INTERVAL));
    }

    #[test]
    fn input_coalesces_without_moving_a_pending_deadline() {
        let (mut pacer, drawn) = drawn_pacer();
        pacer.input_applied(false, drawn);
        assert!(!pacer.wants_frame());

        let idle = drawn + FRAME_INTERVAL * 2;
        pacer.input_applied(true, idle);
        assert_eq!(pacer.deadline(), Some(idle + INPUT_BATCH_INTERVAL));

        pacer.input_applied(true, idle + INPUT_BATCH_INTERVAL);
        assert_eq!(pacer.deadline(), Some(idle + INPUT_BATCH_INTERVAL));
    }

    #[test]
    fn input_while_content_waits_does_not_delay_it() {
        let (mut pacer, drawn) = drawn_pacer();
        pacer.task_applied(true);
        pacer.input_applied(true, drawn);
        assert_eq!(pacer.deadline(), None);
    }

    #[test]
    fn a_requested_frame_keeps_the_deadline() {
        let (mut pacer, drawn) = drawn_pacer();
        pacer.request_frame();
        assert!(pacer.wants_frame());
        assert_eq!(pacer.deadline(), Some(drawn + FRAME_INTERVAL));
    }
}
