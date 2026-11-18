//! A program's render hold: while it draws inside synchronized output (DEC private mode 2026),
//! frames keep the screen it left when the hold began.

use std::time::{Duration, Instant};

/// How long a render hold lasts before the engine ends it, as Ghostty's `sync_reset_ms` in
/// `src/termio/Thread.zig` bounds synchronized output, so a program that never ends its hold
/// cannot freeze the screen.
pub(crate) const RENDER_HOLD_DURATION_MAX: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum RenderHold {
    #[default]
    Released,
    Held {
        expires_at: Instant,
        /// Whether the render state captured when the hold began still waits to be copied into
        /// a frame.
        capture_unpublished: bool,
    },
}

/// Where the next frame update reads the terminal's screen from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FrameSource {
    /// The terminal as it is now.
    Terminal,
    /// The render state captured when the hold began.
    Capture,
    /// Nowhere: the frame keeps what it shows.
    Unchanged,
}

impl RenderHold {
    /// A hold beginning at `now`; `captured` tells whether the render state holds the screen the
    /// program left.
    pub(crate) fn begin(now: Instant, captured: bool) -> Self {
        Self::Held {
            expires_at: now + RENDER_HOLD_DURATION_MAX,
            capture_unpublished: captured,
        }
    }

    pub(crate) const fn expires_at(self) -> Option<Instant> {
        match self {
            Self::Released => None,
            Self::Held { expires_at, .. } => Some(expires_at),
        }
    }

    pub(crate) fn is_expired(self, now: Instant) -> bool {
        self.expires_at()
            .is_some_and(|expires_at| now >= expires_at)
    }

    pub(crate) const fn frame_source(self) -> FrameSource {
        match self {
            Self::Released => FrameSource::Terminal,
            Self::Held {
                capture_unpublished: true,
                ..
            } => FrameSource::Capture,
            Self::Held {
                capture_unpublished: false,
                ..
            } => FrameSource::Unchanged,
        }
    }

    /// The hold after a frame update copied its capture.
    pub(crate) const fn capture_published(self) -> Self {
        match self {
            Self::Released => Self::Released,
            Self::Held { expires_at, .. } => Self::Held {
                expires_at,
                capture_unpublished: false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_publishes_its_capture_once_then_keeps_the_frame() {
        let hold = RenderHold::begin(Instant::now(), true);
        assert_eq!(hold.frame_source(), FrameSource::Capture);
        let published = hold.capture_published();
        assert_eq!(published.frame_source(), FrameSource::Unchanged);
        assert_eq!(published.expires_at(), hold.expires_at());

        let uncaptured = RenderHold::begin(Instant::now(), false);
        assert_eq!(uncaptured.frame_source(), FrameSource::Unchanged);
        assert_eq!(RenderHold::Released.frame_source(), FrameSource::Terminal);
    }

    #[test]
    fn a_hold_expires_at_its_bound() {
        let began = Instant::now();
        let hold = RenderHold::begin(began, true);
        let expires_at = began + RENDER_HOLD_DURATION_MAX;
        assert_eq!(hold.expires_at(), Some(expires_at));
        let almost = began + RENDER_HOLD_DURATION_MAX.saturating_sub(Duration::from_millis(1));
        assert!(!hold.is_expired(almost));
        assert!(hold.is_expired(expires_at));
        assert!(!RenderHold::Released.is_expired(expires_at));
    }
}
