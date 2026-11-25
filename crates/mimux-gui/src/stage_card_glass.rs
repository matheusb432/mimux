//! The glass beneath a card over a window's stage, the session palette's or the task picker's,
//! after the overlay layer's panels: while only the terminal lies beneath the card, the window
//! blurs the terminal's custom shader picture there and the card draws its tint for glass;
//! elsewhere the card stays opaque. The glass fades in and out with the card and follows it each
//! time the stage lays it out.
//!
//! The card's scrim is one of the stage's overlays, so what lies beneath the card is whatever the
//! stage shows below that scrim: the terminal, or a sidebar, file viewer, or status card over it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk4::prelude::*;

use crate::{
    glass_look,
    motion::{self, CLOSE_DURATION, FadeDriver, FrameTime, OPEN_DURATION},
    overlay_layer::{GLASS_BACKED_CLASS, LayerRect},
    widget_parts::set_class,
};

/// The cards' `border-radius` in the stylesheet, which the glass beneath them follows.
pub(crate) const CARD_CORNER_RADIUS_PX: f32 = 16.0;

/// Which card over the stage the glass lies beneath; each blurs in its own pane, so one fading
/// out while the other fades in keeps both.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StageCard {
    Palette,
    TaskPicker,
    CatalogEditor,
    /// The Appearance panel's shader strip over the bottom of the terminal.
    ShaderStrip,
}

/// Where the card stands and how strongly the glass beneath it shows, as it fades in and out with
/// the card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardBackdrop {
    /// In the stage's coordinates.
    pub(crate) rect: LayerRect,
    pub(crate) strength: f32,
}

/// Hears where the card stands, or `None` once it shows no glass, and answers whether the window
/// blurs what lies beneath it.
type CardBackdropFollower = Rc<dyn Fn(&StageCardGlass, Option<CardBackdrop>) -> bool>;

/// The glass beneath one card; clones share it.
#[derive(Clone)]
pub(crate) struct StageCardGlass {
    shared: Rc<CardGlassShared>,
}

struct CardGlassShared {
    card_kind: StageCard,
    /// The card's scrim, one of the stage's overlays, which holds the card.
    layer: gtk4::Widget,
    card: gtk4::Widget,
    follower: RefCell<Option<CardBackdropFollower>>,
    fade: FadeDriver,
    queued: Cell<bool>,
}

impl StageCardGlass {
    /// The glass beneath `card`, which lies within `layer`, its scrim.
    pub(crate) fn new(
        card_kind: StageCard,
        layer: &impl IsA<gtk4::Widget>,
        card: &impl IsA<gtk4::Widget>,
    ) -> Self {
        Self {
            shared: Rc::new(CardGlassShared {
                card_kind,
                layer: layer.clone().upcast(),
                card: card.clone().upcast(),
                follower: RefCell::default(),
                fade: FadeDriver::hidden(),
                queued: Cell::new(false),
            }),
        }
    }

    pub(crate) fn card_kind(&self) -> StageCard {
        self.shared.card_kind
    }

    /// The stage holding the card's scrim, once it does.
    pub(crate) fn stage(&self) -> Option<gtk4::Overlay> {
        self.shared.layer.parent().and_downcast()
    }

    /// Tells `follow` where the card stands whenever `stage`, which holds the card's scrim, lays
    /// it out, or its glass fades.
    pub(crate) fn follow_backdrop(
        &self,
        stage: &gtk4::Overlay,
        follow: impl Fn(&Self, Option<CardBackdrop>) -> bool + 'static,
    ) {
        self.shared.follower.replace(Some(Rc::new(follow)));
        let shared = Rc::downgrade(&self.shared);
        // The stage places the scrim as it lays out the card within it, so the card's place is
        // read once that allocation ends.
        stage.connect_get_child_position(move |_, child| {
            if let Some(shared) = shared.upgrade()
                && child == &shared.layer
            {
                shared.queue_backdrop();
            }
            None
        });
    }

    /// Asks the follower again, as when what lies beneath the card changed.
    pub(crate) fn refresh(&self) {
        self.shared.queue_backdrop();
    }

    /// Fades the glass in with the card.
    pub(crate) fn open(&self) {
        self.shared.fade_glass(1.0, OPEN_DURATION);
    }

    /// Fades the glass out with the card.
    pub(crate) fn close(&self) {
        self.shared.fade_glass(0.0, CLOSE_DURATION);
    }

    /// Whether `widget` lies beneath the whole of `rect`, the card's place in the stage, with
    /// nothing else the stage shows below the card's scrim between them; sampled as
    /// [`glass_look::beneath_samples`] says.
    pub(crate) fn lies_beneath(&self, rect: LayerRect, widget: &impl IsA<gtk4::Widget>) -> bool {
        let Some(stage) = self.stage() else {
            return false;
        };
        let widget = widget.upcast_ref::<gtk4::Widget>();
        // The stage's main child comes first and its overlays follow in the order they show,
        // so what lies beneath the scrim are its earlier siblings, the nearest on top.
        let beneath: Vec<gtk4::Widget> =
            std::iter::successors(self.shared.layer.prev_sibling(), |child| {
                child.prev_sibling()
            })
            .collect();
        glass_look::beneath_samples(rect, CARD_CORNER_RADIUS_PX)
            .iter()
            .all(|sample| {
                let picked = beneath.iter().find_map(|child| {
                    let point = stage.compute_point(child, sample)?;
                    child.pick(
                        f64::from(point.x()),
                        f64::from(point.y()),
                        gtk4::PickFlags::DEFAULT,
                    )
                });
                picked.is_some_and(|picked| &picked == widget || picked.is_ancestor(widget))
            })
    }
}

impl CardGlassShared {
    fn stage(&self) -> Option<gtk4::Widget> {
        self.layer.parent()
    }

    /// Fades the glass to `strength` over `duration`, telling the follower at each frame.
    fn fade_glass(self: &Rc<Self>, strength: f32, duration: Duration) {
        let Some(stage) = self.stage() else {
            self.fade.settle(strength);
            self.queue_backdrop();
            return;
        };
        let shared = Rc::downgrade(self);
        let animated = self.fade.fade(&stage, strength, duration, move |now| {
            if let Some(shared) = shared.upgrade() {
                shared.tell_backdrop(now);
            }
        });
        if !animated {
            self.queue_backdrop();
        }
    }

    /// Tells the follower once the current signal returns, since the card may be
    /// mid-allocation.
    fn queue_backdrop(self: &Rc<Self>) {
        if self.queued.replace(true) {
            return;
        }
        let shared = Rc::downgrade(self);
        motion::after_signal(move || {
            if let Some(shared) = shared.upgrade() {
                shared.queued.set(false);
                let now = shared
                    .stage()
                    .map_or(FrameTime::SETTLED, |stage| FrameTime::now(&stage));
                shared.tell_backdrop(now);
            }
        });
    }

    fn tell_backdrop(self: &Rc<Self>, now: FrameTime) {
        let Some(follow) = self.follower.borrow().clone() else {
            return;
        };
        let strength = self.fade.strength_at(now);
        // A card the stage has not laid out yet has no place; its layout tells again.
        let placed = self.layer.is_visible() && self.card.width() > 0;
        let backdrop = self
            .stage()
            .filter(|_| strength > 0.0 && placed)
            .and_then(|stage| self.card.compute_bounds(&stage))
            .map(|bounds| CardBackdrop {
                rect: LayerRect {
                    x: bounds.x(),
                    y: bounds.y(),
                    width: bounds.width(),
                    height: bounds.height(),
                },
                strength,
            });
        let glass = follow(
            &StageCardGlass {
                shared: Rc::clone(self),
            },
            backdrop,
        );
        // A card without a backdrop has faded out or is not laid out yet, so it shows nothing
        // that its class would change; keeping the class spares restyling the card's widgets
        // as each fade starts and ends.
        if backdrop.is_some() {
            set_class(&self.card, GLASS_BACKED_CLASS, glass);
        }
    }
}
