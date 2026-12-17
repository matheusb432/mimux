//! A phone's visible grid also applies to desktop input. herdr-core takes the size last sent on
//! the channel that types, so keep that channel's size separate from the desktop's preferred fit.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use mimux_models::terminal::{TerminalVisibility, dimensions::TerminalDimensions};

use super::{FrameChannel, HerdrTerminalName, Shared};

#[derive(Debug, Default)]
pub(in crate::herdr_core) struct Viewers(Mutex<Vec<Weak<Shared>>>);

impl Viewers {
    pub(super) fn register(&self, viewer: &Arc<Shared>) {
        let mut viewers = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        viewers.retain(|viewer| viewer.strong_count() > 0);
        viewers.push(Arc::downgrade(viewer));
    }

    /// Release the registry before reading attachment state or writing to another link.
    fn others(&self, viewer: &Shared, phones_only: bool) -> Vec<Arc<Shared>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .rev()
            .filter(|other| !other.ptr_eq(&viewer.me))
            .filter_map(Weak::upgrade)
            .filter(|other| !phones_only || other.phone)
            .collect()
    }
}

impl Shared {
    fn showing(&self, terminal: &HerdrTerminalName) -> Option<(FrameChannel, TerminalDimensions)> {
        let stream = self.stream();
        if stream.visibility != TerminalVisibility::Shown
            || self.terminals.terminal(stream.attached) != Some(terminal)
        {
            return None;
        }
        Some((stream.channel?, stream.dimensions))
    }

    pub(super) fn phone_size(&self, terminal: &HerdrTerminalName) -> Option<TerminalDimensions> {
        if self.phone {
            return None;
        }
        self.driver
            .viewers
            .others(self, true)
            .iter()
            .find_map(|other| other.showing(terminal).map(|(_, size)| size))
    }

    /// Apply the current fit on show or resize. Before typing, refresh a stale channel without
    /// reporting another resize for each keystroke.
    pub(super) fn sync_grid(&self, channel: FrameChannel, claim: bool) {
        let _writing = self.grid.lock().unwrap_or_else(PoisonError::into_inner);
        let (attached, preferred, current) = {
            let stream = self.stream();
            if stream.channel != Some(channel) || stream.visibility != TerminalVisibility::Shown {
                return;
            }
            (stream.attached, stream.dimensions, stream.channel_size)
        };
        let effective = self
            .terminals
            .terminal(attached)
            .and_then(|terminal| self.phone_size(terminal))
            .unwrap_or(preferred);
        if claim || current != effective {
            self.send_size(channel, effective);
            let mut stream = self.stream();
            if stream.channel == Some(channel) {
                stream.channel_size = effective;
            }
        }
    }

    /// A hidden phone keeps its channel, and a desktop may have typed at the phone's size.
    /// In both cases herdr-core needs the remaining viewer's preferred size explicitly.
    pub(super) fn release_phone_grid(&self) {
        if !self.phone {
            return;
        }
        let Some(terminal) = self.terminals.terminal(self.stream().attached) else {
            return;
        };
        let viewers = self.driver.viewers.others(self, false);
        let next = viewers
            .iter()
            .filter_map(|viewer| {
                let (channel, _) = viewer.showing(terminal)?;
                Some((viewer, channel))
            })
            .max_by_key(|(viewer, _)| viewer.phone);
        if let Some((viewer, channel)) = next {
            viewer.sync_grid(channel, true);
        }
    }
}
