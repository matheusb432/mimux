//! A card that opens beside one of its anchors once the pointer rests on it, and stays open while
//! the pointer is on that anchor or the card, as the Agents sidebar's answers do after the
//! MUX-0330 Callout pick.
//!
//! The card is a widget in a layer of the window, never a popup surface. A popup's place is the
//! compositor's to choose, and it may slide the popup over its anchor, under the pointer; the
//! pointer then crosses between two surfaces, whose crossing events arrive in either order. Here
//! the card's place is computed beside its anchor and never covers it, and what lies under the
//! pointer is picked afresh from the layer whenever the pointer moves, the anchors move, or a delay
//! ends. A card opens only once the pointer rests on an anchor and closes only once it rests
//! elsewhere, so nothing but the pointer's own motion can close and reopen it.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, glib, prelude::*};

use crate::motion::Motion;

/// How long the pointer rests on an anchor before the card opens, so passing over it opens
/// nothing.
const OPEN_DELAY: Duration = Duration::from_millis(120);
/// How long the card stays after the pointer leaves its anchor and the card, enough to cross the
/// gap between them.
const CLOSE_DELAY: Duration = Duration::from_millis(250);
/// Between the anchor's end edge and the card.
const GAP_PX: i32 = 10;
/// Between the card and the layer's edges.
const EDGE_MARGIN_PX: i32 = 8;
/// Marks the anchor the card shows beside, so it keeps its hover look while the pointer is on the
/// card.
const ANCHOR_CLASS: &str = "hover-card-anchor";

pub(crate) struct HoverCard<A> {
    layer: gtk4::Overlay,
    width_max_px: i32,
    pointer: gtk4::EventControllerMotion,
    offers: RefCell<Vec<Offer<A>>>,
    intent: RefCell<HoverIntent<A>>,
    /// Where the pointer is in the layer, while it is in the window.
    position: Cell<Option<(f64, f64)>>,
    /// The anchor the card shows beside, kept while the card fades out.
    shown: RefCell<Option<Offer<A>>>,
    /// The card of the current opening, kept while it fades out.
    surface: RefCell<Option<CardSurface>>,
    /// The card's last place, which it keeps while its anchor leaves the window during a fade.
    placed: Cell<Option<gdk::Rectangle>>,
    delay: Cell<Option<glib::SourceId>>,
}

/// A widget that opens the card while the pointer rests on it, and what the card shows for it.
#[derive(Clone)]
struct Offer<A> {
    key: A,
    anchor: gtk4::Widget,
    fill: Rc<dyn Fn(&gtk4::Box)>,
}

impl<A: Clone + Eq + 'static> HoverCard<A> {
    /// A card at most `width_max_px` wide in `layer`, which holds every anchor it opens beside;
    /// anchors join with [`Self::offer`].
    pub(crate) fn new(layer: &gtk4::Overlay, width_max_px: i32) -> Rc<Self> {
        let pointer = gtk4::EventControllerMotion::new();
        // Sees the pointer before any widget under it can, wherever it is in the layer.
        pointer.set_propagation_phase(gtk4::PropagationPhase::Capture);
        layer.add_controller(pointer.clone());
        let hover_card = Rc::new(Self {
            layer: layer.clone(),
            width_max_px,
            pointer,
            offers: RefCell::default(),
            intent: RefCell::new(HoverIntent::Closed),
            position: Cell::default(),
            shown: RefCell::default(),
            surface: RefCell::default(),
            placed: Cell::default(),
            delay: Cell::default(),
        });
        hover_card.connect();
        hover_card
    }

    fn connect(self: &Rc<Self>) {
        let card = Rc::downgrade(self);
        self.pointer
            .connect_enter(move |_, x, y| pointed(&card, Some((x, y))));
        let card = Rc::downgrade(self);
        self.pointer
            .connect_motion(move |_, x, y| pointed(&card, Some((x, y))));
        let card = Rc::downgrade(self);
        self.pointer.connect_leave(move |_| pointed(&card, None));
        let card = Rc::downgrade(self);
        self.layer.connect_get_child_position(move |_, child| {
            card.upgrade().and_then(|card| card.place(child))
        });
    }

    /// Lets resting on `anchor` open the card, which `fill` draws into the box it gets;
    /// offering `key` again keeps its first offer unless its anchor changed.
    pub(crate) fn offer(
        &self,
        key: A,
        anchor: &impl IsA<gtk4::Widget>,
        fill: impl Fn(&gtk4::Box) + 'static,
    ) {
        let anchor = anchor.upcast_ref::<gtk4::Widget>();
        let mut offers = self.offers.borrow_mut();
        let offer = Offer {
            key,
            anchor: anchor.clone(),
            fill: Rc::new(fill),
        };
        match offers.iter_mut().find(|offered| offered.key == offer.key) {
            Some(offered) if offered.anchor == *anchor => {}
            Some(offered) => *offered = offer,
            None => offers.push(offer),
        }
    }

    /// Stops `key`'s anchor from opening the card, closing it when it shows beside that anchor.
    pub(crate) fn withdraw(self: &Rc<Self>, key: &A) {
        self.offers.borrow_mut().retain(|offer| offer.key != *key);
        self.follow(HoverEvent::Withdrawn(key.clone()));
    }

    /// Draws the card again when it shows beside `key`'s anchor.
    pub(crate) fn redraw(&self, key: &A) {
        let shown = self.shown.borrow().clone();
        let content = self
            .surface
            .borrow()
            .as_ref()
            .filter(|surface| surface.motion.is_open())
            .map(|surface| surface.content.clone());
        if let (Some(offer), Some(content)) = (shown.filter(|offer| offer.key == *key), content) {
            refill(&content, &offer);
        }
    }

    pub(crate) fn close_now(self: &Rc<Self>) {
        self.follow(HoverEvent::CloseNow);
    }

    /// Picks what lies under the pointer again, and moves the card along with its anchor, after
    /// the anchors moved under a still pointer, as when they reorder or scroll.
    pub(crate) fn repick(self: &Rc<Self>) {
        if self.shown_card().is_some() {
            self.layer.queue_allocate();
        }
        self.follow(HoverEvent::Pointed(self.target()));
    }

    /// The card while it shows, opening, open, or fading out.
    fn shown_card(&self) -> Option<gtk4::Box> {
        self.surface
            .borrow()
            .as_ref()
            .map(|surface| surface.card.clone())
            .filter(WidgetExt::is_visible)
    }

    /// What lies under the pointer, picked from the layer as GTK picks the pointer's target.
    fn target(&self) -> PointerTarget<A> {
        let Some((x, y)) = self.position.get() else {
            return PointerTarget::Elsewhere;
        };
        let Some(picked) = self.layer.pick(x, y, gtk4::PickFlags::DEFAULT) else {
            return PointerTarget::Elsewhere;
        };
        let card = self.shown_card();
        let offers = self.offers.borrow();
        for widget in std::iter::successors(Some(picked), gtk4::Widget::parent) {
            if card.as_ref().is_some_and(|card| widget == *card) {
                return PointerTarget::Card;
            }
            if let Some(offer) = offers.iter().find(|offer| offer.anchor == widget) {
                return PointerTarget::Anchor(offer.key.clone());
            }
            if widget == self.layer {
                break;
            }
        }
        PointerTarget::Elsewhere
    }

    fn follow(self: &Rc<Self>, event: HoverEvent<A>) {
        // Released before the steps run, since showing the card draws it and may land here again.
        let steps = {
            let mut intent = self.intent.borrow_mut();
            let (next, steps) = intent.clone().follow(event);
            *intent = next;
            steps
        };
        match steps.delay {
            Some(DelayStep::Start(delay)) => self.wait(delay),
            Some(DelayStep::Cancel) => cancel(&self.delay),
            None => {}
        }
        match steps.card {
            Some(CardStep::Show(key)) => self.show(&key),
            Some(CardStep::Hide) => self.hide(),
            None => {}
        }
    }

    fn wait(self: &Rc<Self>, delay: Duration) {
        cancel(&self.delay);
        let card = Rc::downgrade(self);
        self.delay
            .set(Some(glib::timeout_add_local_once(delay, move || {
                let Some(card) = card.upgrade() else {
                    return;
                };
                card.delay.set(None);
                card.follow(HoverEvent::Waited(card.target()));
            })));
    }

    /// Opens the card beside `key`'s anchor, or moves it there: a card still showing draws the
    /// anchor's text in place, and otherwise a new card holds it.
    fn show(&self, key: &A) {
        let offer = self
            .offers
            .borrow()
            .iter()
            .find(|offer| offer.key == *key)
            .cloned();
        let Some(offer) = offer else {
            return;
        };
        if let Some(previous) = self.shown.replace(Some(offer.clone())) {
            previous.anchor.remove_css_class(ANCHOR_CLASS);
        }
        offer.anchor.add_css_class(ANCHOR_CLASS);
        let showing = self
            .surface
            .borrow()
            .as_ref()
            .filter(|surface| surface.card.is_visible())
            .map(|surface| (surface.content.clone(), surface.motion.clone()));
        if let Some((content, motion)) = showing {
            refill(&content, &offer);
            self.layer.queue_allocate();
            motion.open();
            return;
        }
        let surface = CardSurface::new();
        (offer.fill)(&surface.content);
        surface.attach(&self.layer);
        self.placed.set(None);
        let motion = surface.motion.clone();
        self.surface.replace(Some(surface));
        motion.open();
    }

    fn hide(&self) {
        if let Some(offer) = self.shown.borrow().as_ref() {
            offer.anchor.remove_css_class(ANCHOR_CLASS);
        }
        let motion = self
            .surface
            .borrow()
            .as_ref()
            .map(|surface| surface.motion.clone());
        if let Some(motion) = motion {
            motion.close();
        }
    }

    /// The card's place in the layer, beside the anchor it shows for; other overlays keep theirs.
    fn place(&self, child: &gtk4::Widget) -> Option<gdk::Rectangle> {
        let card = self
            .surface
            .borrow()
            .as_ref()
            .map(|surface| surface.card.clone())
            .filter(|card| child == card)?;
        let bounds = self
            .shown
            .borrow()
            .as_ref()
            .and_then(|offer| offer.anchor.compute_bounds(&self.layer));
        let placed = bounds.map(|bounds| self.place_beside(&card, &bounds));
        let placed = placed.or_else(|| self.placed.get());
        self.placed.set(placed);
        placed
    }

    // Truncating to whole pixels is how GTK rounds widget positions.
    #[allow(clippy::cast_possible_truncation)]
    fn place_beside(&self, card: &gtk4::Box, anchor: &gtk4::graphene::Rect) -> gdk::Rectangle {
        let (width_min_px, ..) = card.measure(gtk4::Orientation::Horizontal, -1);
        let (x, width) = column_beside(
            (anchor.x() + anchor.width()).ceil() as i32,
            self.layer.width(),
            self.width_max_px.max(width_min_px),
            width_min_px,
        );
        let (height_min_px, height_natural_px, ..) =
            card.measure(gtk4::Orientation::Vertical, width);
        let (y, height) = row_beside(
            (anchor.y() + anchor.height() / 2.0) as i32,
            self.layer.height(),
            height_min_px,
            height_natural_px,
        );
        gdk::Rectangle::new(x, y, width, height)
    }
}

impl<A> Drop for HoverCard<A> {
    fn drop(&mut self) {
        cancel(&self.delay);
    }
}

/// The card of one opening, which leaves the layer once it fades out. Each opening draws a new
/// one: a hidden widget keeps whatever size GTK measured for it last, even after its content
/// changes, so a card refilled while hidden would open at the size of its old content.
struct CardSurface {
    card: gtk4::Box,
    content: gtk4::Box,
    motion: Motion,
}

impl CardSurface {
    fn new() -> Self {
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        // Scrolls a card taller than the window rather than letting it run off the layer.
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&content)
            .build();
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["hover-card"])
            .build();
        card.append(&scroller);
        let motion = Motion::rising(&card);
        Self {
            card,
            content,
            motion,
        }
    }

    /// Joins `layer` until the card hides at the end of its fade.
    fn attach(&self, layer: &gtk4::Overlay) {
        layer.add_overlay(&self.card);
        let layer = layer.downgrade();
        self.card.connect_visible_notify(move |card| {
            if !card.is_visible()
                && let Some(layer) = layer.upgrade()
                && card.parent().as_ref() == Some(layer.upcast_ref())
            {
                layer.remove_overlay(card);
            }
        });
    }
}

fn refill<A>(content: &gtk4::Box, offer: &Offer<A>) {
    while let Some(child) = content.first_child() {
        content.remove(&child);
    }
    (offer.fill)(content);
}

fn pointed<A: Clone + Eq + 'static>(card: &Weak<HoverCard<A>>, position: Option<(f64, f64)>) {
    if let Some(card) = card.upgrade() {
        card.position.set(position);
        card.follow(HoverEvent::Pointed(card.target()));
    }
}

fn cancel(delay: &Cell<Option<glib::SourceId>>) {
    if let Some(source) = delay.take() {
        source.remove();
    }
}

/// The card's left edge and width: `GAP_PX` past the anchor's end edge, and as wide as
/// `width_max_px` allows within the layer, but never narrower than `width_min_px`, even if the
/// layer then cuts it off, since moving it left would cover its anchor.
fn column_beside(
    anchor_end_px: i32,
    layer_width_px: i32,
    width_max_px: i32,
    width_min_px: i32,
) -> (i32, i32) {
    let x = anchor_end_px + GAP_PX;
    let room = layer_width_px - x - EDGE_MARGIN_PX;
    (x, room.min(width_max_px).max(width_min_px))
}

/// The card's top edge and height: centered on the anchor's middle, kept inside the layer, and
/// no taller than the layer allows unless its minimum is.
fn row_beside(
    anchor_middle_px: i32,
    layer_height_px: i32,
    height_min_px: i32,
    height_natural_px: i32,
) -> (i32, i32) {
    let room = layer_height_px - 2 * EDGE_MARGIN_PX;
    let height = height_natural_px.min(room).max(height_min_px);
    let top_max = (layer_height_px - EDGE_MARGIN_PX - height).max(EDGE_MARGIN_PX);
    let top = (anchor_middle_px - height / 2).clamp(EDGE_MARGIN_PX, top_max);
    (top, height)
}

/// What lies under the pointer.
#[derive(Clone, Debug, Eq, PartialEq)]
enum PointerTarget<A> {
    /// An anchor that offers the card.
    Anchor(A),
    Card,
    /// Anything else, or nothing while the pointer is outside the window.
    Elsewhere,
}

impl<A: Eq> PointerTarget<A> {
    /// Whether the pointer keeps open a card shown beside `anchor`.
    fn keeps(&self, anchor: &A) -> bool {
        match self {
            Self::Anchor(target) => target == anchor,
            Self::Card => true,
            Self::Elsewhere => false,
        }
    }
}

/// Whether the card is open and beside which anchor.
#[derive(Clone, Debug, Eq, PartialEq)]
enum HoverIntent<A> {
    Closed,
    /// The pointer rests on the anchor; the card opens beside it once the open delay ends.
    Opening(A),
    Open(A),
    /// Open beside the anchor while the pointer is elsewhere; once the close delay ends, the card
    /// closes, stays, or moves to the anchor the pointer then rests on.
    Leaving(A),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum HoverEvent<A> {
    /// The pointer moved, or what lies under it may have changed.
    Pointed(PointerTarget<A>),
    /// The delay the last step started ended, with what lies under the pointer now.
    Waited(PointerTarget<A>),
    /// The anchor stopped offering the card.
    Withdrawn(A),
    CloseNow,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct HoverSteps<A> {
    delay: Option<DelayStep>,
    card: Option<CardStep<A>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DelayStep {
    /// Starts the delay, replacing any running one.
    Start(Duration),
    Cancel,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum CardStep<A> {
    /// Opens the card beside the anchor, or moves it there.
    Show(A),
    Hide,
}

impl<A: Clone + Eq> HoverIntent<A> {
    /// The intent after `event`, and the steps that carry it out.
    fn follow(self, event: HoverEvent<A>) -> (Self, HoverSteps<A>) {
        let steps = |delay, card| HoverSteps { delay, card };
        let start = |delay| Some(DelayStep::Start(delay));
        let cancel = Some(DelayStep::Cancel);
        match (self, event) {
            (Self::Closed, HoverEvent::Pointed(PointerTarget::Anchor(anchor))) => {
                (Self::Opening(anchor), steps(start(OPEN_DELAY), None))
            }
            (
                Self::Opening(anchor),
                HoverEvent::Pointed(PointerTarget::Anchor(target))
                | HoverEvent::Waited(PointerTarget::Anchor(target)),
            ) if target != anchor => (Self::Opening(target), steps(start(OPEN_DELAY), None)),
            (Self::Opening(anchor), HoverEvent::Waited(PointerTarget::Anchor(_))) => (
                Self::Open(anchor.clone()),
                steps(None, Some(CardStep::Show(anchor))),
            ),
            (
                Self::Opening(_),
                HoverEvent::Pointed(PointerTarget::Card | PointerTarget::Elsewhere)
                | HoverEvent::Waited(PointerTarget::Card | PointerTarget::Elsewhere)
                | HoverEvent::CloseNow,
            ) => (Self::Closed, steps(cancel, None)),
            (Self::Opening(anchor), HoverEvent::Withdrawn(withdrawn)) if withdrawn == anchor => {
                (Self::Closed, steps(cancel, None))
            }
            (Self::Open(anchor), HoverEvent::Pointed(target)) if !target.keeps(&anchor) => {
                (Self::Leaving(anchor), steps(start(CLOSE_DELAY), None))
            }
            (Self::Leaving(anchor), HoverEvent::Pointed(target) | HoverEvent::Waited(target))
                if target.keeps(&anchor) =>
            {
                (Self::Open(anchor), steps(cancel, None))
            }
            (Self::Leaving(_), HoverEvent::Waited(PointerTarget::Anchor(target))) => (
                Self::Open(target.clone()),
                steps(None, Some(CardStep::Show(target))),
            ),
            (Self::Leaving(_), HoverEvent::Waited(_))
            | (Self::Open(_) | Self::Leaving(_), HoverEvent::CloseNow) => {
                (Self::Closed, steps(cancel, Some(CardStep::Hide)))
            }
            (Self::Open(anchor) | Self::Leaving(anchor), HoverEvent::Withdrawn(withdrawn))
                if withdrawn == anchor =>
            {
                (Self::Closed, steps(cancel, Some(CardStep::Hide)))
            }
            (intent, _) => (intent, steps(None, None)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Target = PointerTarget<u8>;

    /// Follows `events` from a closed card, returning the last intent and every card step taken.
    fn follow_all(events: &[HoverEvent<u8>]) -> (HoverIntent<u8>, Vec<CardStep<u8>>) {
        follow_from(HoverIntent::Closed, events)
    }

    fn follow_from(
        mut intent: HoverIntent<u8>,
        events: &[HoverEvent<u8>],
    ) -> (HoverIntent<u8>, Vec<CardStep<u8>>) {
        let mut cards = Vec::new();
        for event in events {
            let steps;
            (intent, steps) = intent.follow(event.clone());
            cards.extend(steps.card);
        }
        (intent, cards)
    }

    fn pointed(target: Target) -> HoverEvent<u8> {
        HoverEvent::Pointed(target)
    }

    fn waited(target: Target) -> HoverEvent<u8> {
        HoverEvent::Waited(target)
    }

    #[test]
    fn resting_on_an_anchor_opens_the_card_once_the_open_delay_ends() {
        let (intent, steps) = HoverIntent::Closed.follow(pointed(Target::Anchor(1)));
        assert_eq!(steps.delay, Some(DelayStep::Start(OPEN_DELAY)));
        let (intent, steps) = intent.follow(waited(Target::Anchor(1)));
        assert_eq!(intent, HoverIntent::Open(1));
        assert_eq!(steps.card, Some(CardStep::Show(1)));
    }

    #[test]
    fn passing_over_an_anchor_opens_nothing() {
        let (intent, cards) = follow_all(&[
            pointed(Target::Anchor(1)),
            pointed(Target::Elsewhere),
            waited(Target::Elsewhere),
        ]);
        assert_eq!(intent, HoverIntent::Closed);
        assert_eq!(cards, []);
    }

    #[test]
    fn an_open_delay_that_ends_off_its_anchor_opens_nothing() {
        let (intent, cards) = follow_all(&[pointed(Target::Anchor(1)), waited(Target::Elsewhere)]);
        assert_eq!(intent, HoverIntent::Closed);
        assert_eq!(cards, []);
    }

    #[test]
    fn a_still_pointer_on_the_anchor_or_card_never_closes_the_card() {
        let still = [Target::Anchor(1), Target::Card];
        for first in &still {
            for second in &still {
                let (intent, cards) = follow_from(
                    HoverIntent::Open(1),
                    &[
                        pointed(first.clone()),
                        pointed(second.clone()),
                        waited(first.clone()),
                        pointed(second.clone()),
                    ],
                );
                assert_eq!(intent, HoverIntent::Open(1), "{first:?} then {second:?}");
                assert_eq!(cards, [], "{first:?} then {second:?}");
            }
        }
    }

    #[test]
    fn crossing_the_gap_to_the_card_keeps_it_open() {
        let (intent, cards) = follow_from(
            HoverIntent::Open(1),
            &[pointed(Target::Elsewhere), pointed(Target::Card)],
        );
        assert_eq!(intent, HoverIntent::Open(1));
        assert_eq!(cards, []);
    }

    #[test]
    fn the_card_closes_once_the_pointer_stays_away_for_the_close_delay() {
        let (intent, steps) = HoverIntent::Open(1).follow(pointed(Target::Elsewhere));
        assert_eq!(steps.delay, Some(DelayStep::Start(CLOSE_DELAY)));
        let (intent, cards) = follow_from(
            intent,
            &[pointed(Target::Elsewhere), waited(Target::Elsewhere)],
        );
        assert_eq!(intent, HoverIntent::Closed);
        assert_eq!(cards, [CardStep::Hide]);
    }

    #[test]
    fn moving_away_does_not_extend_the_close_delay() {
        let (intent, steps) = HoverIntent::Leaving(1).follow(pointed(Target::Elsewhere));
        assert_eq!(intent, HoverIntent::Leaving(1));
        assert_eq!(steps.delay, None);
    }

    #[test]
    fn the_close_delay_decides_by_where_the_pointer_is_when_it_ends() {
        let (intent, cards) = follow_from(
            HoverIntent::Open(1),
            &[pointed(Target::Elsewhere), waited(Target::Card)],
        );
        assert_eq!(intent, HoverIntent::Open(1));
        assert_eq!(cards, []);
    }

    #[test]
    fn resting_on_another_anchor_moves_the_card_to_it() {
        let (intent, cards) = follow_from(
            HoverIntent::Open(1),
            &[pointed(Target::Anchor(2)), waited(Target::Anchor(2))],
        );
        assert_eq!(intent, HoverIntent::Open(2));
        assert_eq!(cards, [CardStep::Show(2)]);
    }

    #[test]
    fn withdrawing_the_shown_anchor_closes_the_card_and_it_waits_for_the_pointer_to_reopen() {
        let (intent, cards) = follow_from(HoverIntent::Open(1), &[HoverEvent::Withdrawn(1)]);
        assert_eq!(intent, HoverIntent::Closed);
        assert_eq!(cards, [CardStep::Hide]);
        let (intent, steps) = intent.follow(waited(Target::Anchor(1)));
        assert_eq!(intent, HoverIntent::Closed);
        assert_eq!(steps.card, None);
    }

    #[test]
    fn withdrawing_another_anchor_leaves_the_card_open() {
        let (intent, cards) = follow_from(HoverIntent::Open(1), &[HoverEvent::Withdrawn(2)]);
        assert_eq!(intent, HoverIntent::Open(1));
        assert_eq!(cards, []);
    }

    #[test]
    fn closing_now_hides_an_open_card_and_stops_an_opening_one() {
        let (intent, cards) = follow_from(HoverIntent::Leaving(1), &[HoverEvent::CloseNow]);
        assert_eq!((intent, cards), (HoverIntent::Closed, vec![CardStep::Hide]));
        let (intent, steps) = HoverIntent::Opening(1).follow(HoverEvent::CloseNow);
        assert_eq!(intent, HoverIntent::Closed);
        assert_eq!(steps.delay, Some(DelayStep::Cancel));
    }

    #[test]
    fn the_card_sits_past_its_anchor_as_wide_as_the_layer_allows() {
        assert_eq!(column_beside(300, 1600, 320, 200), (310, 320));
        assert_eq!(column_beside(300, 560, 320, 200), (310, 242));
    }

    #[test]
    fn a_layer_too_narrow_cuts_the_card_off_rather_than_covering_its_anchor() {
        let (x, width) = column_beside(300, 400, 320, 200);
        assert_eq!((x, width), (310, 200));
    }

    #[test]
    fn the_card_centers_on_its_anchor_inside_the_layer() {
        assert_eq!(row_beside(400, 900, 50, 200), (300, 200));
        assert_eq!(row_beside(30, 900, 50, 200), (EDGE_MARGIN_PX, 200));
        assert_eq!(
            row_beside(880, 900, 50, 200),
            (900 - EDGE_MARGIN_PX - 200, 200)
        );
    }

    #[test]
    fn a_card_taller_than_the_layer_shrinks_to_it_and_scrolls() {
        assert_eq!(
            row_beside(400, 500, 50, 900),
            (EDGE_MARGIN_PX, 500 - 2 * EDGE_MARGIN_PX)
        );
    }
}
