//! The glass strip over the bottom of the terminal where the Appearance panel's shaders are
//! chosen, after the MUX-0387 Filmstrip pick: a tab per role with its count, the open role's
//! cards with each shader's picture and name, and the highlighted card's title and description.
//! A click on a card previews and keeps it, and a click on a tab shows its role; the panel keeps
//! the keyboard, whose keys the hint names.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk4::{glib, prelude::*};
use mimux_gui::appearance_panel::{
    AppearanceCommand, ShaderStripView, StripCard, StripCardView, StripTabView,
};
use mimux_models::ghostty::ShaderPath;

use super::CommandSender;
use crate::{
    motion::Motion,
    shader_pictures::ShaderPictures,
    stage_card_glass::{StageCard, StageCardGlass},
    widget_parts::set_class,
};

/// Between the strip and the stage's edges.
const STRIP_MARGIN_PX: i32 = 16;
/// A card's picture, in logical pixels.
const CARD_PICTURE_WIDTH_PX: i32 = 176;
const CARD_PICTURE_HEIGHT_PX: i32 = 100;
const KEY_HINT: &str = "←/→ browse · ↑/↓ role · Enter keeps · Esc closes";

pub(crate) struct ShaderStrip {
    this: Weak<Self>,
    root: gtk4::Box,
    motion: Motion,
    glass: StageCardGlass,
    tabs: gtk4::Box,
    cards: gtk4::Box,
    scroller: gtk4::ScrolledWindow,
    description: gtk4::Label,
    notice: gtk4::Label,
    send: RefCell<Option<CommandSender>>,
    pictures: RefCell<Option<Rc<ShaderPictures>>>,
    /// What the strip drew, so a draw rebuilds only what changed.
    drawn_tabs: RefCell<Vec<StripTabView>>,
    drawn_cards: RefCell<Vec<CardWidget>>,
    /// The role whose cards the strip drew.
    drawn_role: RefCell<Option<mimux_models::ghostty::shader_catalog::ShaderRole>>,
    /// The card the strip last scrolled to.
    revealed: RefCell<Option<StripCard>>,
}

struct CardWidget {
    view: StripCardView,
    root: gtk4::Button,
    picture: gtk4::Picture,
}

impl ShaderStrip {
    pub(crate) fn new() -> Rc<Self> {
        let tabs = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .css_classes(["shader-strip-tabs"])
            .build();
        let hint = gtk4::Label::builder()
            .label(KEY_HINT)
            .hexpand(true)
            .xalign(1.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["shader-strip-hint"])
            .build();
        let header = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .build();
        header.append(&tabs);
        header.append(&hint);
        let cards = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["shader-strip-cards"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .propagate_natural_height(true)
            .child(&cards)
            .build();
        let notice = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["shader-strip-notice"])
            .build();
        let description = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .lines(2)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["shader-strip-description"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .halign(gtk4::Align::Fill)
            .valign(gtk4::Align::End)
            .margin_start(STRIP_MARGIN_PX)
            .margin_end(STRIP_MARGIN_PX)
            .margin_bottom(STRIP_MARGIN_PX)
            .css_classes(["shader-strip"])
            .build();
        root.append(&header);
        root.append(&notice);
        root.append(&scroller);
        root.append(&description);
        let motion = Motion::rising(&root);
        let glass = StageCardGlass::new(StageCard::ShaderStrip, motion.widget(), &root);
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            root,
            motion,
            glass,
            tabs,
            cards,
            scroller,
            description,
            notice,
            send: RefCell::default(),
            pictures: RefCell::default(),
            drawn_tabs: RefCell::default(),
            drawn_cards: RefCell::default(),
            drawn_role: RefCell::default(),
            revealed: RefCell::default(),
        })
    }

    /// The strip within the bin its motion moves it in, for an overlay of the stage.
    pub(crate) fn widget(&self) -> &crate::motion::MotionBin {
        self.motion.widget()
    }

    /// The glass beneath the strip.
    pub(crate) const fn glass(&self) -> &StageCardGlass {
        &self.glass
    }

    pub(crate) fn is_open(&self) -> bool {
        self.motion.is_open()
    }

    /// Keeps the strip clear of a column `width` logical pixels wide over the stage's start
    /// edge, such as the Agents column, so it lies over the terminal alone.
    pub(crate) fn set_start_inset(&self, width: u32) {
        let inset = i32::try_from(width).unwrap_or(i32::MAX);
        self.root
            .set_margin_start(STRIP_MARGIN_PX.saturating_add(inset));
    }

    /// Sends the strip's clicks to the panel through `send` and shows pictures from `pictures`.
    pub(super) fn connect(&self, send: &CommandSender, pictures: Option<Rc<ShaderPictures>>) {
        self.send.replace(Some(Rc::clone(send)));
        if let Some(pictures) = &pictures {
            pictures.connect_changed(pictures_shown(self.this.clone()));
        }
        self.pictures.replace(pictures);
    }

    /// Shows `view`, or closes the strip for `None`.
    pub(super) fn show(&self, view: Option<&ShaderStripView>) {
        let Some(view) = view else {
            if self.motion.is_open() {
                self.motion.close();
                self.glass.close();
            }
            self.revealed.replace(None);
            return;
        };
        if !self.motion.is_open() {
            self.motion.open();
            self.glass.open();
        }
        self.show_tabs(view);
        self.notice
            .set_visible(view.notice.is_some() || view.loading);
        self.notice
            .set_label(view.notice.as_deref().unwrap_or(if view.loading {
                "Reading the shader catalog…"
            } else {
                ""
            }));
        self.show_cards(view);
        match &view.highlighted {
            Some(highlighted) => self.description.set_markup(&format!(
                "<b>{}</b>  {}",
                glib::markup_escape_text(&highlighted.title),
                glib::markup_escape_text(&highlighted.description)
            )),
            None => self.description.set_label(""),
        }
    }

    fn show_tabs(&self, view: &ShaderStripView) {
        if *self.drawn_tabs.borrow() != view.tabs {
            while let Some(child) = self.tabs.first_child() {
                self.tabs.remove(&child);
            }
            for tab in &view.tabs {
                let content = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Horizontal)
                    .spacing(5)
                    .build();
                content.append(&gtk4::Label::new(Some(tab.title)));
                content.append(
                    &gtk4::Label::builder()
                        .label(tab.count.to_string())
                        .css_classes(["shader-strip-count"])
                        .build(),
                );
                let button = gtk4::Button::builder()
                    .child(&content)
                    .focus_on_click(false)
                    .can_focus(false)
                    .css_classes(["flat", "shader-strip-tab"])
                    .build();
                button.connect_clicked(sending(
                    self.send.borrow().clone(),
                    AppearanceCommand::ShowStripRole(tab.role),
                ));
                self.tabs.append(&button);
            }
            self.drawn_tabs.replace(view.tabs.clone());
        }
        let mut tab = self.tabs.first_child();
        for view_tab in &view.tabs {
            let Some(widget) = tab else {
                break;
            };
            set_class(&widget, "current", view_tab.role == view.role);
            tab = widget.next_sibling();
        }
    }

    fn show_cards(&self, view: &ShaderStripView) {
        let same_cards = *self.drawn_role.borrow() == Some(view.role)
            && self
                .drawn_cards
                .borrow()
                .iter()
                .map(|card| (card.view.card, &card.view.title))
                .eq(view.cards.iter().map(|card| (card.card, &card.title)));
        if !same_cards {
            while let Some(child) = self.cards.first_child() {
                self.cards.remove(&child);
            }
            let cards: Vec<CardWidget> = view.cards.iter().map(|card| self.card(card)).collect();
            for card in &cards {
                self.cards.append(&card.root);
            }
            self.drawn_cards.replace(cards);
            self.drawn_role.replace(Some(view.role));
            self.scroller.hadjustment().set_value(0.0);
            self.revealed.replace(None);
        }
        let mut highlighted = None;
        for (card, card_view) in self.drawn_cards.borrow_mut().iter_mut().zip(&view.cards) {
            set_class(&card.root, "kept", card_view.kept);
            set_class(&card.root, "highlighted", card_view.highlighted);
            if card_view.highlighted {
                highlighted = Some((card_view.card, card.root.clone()));
            }
            card.view = card_view.clone();
        }
        self.show_pictures();
        if let Some((card, widget)) = highlighted
            && *self.revealed.borrow() != Some(card)
        {
            self.revealed.replace(Some(card));
            reveal_later(&self.scroller, &widget);
        }
    }

    fn card(&self, view: &StripCardView) -> CardWidget {
        let (frame, picture) = sized_picture(
            CARD_PICTURE_WIDTH_PX,
            CARD_PICTURE_HEIGHT_PX,
            "shader-strip-picture",
        );
        if view.path.is_none() {
            frame.add_overlay(
                &gtk4::Image::builder()
                    .icon_name("action-unavailable-symbolic")
                    .css_classes(["shader-strip-none"])
                    .build(),
            );
        }
        frame.add_overlay(
            &gtk4::Image::builder()
                .icon_name("object-select-symbolic")
                .halign(gtk4::Align::Start)
                .valign(gtk4::Align::Start)
                .css_classes(["shader-strip-kept"])
                .build(),
        );
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        content.append(&frame);
        content.append(
            &gtk4::Label::builder()
                .label(&view.title)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(1)
                .css_classes(["shader-strip-title"])
                .build(),
        );
        let root = gtk4::Button::builder()
            .child(&content)
            .focus_on_click(false)
            .can_focus(false)
            .tooltip_text(&view.title)
            .css_classes(["flat", "shader-strip-card"])
            .build();
        root.connect_clicked(sending(
            self.send.borrow().clone(),
            AppearanceCommand::ChooseShader(view.card),
        ));
        CardWidget {
            view: view.clone(),
            root,
            picture,
        }
    }

    /// Shows each card's picture once it is ready, asking for those not yet.
    fn show_pictures(&self) {
        let Some(pictures) = self.pictures.borrow().clone() else {
            return;
        };
        for card in self.drawn_cards.borrow().iter() {
            let Some(path) = card.view.path.as_ref() else {
                continue;
            };
            let texture = pictures.picture(path);
            set_class(&card.picture, "waiting", texture.is_none());
            if card.picture.paintable().is_none() || texture.is_some() {
                card.picture.set_paintable(texture.as_ref());
            }
        }
    }
}

/// Sends `command` through `send` on each click, once the panel connected the strip.
fn sending(send: Option<CommandSender>, command: AppearanceCommand) -> impl Fn(&gtk4::Button) {
    move |_| {
        if let Some(send) = &send {
            send(command.clone());
        }
    }
}

/// Shows the strip's pictures again as they arrive.
fn pictures_shown(strip: Weak<ShaderStrip>) -> impl Fn() {
    move || {
        if let Some(strip) = strip.upgrade() {
            strip.show_pictures();
        }
    }
}

/// A picture exactly `width` by `height` logical pixels that covers that box with its paintable,
/// within an overlay whose box sets its size: a picture's own size would follow its paintable's.
pub(super) fn sized_picture(
    width: i32,
    height: i32,
    class: &str,
) -> (gtk4::Overlay, gtk4::Picture) {
    let picture = gtk4::Picture::builder()
        .content_fit(gtk4::ContentFit::Cover)
        .can_shrink(true)
        .css_classes([class])
        .build();
    let frame = gtk4::Overlay::builder()
        .child(
            &gtk4::Box::builder()
                .width_request(width)
                .height_request(height)
                .build(),
        )
        .overflow(gtk4::Overflow::Hidden)
        .css_classes([class])
        .build();
    frame.add_overlay(&picture);
    (frame, picture)
}

/// The picture of the role row's shader at `path`, or none while it is not ready.
pub(super) fn role_picture(
    pictures: Option<&Rc<ShaderPictures>>,
    path: &ShaderPath,
) -> Option<gtk4::gdk::Texture> {
    pictures?.picture(path)
}

/// Scrolls `scroller` horizontally to show `widget` once it has its place.
fn reveal_later(scroller: &gtk4::ScrolledWindow, widget: &gtk4::Button) {
    let scroller = scroller.downgrade();
    let widget = widget.downgrade();
    glib::idle_add_local_once(move || {
        let (Some(scroller), Some(widget)) = (scroller.upgrade(), widget.upgrade()) else {
            return;
        };
        let Some(child) = scroller.child() else {
            return;
        };
        let Some(bounds) = widget.compute_bounds(&child) else {
            return;
        };
        let adjustment = scroller.hadjustment();
        let (start, end) = (
            f64::from(bounds.x()),
            f64::from(bounds.x() + bounds.width()),
        );
        let (shown_start, page) = (adjustment.value(), adjustment.page_size());
        if start < shown_start {
            adjustment.set_value(start);
        } else if end > shown_start + page {
            adjustment.set_value(end - page);
        }
    });
}
