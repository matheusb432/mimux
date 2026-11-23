//! The window's overlay layer: one `gtk4::Overlay` at the window's root that shows panels, such
//! as menus and details, anchored to a widget or a point inside the window. A panel is an
//! ordinary widget in the window, not a separate surface, so it takes no grab: screenshots, the
//! rest of the window, and clicks outside it keep working while it shows.
//!
//! One panel shows at a time and holds the keyboard. [`item_keys`] moves between its items, Enter
//! runs one as its button does, and Esc closes it; the keyboard returns to where it was once the
//! panel closes, and moving it elsewhere closes the panel. [`pointer_gate`] decides which presses
//! close the panel and which events reach their targets: guarded widgets, such as the terminal,
//! take no pointer input while a panel shows. [`placement`] decides where a panel goes. The window
//! follows the shown panel's place to blur the terminal beneath it, and the panel draws a lighter
//! tint over that glass.

mod item_keys;
mod placement;
mod pointer_gate;
mod text_menu;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, glib, graphene, prelude::*};
use mimux_gui::key_classes::{holds_chord_modifier, main_key};

use self::{
    item_keys::{ItemStep, step_item},
    placement::{PanelRequest, PanelSize, place_panel},
    pointer_gate::{PointerEventKind, PointerGate, PointerPlace},
    text_menu::{TextKey, TextMenu, text_key, text_target},
};
pub(crate) use self::{
    placement::{LayerRect, PanelSide},
    text_menu::refuse_own_popups,
};
use crate::{
    glass_look,
    motion::{self, CLOSE_DURATION, FadeDriver, FrameTime, Motion, OPEN_DURATION},
    widget_parts::set_class,
};

/// The panels' `border-radius` in the stylesheet, which the glass beneath them follows.
pub(crate) const PANEL_CORNER_RADIUS_PX: f32 = 16.0;
/// Marks a panel, or a card over the stage, over glass the terminal blurs, which draws a lighter
/// tint.
pub(crate) const GLASS_BACKED_CLASS: &str = "glass-backed";

/// Where the shown panel stands and how strongly the glass beneath it shows, as it fades in and
/// out with the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PanelBackdrop {
    /// In the layer's coordinates.
    pub(crate) rect: LayerRect,
    pub(crate) strength: f32,
}

/// Hears where the layer's shown panel stands, or `None` once none shows, and answers whether the
/// window blurs what lies beneath it.
type BackdropFollower = Rc<dyn Fn(&OverlayLayer, Option<PanelBackdrop>) -> bool>;

/// A window's overlay layer; clones share it.
#[derive(Clone)]
pub(crate) struct OverlayLayer {
    shared: Rc<LayerShared>,
}

struct LayerShared {
    overlay: gtk4::Overlay,
    panels: RefCell<Vec<Weak<PanelShared>>>,
    shown: RefCell<Option<Rc<PanelShared>>>,
    /// Where the keyboard was before the shown panel took it.
    returned_focus: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
    guarded: RefCell<Vec<glib::WeakRef<gtk4::Widget>>>,
    gate: Cell<PointerGate>,
    backdrop: RefCell<Option<BackdropFollower>>,
    /// The panel whose glass shows: the shown one, or one fading out.
    glass_panel: RefCell<Weak<PanelShared>>,
    fade: FadeDriver,
    backdrop_queued: Cell<bool>,
    focus_watched: Cell<bool>,
    /// The menu text opens in place of its own, made the first time text asks for one.
    text_menu: RefCell<Option<TextMenu>>,
}

impl OverlayLayer {
    pub(crate) fn new() -> Self {
        let overlay = gtk4::Overlay::builder()
            .css_classes(["overlay-layer"])
            .build();
        let shared = Rc::new(LayerShared {
            overlay,
            panels: RefCell::default(),
            shown: RefCell::default(),
            returned_focus: RefCell::default(),
            guarded: RefCell::default(),
            gate: Cell::default(),
            backdrop: RefCell::default(),
            glass_panel: RefCell::default(),
            fade: FadeDriver::hidden(),
            backdrop_queued: Cell::new(false),
            focus_watched: Cell::new(false),
            text_menu: RefCell::default(),
        });
        // The overlay keeps the layer for as long as it lives: disposing it drops this handler.
        let placing = Rc::clone(&shared);
        shared
            .overlay
            .connect_get_child_position(move |overlay, child| placing.allocation(overlay, child));
        shared.overlay.add_controller(pointer_gate(&shared));
        shared.overlay.add_controller(text_keys(&shared));
        Self { shared }
    }

    /// The layer, which the window holds as its root widget.
    pub(crate) fn widget(&self) -> &gtk4::Overlay {
        &self.shared.overlay
    }

    /// Puts `content`, the rest of the window, beneath the panels.
    pub(crate) fn set_child(&self, content: &impl IsA<gtk4::Widget>) {
        self.shared.overlay.set_child(Some(content));
    }

    /// Keeps the pointer from `widget` while a panel shows: a press there only closes the panel.
    pub(crate) fn guard(&self, widget: &impl IsA<gtk4::Widget>) {
        self.shared
            .guarded
            .borrow_mut()
            .push(widget.upcast_ref::<gtk4::Widget>().downgrade());
    }

    /// Whether a panel shows, which then holds the keyboard.
    pub(crate) fn holds_keyboard(&self) -> bool {
        self.shared.shown.borrow().is_some()
    }

    /// Tells `follow` where the shown panel stands whenever that or its glass changes.
    pub(crate) fn follow_backdrop(
        &self,
        follow: impl Fn(&Self, Option<PanelBackdrop>) -> bool + 'static,
    ) {
        self.shared.backdrop.replace(Some(Rc::new(follow)));
    }

    /// Whether `widget` lies beneath the whole of `rect`, a panel's place, with nothing of the
    /// window's between them; sampled at the panel's corners, inset by its rounding, its edges'
    /// middles, and its middle.
    pub(crate) fn lies_beneath(&self, rect: LayerRect, widget: &impl IsA<gtk4::Widget>) -> bool {
        let Some(content) = self.shared.overlay.child() else {
            return false;
        };
        let widget = widget.upcast_ref::<gtk4::Widget>();
        glass_look::beneath_samples(rect, PANEL_CORNER_RADIUS_PX)
            .iter()
            .all(|sample| {
                let point = self.shared.overlay.compute_point(&content, sample);
                let picked = point.and_then(|point| {
                    content.pick(
                        f64::from(point.x()),
                        f64::from(point.y()),
                        gtk4::PickFlags::DEFAULT,
                    )
                });
                picked.is_some_and(|picked| &picked == widget || picked.is_ancestor(widget))
            })
    }

    /// Asks the backdrop follower again, as when what lies beneath the panel changed.
    pub(crate) fn refresh_backdrop(&self) {
        self.shared.queue_backdrop();
    }
}

impl LayerShared {
    fn panel_of(&self, widget: &gtk4::Widget) -> Option<Rc<PanelShared>> {
        self.panels
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .find(|panel| panel.motion.widget().upcast_ref::<gtk4::Widget>() == widget)
    }

    /// Places `child` when it is a panel; GTK places anything else.
    fn allocation(
        self: &Rc<Self>,
        overlay: &gtk4::Overlay,
        child: &gtk4::Widget,
    ) -> Option<gdk::Rectangle> {
        let panel = self.panel_of(child)?;
        let rect = panel.place(overlay)?;
        if panel.placed.replace(Some(rect)) != Some(rect) {
            self.queue_backdrop();
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "placements are logical pixels within the window"
        )]
        Some(gdk::Rectangle::new(
            rect.x.round() as i32,
            rect.y.round() as i32,
            rect.width.round() as i32,
            rect.height.round() as i32,
        ))
    }

    fn show(self: &Rc<Self>, panel: &Rc<PanelShared>, anchor: PanelAnchor) {
        self.watch_focus();
        let replaced = self.shown.replace(Some(Rc::clone(panel)));
        let replaced = replaced.filter(|shown| !Rc::ptr_eq(shown, panel));
        if self.returned_focus.borrow().is_none() {
            let focus = self.overlay.root().and_then(|root| root.focus());
            self.returned_focus
                .replace(focus.map(|focus| focus.downgrade()));
        }
        panel.anchor.replace(Some(anchor));
        panel.placed.set(None);
        panel.motion.open();
        self.overlay.queue_allocate();
        panel.take_keyboard();
        // The replaced panel closes once the keyboard left it, so its closing motion leaves the
        // keyboard where it is.
        if let Some(replaced) = replaced {
            replaced.motion.close();
            replaced.report_closed();
        }
        self.glass_panel.replace(Rc::downgrade(panel));
        self.fade_glass(1.0, OPEN_DURATION);
    }

    fn hide(self: &Rc<Self>, panel: &Rc<PanelShared>, focus: FocusReturn) {
        let shown = self.shown.borrow().clone();
        if !shown.is_some_and(|shown| Rc::ptr_eq(&shown, panel)) {
            return;
        }
        self.shown.replace(None);
        let returned = self.returned_focus.take().and_then(|focus| focus.upgrade());
        // Without a widget to return to, the closing motion moves the keyboard out of the panel.
        if focus == FocusReturn::Restore
            && panel.holds_focus()
            && let Some(widget) =
                returned.filter(|widget| widget.root() == self.overlay.root() && widget.is_mapped())
        {
            return_focus(&widget);
        }
        panel.motion.close();
        panel.report_closed();
        self.fade_glass(0.0, CLOSE_DURATION);
    }

    /// Closes the shown panel once the keyboard moved elsewhere in the window.
    fn watch_focus(self: &Rc<Self>) {
        if self.focus_watched.get() {
            return;
        }
        let Some(window) = self.overlay.root().and_downcast::<gtk4::Window>() else {
            return;
        };
        self.focus_watched.set(true);
        let layer = Rc::downgrade(self);
        window.connect_focus_widget_notify(move |window| {
            let Some(layer) = layer.upgrade() else {
                return;
            };
            let shown = layer.shown.borrow().clone();
            if let (Some(shown), Some(focus)) = (shown, gtk4::prelude::RootExt::focus(window))
                && !shown.contains(&focus)
            {
                layer.hide(&shown, FocusReturn::Leave);
            }
        });
    }

    /// Fades the glass beneath the panel to `strength` over `duration`, telling the follower at
    /// each frame.
    fn fade_glass(self: &Rc<Self>, strength: f32, duration: Duration) {
        let layer = Rc::downgrade(self);
        let animated = self
            .fade
            .fade(&self.overlay, strength, duration, move |now| {
                if let Some(layer) = layer.upgrade() {
                    layer.tell_backdrop(now);
                }
            });
        if !animated {
            self.queue_backdrop();
        }
    }

    /// Tells the backdrop follower once the current signal returns, since the panel may be
    /// mid-allocation.
    fn queue_backdrop(self: &Rc<Self>) {
        if self.backdrop_queued.replace(true) {
            return;
        }
        let layer = Rc::downgrade(self);
        motion::after_signal(move || {
            if let Some(layer) = layer.upgrade() {
                layer.backdrop_queued.set(false);
                layer.tell_backdrop(FrameTime::now(&layer.overlay));
            }
        });
    }

    fn tell_backdrop(self: &Rc<Self>, now: FrameTime) {
        let Some(follow) = self.backdrop.borrow().clone() else {
            return;
        };
        let strength = self.fade.strength_at(now);
        let panel = self.glass_panel.borrow().upgrade();
        let backdrop = panel.as_ref().and_then(|panel| {
            let rect = panel.placed.get()?;
            (strength > 0.0 && panel.motion.widget().is_visible())
                .then_some(PanelBackdrop { rect, strength })
        });
        let glass = follow(
            &OverlayLayer {
                shared: Rc::clone(self),
            },
            backdrop,
        );
        // A panel without a backdrop has faded out or is not placed yet, so it shows nothing that
        // its class would change; keeping the class spares restyling the panel's widgets as each
        // fade starts and ends.
        if let Some(panel) = panel
            && backdrop.is_some()
        {
            set_class(&panel.card, GLASS_BACKED_CLASS, glass);
        }
    }
}

/// Gives `widget` the keyboard back, leaving a text field's selection as it was rather than
/// selecting all of its text, as taking the keyboard otherwise does.
fn return_focus(widget: &gtk4::Widget) {
    match widget.downcast_ref::<gtk4::Text>() {
        Some(text) => {
            text.grab_focus_without_selecting();
        }
        None => {
            widget.grab_focus();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FocusReturn {
    /// Returns the keyboard to where it was before the panel took it.
    Restore,
    /// Leaves it where it moved.
    Leave,
}

/// Watches every pointer event in the layer before its target does.
fn pointer_gate(layer: &Rc<LayerShared>) -> gtk4::EventControllerLegacy {
    let gate = gtk4::EventControllerLegacy::new();
    gate.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let layer = Rc::downgrade(layer);
    gate.connect_event(move |_, event| {
        let Some(layer) = layer.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let kind = match event.event_type() {
            gdk::EventType::ButtonPress if event.triggers_context_menu() => {
                PointerEventKind::ContextPress
            }
            gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => PointerEventKind::Press,
            gdk::EventType::ButtonRelease
            | gdk::EventType::TouchEnd
            | gdk::EventType::TouchCancel => PointerEventKind::Release,
            gdk::EventType::MotionNotify
            | gdk::EventType::Scroll
            | gdk::EventType::TouchUpdate
            | gdk::EventType::TouchpadSwipe
            | gdk::EventType::TouchpadPinch
            | gdk::EventType::TouchpadHold => PointerEventKind::Other,
            _ => return glib::Propagation::Proceed,
        };
        let shown = layer.shown.borrow().clone();
        let mut gate = layer.gate.get();
        let landing = if shown.is_some() || kind == PointerEventKind::ContextPress {
            layer.landing(event, shown.as_deref())
        } else {
            Landing::ELSEWHERE
        };
        let route = gate.route(shown.is_some(), kind, landing.place);
        layer.gate.set(gate);
        if route.closes
            && let Some(shown) = shown
        {
            layer.hide(&shown, FocusReturn::Restore);
        }
        if route.opens_text_menu
            && let Some((text, point)) = landing.text
        {
            let (x, y) = (f64::from(point.x()), f64::from(point.y()));
            layer.open_text_menu(&text, PanelAnchor::at_point(&text, x, y, PanelSide::Below));
        }
        if route.reaches {
            glib::Propagation::Proceed
        } else {
            glib::Propagation::Stop
        }
    });
    gate
}

/// Where a pointer event lands, and the text it lands on with the point there in its own
/// coordinates.
struct Landing {
    place: PointerPlace,
    text: Option<(gtk4::Widget, graphene::Point)>,
}

impl Landing {
    const ELSEWHERE: Self = Self {
        place: PointerPlace::Elsewhere,
        text: None,
    };
}

/// Opens the layer's text menu, or does nothing, on the keys that would open the focused text's
/// own popups.
fn text_keys(layer: &Rc<LayerShared>) -> gtk4::EventControllerKey {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let layer = Rc::downgrade(layer);
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let Some(layer) = layer.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let Some(text_key) = text_key(key, modifiers) else {
            return glib::Propagation::Proceed;
        };
        let focus = layer.overlay.root().and_then(|root| root.focus());
        let Some(text) = focus.as_ref().and_then(text_target) else {
            return glib::Propagation::Proceed;
        };
        let in_panel = layer
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|shown| shown.contains(&text));
        if text_key == TextKey::OpenMenu && !in_panel {
            layer.open_text_menu(&text, PanelAnchor::beside(&text, PanelSide::Below));
        }
        glib::Propagation::Stop
    });
    keys
}

impl LayerShared {
    /// Where `event` lands in the layer while `shown`, if any, shows.
    fn landing(&self, event: &gdk::Event, shown: Option<&PanelShared>) -> Landing {
        let Some((picked, point)) = self.picked(event) else {
            return Landing::ELSEWHERE;
        };
        let text = text_target(&picked).and_then(|text| {
            let local = self.overlay.compute_point(&text, &point)?;
            Some((text, local))
        });
        let within = |widget: &gtk4::Widget| &picked == widget || picked.is_ancestor(widget);
        let guarded = || {
            self.guarded
                .borrow()
                .iter()
                .filter_map(glib::WeakRef::upgrade)
                .any(|widget| within(&widget))
        };
        let place = match shown {
            Some(shown) if shown.contains(&picked) && text.is_some() => PointerPlace::PanelText,
            Some(shown) if shown.contains(&picked) => PointerPlace::Panel,
            Some(shown) if shown.opener().is_some_and(|opener| within(&opener)) => {
                PointerPlace::Opener
            }
            _ if guarded() => PointerPlace::Guarded,
            _ if text.is_some() => PointerPlace::Text,
            _ => PointerPlace::Elsewhere,
        };
        Landing { place, text }
    }

    /// Opens the text menu for `text` at `anchor`, closing any panel that shows.
    fn open_text_menu(self: &Rc<Self>, text: &gtk4::Widget, anchor: PanelAnchor) {
        let mut menu = self.text_menu.borrow_mut();
        let menu = menu.get_or_insert_with(|| {
            TextMenu::new(&OverlayLayer {
                shared: Rc::clone(self),
            })
        });
        menu.open(text, anchor);
    }

    /// The widget under `event`'s position, and the position in the layer.
    fn picked(&self, event: &gdk::Event) -> Option<(gtk4::Widget, graphene::Point)> {
        let (x, y) = event.position()?;
        let native = self.overlay.native()?;
        let (offset_x, offset_y) = native.surface_transform();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "surface positions are far within f32's range"
        )]
        let point = graphene::Point::new((x - offset_x) as f32, (y - offset_y) as f32);
        let point = native.compute_point(&self.overlay, &point)?;
        let picked = self.overlay.pick(
            f64::from(point.x()),
            f64::from(point.y()),
            gtk4::PickFlags::DEFAULT,
        )?;
        Some((picked, point))
    }
}

/// Where a panel opens: beside a widget, or at a point within it, on a preferred side.
#[derive(Clone)]
pub(crate) struct PanelAnchor {
    widget: glib::WeakRef<gtk4::Widget>,
    /// A point within the widget the panel opens beside, in place of the whole widget.
    point: Option<(f64, f64)>,
    /// Where the panel starts along its side, within the widget, such as a pointer's x.
    along: Option<f64>,
    side: PanelSide,
    /// The button that opened the panel and toggles it, so a press there only closes it.
    opener: Option<glib::WeakRef<gtk4::Widget>>,
}

impl PanelAnchor {
    /// Beside the whole of `widget`, on `side`.
    pub(crate) fn beside(widget: &impl IsA<gtk4::Widget>, side: PanelSide) -> Self {
        Self {
            widget: widget.upcast_ref::<gtk4::Widget>().downgrade(),
            point: None,
            along: None,
            side,
            opener: None,
        }
    }

    /// Beside the point `(x, y)` within `widget`, on `side`.
    pub(crate) fn at_point(
        widget: &impl IsA<gtk4::Widget>,
        x: f64,
        y: f64,
        side: PanelSide,
    ) -> Self {
        Self {
            point: Some((x, y)),
            ..Self::beside(widget, side)
        }
    }

    /// Starts the panel at `along` within the widget along its side, such as below a tab at the
    /// pointer's x.
    pub(crate) const fn starting_at(mut self, along: f64) -> Self {
        self.along = Some(along);
        self
    }

    /// Marks `opener` as the button that toggles the panel.
    pub(crate) fn toggled_by(mut self, opener: &impl IsA<gtk4::Widget>) -> Self {
        self.opener = Some(opener.upcast_ref::<gtk4::Widget>().downgrade());
        self
    }

    /// The anchor's rectangle and its start along the side, in `layer`.
    fn locate(&self, layer: &gtk4::Overlay) -> Option<(LayerRect, Option<f32>)> {
        let widget = self.widget.upgrade()?;
        let bounds = widget.compute_bounds(layer)?;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "widget positions are far within f32's range"
        )]
        let rect = match self.point {
            Some((x, y)) => LayerRect {
                x: bounds.x() + x as f32,
                y: bounds.y() + y as f32,
                width: 1.0,
                height: 1.0,
            },
            None => LayerRect {
                x: bounds.x(),
                y: bounds.y(),
                width: bounds.width(),
                height: bounds.height(),
            },
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "widget positions are far within f32's range"
        )]
        let along = self.along.map(|along| match self.side {
            PanelSide::Below | PanelSide::Above => bounds.x() + along as f32,
            PanelSide::Right | PanelSide::Left => bounds.y() + along as f32,
        });
        Some((rect, along))
    }
}

/// A panel on a window's overlay layer: a glass card holding a fixed header, a body that scrolls
/// once the card gets less room than it asks for, and a fixed footer. Clones share it.
#[derive(Clone)]
pub(crate) struct OverlayPanel {
    shared: Rc<PanelShared>,
}

struct PanelShared {
    layer: Weak<LayerShared>,
    card: gtk4::Box,
    header: gtk4::Box,
    body: gtk4::Box,
    footer: gtk4::Box,
    motion: Motion,
    anchor: RefCell<Option<PanelAnchor>>,
    /// The buttons the keyboard moves between, in order.
    items: RefCell<Vec<gtk4::Button>>,
    /// The item the keyboard starts on, in place of the first.
    preferred: RefCell<Option<gtk4::Button>>,
    placed: Cell<Option<LayerRect>>,
    closed: RefCell<Option<Rc<dyn Fn()>>>,
}

impl OverlayPanel {
    /// A closed panel on `layer`, its card carrying `classes` after the panel's own.
    pub(crate) fn new(layer: &OverlayLayer, classes: &[&str]) -> Self {
        let header = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["panel-header"])
            .build();
        let body = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["panel-body"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .overlay_scrolling(false)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .vexpand(true)
            .css_classes(["panel-scroller"])
            .child(&body)
            .build();
        let footer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["panel-footer"])
            .build();
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Start)
            .focusable(true)
            .overflow(gtk4::Overflow::Hidden)
            .css_classes(["overlay-panel"])
            .build();
        for class in classes {
            card.add_css_class(class);
        }
        card.append(&header);
        card.append(&scroller);
        card.append(&footer);
        let motion = Motion::rising(&card);
        layer.shared.overlay.add_overlay(motion.widget());
        let shared = Rc::new(PanelShared {
            layer: Rc::downgrade(&layer.shared),
            card,
            header,
            body,
            footer,
            motion,
            anchor: RefCell::default(),
            items: RefCell::default(),
            preferred: RefCell::default(),
            placed: Cell::new(None),
            closed: RefCell::default(),
        });
        let mut panels = layer.shared.panels.borrow_mut();
        panels.retain(|panel| panel.strong_count() > 0);
        panels.push(Rc::downgrade(&shared));
        drop(panels);
        shared.card.add_controller(item_keys(&shared));
        Self { shared }
    }

    /// A handle that does not keep the panel, for the panel's own widgets' callbacks.
    pub(crate) fn downgrade(&self) -> WeakOverlayPanel {
        WeakOverlayPanel(Rc::downgrade(&self.shared))
    }

    /// The card, for an owner's styling.
    pub(crate) fn widget(&self) -> &gtk4::Box {
        &self.shared.card
    }

    /// Runs `closed` each time the panel closes.
    pub(crate) fn connect_closed(&self, closed: impl Fn() + 'static) {
        self.shared.closed.replace(Some(Rc::new(closed)));
    }

    pub(crate) fn is_open(&self) -> bool {
        self.shared
            .layer
            .upgrade()
            .and_then(|layer| layer.shown.borrow().clone())
            .is_some_and(|shown| Rc::ptr_eq(&shown, &self.shared))
    }

    /// Removes the header, body, and footer, and forgets the items, so the owner can fill the
    /// panel again.
    pub(crate) fn clear(&self) {
        for part in [&self.shared.header, &self.shared.body, &self.shared.footer] {
            while let Some(child) = part.first_child() {
                part.remove(&child);
            }
        }
        self.shared.items.borrow_mut().clear();
        self.shared.preferred.replace(None);
    }

    /// Forgets the items, so the owner can add them again after replacing their widgets.
    pub(crate) fn clear_items(&self) {
        self.shared.items.borrow_mut().clear();
    }

    /// Adds `widget` to the fixed header.
    pub(crate) fn append_header(&self, widget: &impl IsA<gtk4::Widget>) {
        self.shared.header.append(widget);
    }

    /// Adds `widget` to the body, which scrolls.
    pub(crate) fn append(&self, widget: &impl IsA<gtk4::Widget>) {
        self.shared.body.append(widget);
    }

    /// Adds `widget` to the fixed footer.
    pub(crate) fn append_footer(&self, widget: &impl IsA<gtk4::Widget>) {
        self.shared.footer.append(widget);
    }

    /// Lets the keyboard reach `button`, an item somewhere in the panel, after the items before
    /// it; hovering it moves the keyboard there too.
    pub(crate) fn add_item(&self, button: &gtk4::Button) {
        button.add_css_class("panel-item");
        let hover = gtk4::EventControllerMotion::new();
        hover.connect_enter(|hover, _, _| {
            if let Some(widget) = hover.widget()
                && widget.is_sensitive()
            {
                widget.grab_focus();
            }
        });
        button.add_controller(hover);
        self.shared.items.borrow_mut().push(button.clone());
    }

    /// Adds `button` to the body as an item.
    pub(crate) fn append_item(&self, button: &gtk4::Button) {
        self.append(button);
        self.add_item(button);
    }

    /// Moves the keyboard to `button`, an item, or starts it there when the panel next opens.
    pub(crate) fn focus_item(&self, button: &gtk4::Button) {
        if self.is_open() {
            button.grab_focus();
        } else {
            self.shared.preferred.replace(Some(button.clone()));
        }
    }

    /// Shows the panel at `anchor`, closing any other panel the layer shows, and moves the
    /// keyboard to its first item, or to the card without items.
    pub(crate) fn open(&self, anchor: PanelAnchor) {
        if let Some(layer) = self.shared.layer.upgrade() {
            layer.show(&self.shared, anchor);
        }
    }

    /// Closes the panel, returning the keyboard to where it was before it opened.
    pub(crate) fn close(&self) {
        if let Some(layer) = self.shared.layer.upgrade() {
            layer.hide(&self.shared, FocusReturn::Restore);
        }
    }
}

/// A panel that may be gone.
#[derive(Clone)]
pub(crate) struct WeakOverlayPanel(Weak<PanelShared>);

impl WeakOverlayPanel {
    /// Closes the panel, unless it is gone.
    pub(crate) fn close(&self) {
        if let Some(shared) = self.0.upgrade() {
            OverlayPanel { shared }.close();
        }
    }
}

impl Drop for PanelShared {
    fn drop(&mut self) {
        if let Some(layer) = self.layer.upgrade() {
            layer.overlay.remove_overlay(self.motion.widget());
        }
    }
}

impl PanelShared {
    fn contains(&self, widget: &gtk4::Widget) -> bool {
        widget == self.card.upcast_ref::<gtk4::Widget>() || widget.is_ancestor(&self.card)
    }

    fn holds_focus(&self) -> bool {
        self.card
            .root()
            .and_then(|root| root.focus())
            .is_none_or(|focus| self.contains(&focus))
    }

    fn opener(&self) -> Option<gtk4::Widget> {
        let anchor = self.anchor.borrow();
        anchor.as_ref()?.opener.as_ref()?.upgrade()
    }

    /// Where the panel goes in `layer`, or `None` once its anchor left the window.
    fn place(&self, layer: &gtk4::Overlay) -> Option<LayerRect> {
        let anchor = self.anchor.borrow();
        let anchor = anchor.as_ref()?;
        let Some((anchor_rect, along)) = anchor.locate(layer) else {
            return self.placed.get();
        };
        // The overlay allocates the bin the card moves in, which GTK expects measured first.
        let bin = self.motion.widget();
        let (width_min, width, _, _) = bin.measure(gtk4::Orientation::Horizontal, -1);
        #[expect(clippy::cast_precision_loss, reason = "widget sizes are small")]
        let (layer_width, layer_height) = (layer.width() as f32, layer.height() as f32);
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the width lies within the window's"
        )]
        let measured_width = (layer_width - 2.0 * placement::EDGE_MARGIN_PX).max(0.0) as i32;
        let measured_width = width.min(measured_width).max(width_min);
        let (height_min, height, _, _) = bin.measure(gtk4::Orientation::Vertical, measured_width);
        #[expect(clippy::cast_precision_loss, reason = "widget sizes are small")]
        let size = PanelSize {
            width_min: width_min as f32,
            width: width as f32,
            height_min: height_min as f32,
            height: height as f32,
        };
        Some(place_panel(PanelRequest {
            layer: (layer_width, layer_height),
            anchor: anchor_rect,
            side: anchor.side,
            along,
            size,
        }))
    }

    /// Moves the keyboard into the panel: to its preferred item, its first, or the card.
    fn take_keyboard(&self) {
        let preferred = self.preferred.take().filter(acts);
        let first = || self.items.borrow().iter().find(|item| acts(item)).cloned();
        let taken = preferred
            .or_else(first)
            .is_some_and(|item| item.grab_focus());
        if !taken {
            self.card.grab_focus();
        }
    }

    /// Moves the keyboard by `step` among the items.
    fn step(&self, step: ItemStep) {
        let items = self.items.borrow();
        let acting: Vec<bool> = items.iter().map(acts).collect();
        let focus = self.card.root().and_then(|root| root.focus());
        let current = focus.and_then(|focus| {
            items.iter().position(|item| {
                &focus == item.upcast_ref::<gtk4::Widget>() || focus.is_ancestor(item)
            })
        });
        if let Some(next) = step_item(&acting, current, step) {
            items[next].grab_focus();
        }
    }

    /// Runs the owner's `closed` once the current signal returns, since it may rebuild what the
    /// signal came from.
    fn report_closed(&self) {
        if let Some(closed) = self.closed.borrow().clone() {
            motion::after_signal(move || closed());
        }
    }
}

/// Whether the keyboard can reach `item`.
fn acts(item: &gtk4::Button) -> bool {
    item.is_sensitive() && item.is_visible() && item.can_focus()
}

/// The panel's keys, ahead of its items: Esc closes it, and the arrows, Tab, Home, and End move
/// between items.
fn item_keys(panel: &Rc<PanelShared>) -> gtk4::EventControllerKey {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let panel = Rc::downgrade(panel);
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        let Some(panel) = panel.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if holds_chord_modifier(modifiers) {
            return glib::Propagation::Proceed;
        }
        let step = match main_key(key) {
            gdk::Key::Escape => {
                if let Some(layer) = panel.layer.upgrade() {
                    layer.hide(&panel, FocusReturn::Restore);
                }
                return glib::Propagation::Stop;
            }
            gdk::Key::Up | gdk::Key::ISO_Left_Tab => ItemStep::Previous,
            gdk::Key::Tab if modifiers.contains(gdk::ModifierType::SHIFT_MASK) => {
                ItemStep::Previous
            }
            gdk::Key::Down | gdk::Key::Tab => ItemStep::Next,
            gdk::Key::Home => ItemStep::First,
            gdk::Key::End => ItemStep::Last,
            _ => return glib::Propagation::Proceed,
        };
        panel.step(step);
        glib::Propagation::Stop
    });
    keys
}

/// Selectable text in a panel, such as a header, a detail, or a figure, which ellipsizes past
/// `width_chars_max` characters.
pub(crate) fn panel_text(text: &str, class: &str, width_chars_max: i32) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .selectable(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(width_chars_max)
        .css_classes([class])
        .build()
}
