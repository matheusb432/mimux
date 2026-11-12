//! A class whose CSS animation marks a row for a while, and plays from its start when the row is
//! marked again.
//!
//! GTK restyles a widget in its frame's layout phase and keeps a running animation whose class it
//! still finds there, so a class taken off and given back before that phase leaves the animation
//! on its first schedule. Marking a row that holds the class takes it off until a later frame.

use std::{
    cell::Cell,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::prelude::*;

use crate::{motion, once_timer::OnceTimer};

pub(super) struct RowMark {
    row: gtk4::glib::WeakRef<gtk4::Box>,
    class: &'static str,
    /// How long the row keeps the class, which its animation lasts.
    duration: Duration,
    /// Takes the class off once `duration` has passed.
    ending: OnceTimer,
    /// Set while the class is off until a later frame, which gives it back.
    restarting: Cell<bool>,
}

impl RowMark {
    pub(super) fn new(row: &gtk4::Box, class: &'static str, duration: Duration) -> Rc<Self> {
        Rc::new(Self {
            row: row.downgrade(),
            class,
            duration,
            ending: OnceTimer::default(),
            restarting: Cell::new(false),
        })
    }

    /// Gives the row the class for the mark's duration, starting its animation over when it
    /// runs already.
    pub(super) fn mark(self: &Rc<Self>) {
        let Some(row) = self.row.upgrade() else {
            return;
        };
        if self.restarting.get() {
            return;
        }
        if !row.has_css_class(self.class) {
            self.hold(&row);
            return;
        }
        row.remove_css_class(self.class);
        self.restarting.set(true);
        let mark = Rc::downgrade(self);
        motion::after_frames(row.upcast_ref(), Duration::ZERO, move || {
            if let Some(mark) = Weak::upgrade(&mark)
                && let Some(row) = mark.row.upgrade()
            {
                mark.restarting.set(false);
                mark.hold(&row);
            }
        });
    }

    fn hold(&self, row: &gtk4::Box) {
        row.add_css_class(self.class);
        let row = row.downgrade();
        let class = self.class;
        self.ending.start(self.duration, move || {
            if let Some(row) = row.upgrade() {
                row.remove_css_class(class);
            }
        });
    }
}
