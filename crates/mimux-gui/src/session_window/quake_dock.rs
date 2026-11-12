//! The quake window's side of its dock in Mimux's GNOME Shell extension: presenting through the
//! extension, the pin, and a handle on the inner edge that resizes the window, whose new size the
//! extension remembers per monitor.

use std::rc::Rc;

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::quake::{
    dock::SummonReason,
    dock_bus::{QuakeDockBus, QuakeWindowLink},
};
use mimux_models::{ghostty::ActivationToken, quake::placement::QuakeEdge};

use super::{Chrome, SessionWindow};

/// How far into the window the resize handle on its inner edge reaches.
const RESIZE_HANDLE_PX: i32 = 6;

/// Answers the extension's calls for the quake window.
struct DockedWindow;

impl QuakeWindowLink for DockedWindow {
    fn summoned(&self, reason: SummonReason) {
        if reason == SummonReason::WaitingAgent {
            tracing::info!(
                "summoned onto the agent that waited longest, which the quake does not find yet, so it shows where it was"
            );
        }
    }
}

impl SessionWindow {
    /// Serves the quake's dock for this window and adds the resize handle on its inner edge.
    pub(crate) fn attach_quake_bus(self: &Rc<Self>, bus: Rc<QuakeDockBus>) {
        bus.set_window(self.window.id(), Rc::new(DockedWindow));
        if let Chrome::Quake(quake) = &self.chrome {
            quake.stage.add_overlay(&resize_handle(bus.edge()));
        }
        self.quake_bus.replace(Some(bus));
    }

    /// Shows the window with `token`. A quake window that already mapped asks the extension, which
    /// slides it in from its edge, and presents itself only when no extension answers.
    pub(crate) fn present(self: &Rc<Self>, token: Option<&ActivationToken>) {
        let bus = self.quake_bus.borrow().clone();
        let Some(bus) = bus.filter(|_| self.window.is_mapped()) else {
            self.present_window(token);
            return;
        };
        let session = Rc::downgrade(self);
        let token = token.cloned();
        glib::spawn_future_local(async move {
            if !bus.show_through_shell().await
                && let Some(session) = session.upgrade()
            {
                session.present_window(token.as_ref());
            }
        });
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
