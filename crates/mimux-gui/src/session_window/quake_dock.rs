//! The quake window's side of its dock in Mimux's GNOME Shell extension: the pin, and a handle on
//! the inner edge that resizes the window, whose new size the extension remembers per monitor.
//! [Presenting](super::lifecycle) goes through the extension.

use std::{
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    quake::{
        attention::AttentionAnswer,
        dock::SummonReason,
        dock_bus::{QuakeDockBus, QuakeWindowLink},
    },
    window_shell::agents::{
        desk_attention::{DeskAttentionId, DeskAttentionRefusal},
        inbox::InboxCommand,
    },
};
use mimux_models::quake::placement::QuakeEdge;

use super::SessionWindow;

/// How far into the window the resize handle on its inner edge reaches.
const RESIZE_HANDLE_PX: i32 = 6;
const INBOX_STARTUP_WAIT: Duration = Duration::from_secs(3);

/// Answers the extension's calls for the quake window.
struct DockedWindow(Weak<SessionWindow>);

impl QuakeWindowLink for DockedWindow {
    fn summoned(&self, reason: SummonReason) {
        let Some(session) = self.0.upgrade() else {
            return;
        };
        match reason {
            SummonReason::WaitingAgent => session.jump_to_waiting_agent(),
            SummonReason::Inbox => session.open_inbox(),
            SummonReason::Request | SummonReason::Toggle => {}
        }
    }

    fn answer_agent(&self, answer: AttentionAnswer) -> Result<(), DeskAttentionRefusal> {
        let session = self.0.upgrade().ok_or(DeskAttentionRefusal::Unavailable)?;
        let answered = session.shell.borrow_mut().answer_desk_attention(
            &answer.id,
            answer.revision,
            answer.answer,
        );
        session.refresh();
        answered
    }

    fn show_agent(&self, id: &DeskAttentionId) -> Result<(), DeskAttentionRefusal> {
        let session = self.0.upgrade().ok_or(DeskAttentionRefusal::Unavailable)?;
        let shown = session.shell.borrow_mut().show_desk_attention(id);
        session.refresh();
        shown
    }
}

impl SessionWindow {
    /// On a cold launch the window can appear before its agents and app items arrive.
    pub(crate) fn open_inbox(self: &Rc<Self>) {
        if self.show_inbox_if_ready() || self.shell.borrow().desk_attention().available {
            return;
        }
        let session = Rc::downgrade(self);
        let deadline = Instant::now() + INBOX_STARTUP_WAIT;
        glib::timeout_add_local(Duration::from_millis(50), move || {
            if Instant::now() >= deadline
                || session
                    .upgrade()
                    .is_none_or(|window| window.show_inbox_if_ready())
            {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn show_inbox_if_ready(&self) -> bool {
        let shell = self.shell.borrow();
        if shell.server_lost() || shell.is_closing() {
            return true;
        }
        let Some(strip) = shell.agents_inbox_strip() else {
            return false;
        };
        drop(shell);
        self.close_quake_list();
        if !strip.open {
            self.shell
                .borrow_mut()
                .agents_inbox_command(InboxCommand::Toggle);
        }
        self.refresh();
        if let Some(sheet) = &self.inbox {
            sheet.focus();
        }
        true
    }

    /// Serves the quake's dock for this window and adds the resize handle on its inner edge.
    pub(crate) fn attach_quake_bus(self: &Rc<Self>, bus: Rc<QuakeDockBus>) {
        bus.set_window(self.window.id(), Rc::new(DockedWindow(Rc::downgrade(self))));
        self.stage.add_overlay(&resize_handle(bus.edge()));
        self.quake_bus.replace(Some(bus));
    }

    /// Announces the agents in the quake's inbox to Mimux Shell; other windows publish none.
    pub(super) fn publish_attention(&self) {
        let bus = self.quake_bus.borrow().clone();
        if let Some(bus) = bus {
            bus.publish_attention(&self.shell.borrow().desk_attention());
        }
    }

    /// Ghostty's `toggle_window_float_on_top` pins or unpins the quake; other windows have no pin.
    pub(super) fn toggle_quake_pin(&self) -> bool {
        let bus = self.quake_bus.borrow().clone();
        bus.is_some_and(|bus| {
            bus.set_pinned(!bus.pinned());
            true
        })
    }
}

/// An invisible strip along the edge facing the screen's middle, which starts the compositor's
/// resize of that edge when pressed.
fn resize_handle(edge: QuakeEdge) -> gtk4::Widget {
    let (surface_edge, cursor) = match edge {
        QuakeEdge::Right => (gdk::SurfaceEdge::West, "ew-resize"),
        QuakeEdge::Left => (gdk::SurfaceEdge::East, "ew-resize"),
        QuakeEdge::Top => (gdk::SurfaceEdge::South, "ns-resize"),
        QuakeEdge::Bottom => (gdk::SurfaceEdge::North, "ns-resize"),
    };
    let handle = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    handle.add_css_class("quake-resize-handle");
    if edge.is_vertical() {
        handle.set_width_request(RESIZE_HANDLE_PX);
        handle.set_valign(gtk4::Align::Fill);
        handle.set_halign(if edge == QuakeEdge::Right {
            gtk4::Align::Start
        } else {
            gtk4::Align::End
        });
    } else {
        handle.set_height_request(RESIZE_HANDLE_PX);
        handle.set_halign(gtk4::Align::Fill);
        handle.set_valign(if edge == QuakeEdge::Top {
            gtk4::Align::End
        } else {
            gtk4::Align::Start
        });
    }
    handle.set_cursor_from_name(Some(cursor));
    let press = gtk4::GestureClick::new();
    press.set_button(gdk::BUTTON_PRIMARY);
    press.connect_pressed(move |gesture, _, x, y| {
        let Some(widget) = gesture.widget() else {
            return;
        };
        let Some(native) = widget.native() else {
            return;
        };
        let Some(toplevel) = native.surface().and_downcast::<gdk::Toplevel>() else {
            return;
        };
        // Graphene points are single precision, which a widget's coordinates fit.
        #[expect(clippy::cast_possible_truncation)]
        let pressed = gtk4::graphene::Point::new(x as f32, y as f32);
        let Some(point) = widget.compute_point(&native, &pressed) else {
            return;
        };
        let (offset_x, offset_y) = native.surface_transform();
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        toplevel.begin_resize(
            surface_edge,
            gesture.device().as_ref(),
            gdk::BUTTON_PRIMARY.cast_signed(),
            f64::from(point.x()) + offset_x,
            f64::from(point.y()) + offset_y,
            gesture.current_event_time(),
        );
    });
    handle.add_controller(press);
    handle.upcast()
}
