//! The card over the stage that edits, creates, and deletes profiles and projects: the palette's
//! smoked glass with a header naming what it edits, a Look page that saves each choice at once, a
//! Details page that saves together, and a footer saying what happened and what is unsaved. What
//! it asks first covers the card.
//!
//! The widget draws a [`CatalogEditorView`] and forwards edits and clicks as
//! [`CatalogEditorCommand`]s; the window shell owns every decision, and the session window sends
//! the card's keys before its keybindings. The card keeps one size across its pages and states,
//! which only a shorter window shrinks: the icon grid gives way first, then the page scrolls.

mod choices;
mod confirmation;
mod extensions_row;
mod fields;
mod look_page;
mod profile_page;
mod project_page;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk4::{glib, graphene, pango, prelude::*};
use mimux_gui::{
    catalog_editor_keys::CatalogEditorKeyContext,
    window_shell::{
        catalog_editor::{
            CatalogEditorCommand, CatalogEditorPage, CatalogEditorTarget, CatalogEditorView,
            LookView,
        },
        palette::Notice,
    },
};
use mimux_models::rgb_color::RgbColor;

use self::{
    confirmation::ConfirmationPanel,
    look_page::LookPage,
    profile_page::{NewProfilePage, ProfilePage},
    project_page::ProjectPage,
};
use crate::{
    appearance_icon::AppearanceIconImage,
    overlay_layer::OverlayLayer,
    snapshot_area::{SnapshotArea, append_rounded_color, opaque_rgba},
    stage_card::{
        CARD_HINT_SPACING_PX, CardPlacement, HintFooter, StageCardLayer,
        body::{BodyChildren, CardBody},
    },
    stage_card_glass::{StageCard, StageCardGlass},
    widget_parts::set_class,
};

/// Receives what the user does in the card.
pub(crate) type CatalogEditorHandler = Rc<dyn Fn(CatalogEditorCommand)>;

/// How the card reaches its window.
#[derive(Clone)]
pub(crate) struct CatalogEditorHandlers {
    pub(crate) command: CatalogEditorHandler,
    /// Asks for the project's folder in a file dialog.
    pub(crate) choose_folder: Rc<dyn Fn()>,
}

const CARD_PLACEMENT: CardPlacement = CardPlacement {
    width_max_px: 680,
    margin_top_px: 16,
};
const BODY_HEIGHT_PX: i32 = 500;
/// The least room the body asks for; a window without it scrolls the card.
const BODY_HEIGHT_MIN_PX: i32 = 96;
const ICON_PX: i32 = 24;
const ICON_TILE_PX: i32 = 44;
const ICON_TILE_RADIUS_PX: f32 = 12.0;
/// How much of the look's color fills the tile behind its icon.
const ICON_TILE_TINT: f32 = 0.16;
const NOTICE_LINES: i32 = 2;

pub(crate) struct CatalogEditorOverlay {
    stage_card: StageCardLayer,
    header: Header,
    /// Holds the shown card's pages, or says why it has none.
    stack: gtk4::Stack,
    state: gtk4::Label,
    reload: gtk4::Button,
    status: gtk4::Label,
    undo: gtk4::Button,
    save: gtk4::Button,
    footer: HintFooter,
    content: gtk4::Box,
    confirmation: ConfirmationPanel,
    layer: OverlayLayer,
    handlers: CatalogEditorHandlers,
    shown: RefCell<Option<CatalogEditorView>>,
    pages: RefCell<Option<Pages>>,
    /// Where the keyboard was when a confirmation took it.
    focus_before_confirmation: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
}

/// The pages of a loaded card, rebuilt for each profile or project.
struct Pages {
    target: CatalogEditorTarget,
    /// Absent for a project or profile to create.
    look: Option<LookPage>,
    details: DetailsPage,
}

enum DetailsPage {
    Project(Box<ProjectPage>),
    Profile(Box<ProfilePage>),
    NewProfile(Box<NewProfilePage>),
}

struct Header {
    root: gtk4::Box,
    face: Face,
    heading: gtk4::Label,
    subtitle: gtk4::Label,
    spinner: gtk4::Spinner,
    pages: PageSwitch,
}

/// The edited look's icon on a tile tinted in its color.
struct Face {
    root: gtk4::Overlay,
    icon: AppearanceIconImage,
    plus: gtk4::Image,
    tile: SnapshotArea,
    tint: Rc<Cell<Option<RgbColor>>>,
}

struct PageSwitch {
    root: gtk4::Box,
    look: gtk4::ToggleButton,
    details: gtk4::ToggleButton,
}

impl CatalogEditorOverlay {
    /// A closed card whose choices open on `layer`.
    pub(crate) fn new(layer: &OverlayLayer, handlers: CatalogEditorHandlers) -> Rc<Self> {
        let header = Header::new(&handlers.command);
        let stack = gtk4::Stack::builder()
            .vhomogeneous(false)
            .hhomogeneous(false)
            .build();
        let state = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .justify(gtk4::Justification::Center)
            .css_classes(["palette-empty"])
            .build();
        let reload = fields::action_button("Try again", "quiet");
        reload.set_halign(gtk4::Align::Center);
        connect_command(&reload, &handlers.command, &CatalogEditorCommand::Reload);
        let state_page = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .vexpand(true)
            .build();
        state_page.append(&state);
        state_page.append(&reload);
        stack.add_named(&state_page, Some(STATE_PAGE));
        let nothing = gtk4::Box::builder().visible(false).build();
        let body = CardBody::new(
            BodyChildren {
                notice: nothing.clone().upcast(),
                rows: stack.clone().upcast(),
                empty: gtk4::Box::builder().visible(false).build().upcast(),
            },
            BODY_HEIGHT_PX,
        );
        let status = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .lines(NOTICE_LINES)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["catalog-status"])
            .build();
        let undo = fields::action_button("Undo", "quiet");
        connect_command(&undo, &handlers.command, &CatalogEditorCommand::UndoLook);
        let save = fields::action_button("Save", "primary");
        connect_command(&save, &handlers.command, &CatalogEditorCommand::Save);
        let actions = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["catalog-actions"])
            .build();
        actions.append(&status);
        actions.append(&undo);
        actions.append(&save);
        let footer = HintFooter::new("palette-footer", CARD_HINT_SPACING_PX);
        footer.widget().add_css_class("catalog-footer");
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        content.append(&header.root);
        content.append(&body);
        content.append(&actions);
        content.append(footer.widget());
        let confirmation = ConfirmationPanel::new(&handlers.command);
        let covered = gtk4::Overlay::builder()
            .child(&scrolled(&content))
            .hexpand(true)
            .overflow(gtk4::Overflow::Hidden)
            .css_classes(["catalog-covered"])
            .build();
        covered.add_overlay(confirmation.widget());
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["palette", "catalog-editor"])
            .build();
        card.append(&covered);
        let overlay = Rc::new(Self {
            stage_card: StageCardLayer::new(card, StageCard::CatalogEditor, CARD_PLACEMENT),
            header,
            stack,
            state,
            reload,
            status,
            undo,
            save,
            footer,
            content,
            confirmation,
            layer: layer.clone(),
            handlers,
            shown: RefCell::default(),
            pages: RefCell::default(),
            focus_before_confirmation: RefCell::default(),
        });
        let dismissed = Rc::downgrade(&overlay);
        overlay.stage_card.dismiss_on_press_outside(move || {
            if let Some(overlay) = dismissed.upgrade() {
                overlay.dismiss_later();
            }
        });
        overlay
    }

    pub(crate) const fn widget(&self) -> &gtk4::Overlay {
        self.stage_card.widget()
    }

    /// The glass beneath the card.
    pub(crate) const fn glass(&self) -> &StageCardGlass {
        self.stage_card.glass()
    }

    pub(crate) fn is_open(&self) -> bool {
        self.shown.borrow().is_some()
    }

    /// What the card's keys depend on; `None` while it is closed.
    pub(crate) fn key_context(&self) -> Option<CatalogEditorKeyContext> {
        let page = self.shown.borrow().as_ref()?.page;
        let pages = self.pages.borrow();
        let look = pages.as_ref().and_then(|pages| pages.look.as_ref());
        Some(CatalogEditorKeyContext {
            page,
            confirming: self.confirmation.is_open(),
            searching: look.is_some_and(LookPage::searching),
            text_edited: look.is_some_and(LookPage::text_edited),
        })
    }

    /// Whether the keyboard is within the card, where keys it leaves reach a control.
    pub(crate) fn holds_keyboard(&self) -> bool {
        self.focused()
            .is_some_and(|focus| focus.is_ancestor(self.stage_card.card()))
    }

    /// Empties the icon search and returns the keyboard to its field.
    pub(crate) fn clear_search(&self) {
        if let Some(look) = self
            .pages
            .borrow()
            .as_ref()
            .and_then(|pages| pages.look.as_ref())
        {
            look.clear_search();
            look.focus();
        }
    }

    /// Searches the icons for `text`, as typing it does.
    pub(crate) fn search(&self, text: &str) {
        if let Some(look) = self
            .pages
            .borrow()
            .as_ref()
            .and_then(|pages| pages.look.as_ref())
        {
            look.search(text);
        }
    }

    /// Gives the keyboard to the card unless one of its controls holds it.
    pub(crate) fn focus(&self) {
        if self.confirmation.is_open() {
            self.confirmation.focus();
        } else if !self.holds_keyboard() {
            self.focus_page();
        }
    }

    /// Gives the keyboard to the project's folder field, as once a dialog chose it.
    pub(crate) fn focus_directory(&self) {
        if let Some(Pages {
            details: DetailsPage::Project(page),
            ..
        }) = &*self.pages.borrow()
        {
            page.focus_directory();
        }
    }

    /// Moves the keyboard to the next or previous control, from the last on to the first.
    pub(crate) fn move_focus(&self, forward: bool) {
        let direction = if forward {
            gtk4::DirectionType::TabForward
        } else {
            gtk4::DirectionType::TabBackward
        };
        let scope = if self.confirmation.is_open() {
            self.confirmation.scope()
        } else {
            &self.content
        };
        let Some(window) = scope.root().and_downcast::<gtk4::Window>() else {
            return;
        };
        if !scope.child_focus(direction) {
            let last = self.focused();
            gtk4::prelude::GtkWindowExt::set_focus(&window, gtk4::Widget::NONE);
            // Each container looks for the next control from the one that last held the keyboard.
            let containers = std::iter::successors(last, gtk4::Widget::parent);
            for container in containers.take_while(|container| container != scope) {
                container.set_focus_child(gtk4::Widget::NONE);
            }
            scope.set_focus_child(gtk4::Widget::NONE);
            scope.child_focus(direction);
        }
        window.set_focus_visible(true);
    }

    /// Shows `view`, dimming the content behind it when a terminal shows there; `None` hides the
    /// card. Returns whether the card just closed, so the caller can give the keyboard back to the
    /// terminal.
    pub(crate) fn show(&self, view: Option<&CatalogEditorView>, terminal_behind: bool) -> bool {
        let Some(view) = view else {
            let closing = self.shown.replace(None).is_some();
            if closing {
                self.stage_card.close();
                self.confirmation.show(None);
                self.content.set_sensitive(true);
                self.focus_before_confirmation.take();
            }
            return closing;
        };
        let opening = self.stage_card.open(terminal_behind);
        let previous = self.shown.replace(Some(view.clone()));
        if previous.as_ref() == Some(view) && !opening {
            return false;
        }
        let built = self.build_pages(view, opening);
        self.header.show(view);
        self.show_body(view);
        self.show_actions(view);
        self.footer.show(&view.hints);
        if built
            && let Some(look) = self
                .pages
                .borrow()
                .as_ref()
                .and_then(|pages| pages.look.as_ref())
        {
            look.reset();
        }
        let page_changed = previous
            .as_ref()
            .is_none_or(|previous| previous.page != view.page);
        if self.confirmation.show(view.confirmation.as_ref()) {
            self.follow_confirmation();
        } else if (opening || built || page_changed) && !self.confirmation.is_open() {
            self.focus_page();
        }
        false
    }

    /// Builds the pages of a newly loaded profile or project; returns whether it did.
    fn build_pages(&self, view: &CatalogEditorView, opening: bool) -> bool {
        let current = self
            .pages
            .borrow()
            .as_ref()
            .is_some_and(|pages| pages.target == view.target && !opening);
        if current && is_loaded(view) {
            return false;
        }
        if self.pages.take().is_some() {
            self.stack.set_visible_child_name(STATE_PAGE);
            for page in [LOOK_PAGE, DETAILS_PAGE]
                .into_iter()
                .filter_map(|name| self.stack.child_by_name(name))
            {
                self.stack.remove(&page);
            }
        }
        let Some(pages) = Pages::new(view, &self.layer, &self.handlers) else {
            return false;
        };
        if let Some(look) = &pages.look {
            self.stack
                .add_named(&page_scroller(look.widget()), Some(LOOK_PAGE));
        }
        self.stack
            .add_named(&page_scroller(pages.details.widget()), Some(DETAILS_PAGE));
        self.pages.replace(Some(pages));
        true
    }

    fn show_body(&self, view: &CatalogEditorView) {
        let failure = view.load_failure.as_deref();
        self.state.set_label(&failure.map_or_else(
            || "Loading…".to_owned(),
            |failure| format!("It could not be read: {failure}"),
        ));
        self.reload.set_visible(failure.is_some());
        let pages = self.pages.borrow();
        let Some(pages) = &*pages else {
            self.stack.set_visible_child_name(STATE_PAGE);
            return;
        };
        pages.show(view);
        self.stack.set_visible_child_name(match view.page {
            CatalogEditorPage::Look if pages.look.is_some() => LOOK_PAGE,
            CatalogEditorPage::Look | CatalogEditorPage::Details => DETAILS_PAGE,
        });
    }

    fn show_actions(&self, view: &CatalogEditorView) {
        let (text, class) = match &view.notice {
            Some(Notice::Failure(text)) => (text.clone(), Some("failure")),
            Some(Notice::Success(text)) => (text.clone(), Some("success")),
            Some(Notice::Hint(text)) => (text.clone(), Some("hint")),
            None if view.unsaved.is_empty() => (String::new(), None),
            None => (
                format!("Unsaved: {}", view.unsaved.join(", ")),
                Some("unsaved"),
            ),
        };
        for kind in STATUS_CLASSES {
            set_class(&self.status, kind, class == Some(kind));
        }
        self.status.set_label(&text);
        self.status
            .set_tooltip_text(Some(text.as_str()).filter(|text| !text.is_empty()));
        let loaded = is_loaded(view);
        let look = view
            .look
            .as_ref()
            .filter(|_| view.page == CatalogEditorPage::Look);
        let can_undo = look.is_some_and(|look| look.can_undo);
        if self.undo.has_focus() && !can_undo {
            self.focus_page();
        }
        self.undo.set_sensitive(can_undo);
        self.undo.set_visible(look.is_some());
        self.save.set_visible(loaded && look.is_none());
        self.save.set_label(match view.target {
            CatalogEditorTarget::NewProject => "Create project",
            CatalogEditorTarget::NewProfile => "Create profile",
            CatalogEditorTarget::Project(_) | CatalogEditorTarget::Profile(_) => "Save",
        });
        set_class(
            &self.save,
            "waiting",
            view.unsaved.is_empty() && view.look.is_some(),
        );
    }

    /// Hands the keyboard to a confirmation that opened, or back to the control it came from.
    fn follow_confirmation(&self) {
        if self.confirmation.is_open() {
            let before = self.focused().map(|focus| focus.downgrade());
            self.focus_before_confirmation.replace(before);
            self.content.set_sensitive(false);
            self.confirmation.focus();
            return;
        }
        self.content.set_sensitive(true);
        let before = self
            .focus_before_confirmation
            .take()
            .and_then(|before| before.upgrade());
        if !before.is_some_and(|before| before.is_mapped() && before.grab_focus()) {
            self.focus_page();
        }
    }

    fn focus_page(&self) {
        let page = self.shown.borrow().as_ref().map(|view| view.page);
        let pages = self.pages.borrow();
        match (&*pages, page) {
            (Some(pages), Some(page)) => pages.focus(page),
            _ if self.reload.is_visible() => {
                self.reload.grab_focus();
            }
            _ => {
                self.header.close_button().grab_focus();
            }
        }
    }

    fn focused(&self) -> Option<gtk4::Widget> {
        gtk4::prelude::RootExt::focus(&self.stage_card.widget().root()?)
    }

    /// Dismisses the card once the press that asked for it is over.
    fn dismiss_later(&self) {
        let handler = Rc::clone(&self.handlers.command);
        glib::idle_add_local_once(move || handler(CatalogEditorCommand::Dismiss));
    }
}

const STATE_PAGE: &str = "state";
const LOOK_PAGE: &str = "look";
const DETAILS_PAGE: &str = "details";
/// The classes that color the footer's line by what it says.
const STATUS_CLASSES: [&str; 4] = ["failure", "success", "hint", "unsaved"];

impl Pages {
    /// The pages of what `view` shows; none until it loads.
    fn new(
        view: &CatalogEditorView,
        layer: &OverlayLayer,
        handlers: &CatalogEditorHandlers,
    ) -> Option<Self> {
        let details = if let Some(project) = &view.project {
            DetailsPage::Project(Box::new(ProjectPage::new(project, layer, handlers)))
        } else if view.profile.is_some() {
            DetailsPage::Profile(Box::new(ProfilePage::new(layer, handlers)))
        } else if view.new_profile.is_some() {
            DetailsPage::NewProfile(Box::new(NewProfilePage::new(handlers)))
        } else {
            return None;
        };
        Some(Self {
            target: view.target.clone(),
            look: view
                .look
                .as_ref()
                .map(|look| LookPage::new(&look.choices, layer, &handlers.command)),
            details,
        })
    }

    fn show(&self, view: &CatalogEditorView) {
        if let (Some(page), Some(look)) = (&self.look, &view.look) {
            page.show(look);
        }
        match &self.details {
            DetailsPage::Project(page) => {
                if let Some(details) = &view.project {
                    page.show(details);
                }
            }
            DetailsPage::Profile(page) => {
                if let Some(details) = &view.profile {
                    page.show(details);
                }
            }
            DetailsPage::NewProfile(page) => {
                if let Some(details) = &view.new_profile {
                    page.show(details);
                }
            }
        }
    }

    fn focus(&self, page: CatalogEditorPage) {
        match (&self.look, page, &self.details) {
            (Some(look), CatalogEditorPage::Look, _) => look.focus(),
            (_, _, DetailsPage::Project(page)) => page.focus(),
            (_, _, DetailsPage::Profile(page)) => page.focus(),
            (_, _, DetailsPage::NewProfile(page)) => page.focus(),
        }
    }
}

impl DetailsPage {
    fn widget(&self) -> &gtk4::Box {
        match self {
            Self::Project(page) => page.widget(),
            Self::Profile(page) => page.widget(),
            Self::NewProfile(page) => page.widget(),
        }
    }
}

impl Header {
    fn new(handler: &CatalogEditorHandler) -> Self {
        let face = Face::new();
        let heading = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["catalog-title"])
            .build();
        let subtitle = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["catalog-subtitle"])
            .build();
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .build();
        text.append(&heading);
        text.append(&subtitle);
        let spinner = gtk4::Spinner::builder()
            .valign(gtk4::Align::Center)
            .visible(false)
            .build();
        let pages = PageSwitch::new(handler);
        let close = gtk4::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close")
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "circular", "palette-row-button"])
            .build();
        connect_command(&close, handler, &CatalogEditorCommand::Dismiss);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["catalog-header"])
            .build();
        root.append(&face.root);
        root.append(&text);
        root.append(&spinner);
        root.append(&pages.root);
        root.append(&close);
        Self {
            root,
            face,
            heading,
            subtitle,
            spinner,
            pages,
        }
    }

    fn close_button(&self) -> gtk4::Widget {
        self.root
            .last_child()
            .unwrap_or_else(|| self.root.clone().upcast())
    }

    fn show(&self, view: &CatalogEditorView) {
        self.heading.set_label(&view.title);
        self.subtitle.set_label(&match &view.target {
            CatalogEditorTarget::Project(_) if view.look.is_none() => "Project".to_owned(),
            CatalogEditorTarget::Project(id) => format!("Project {id}"),
            CatalogEditorTarget::Profile(_) => "Profile".to_owned(),
            CatalogEditorTarget::NewProject => "A folder Mimux opens terminals in".to_owned(),
            CatalogEditorTarget::NewProfile => "A group of projects".to_owned(),
        });
        self.face.show(view);
        let busy = view.pending || view.look.as_ref().is_some_and(|look| look.saving);
        self.spinner.set_visible(busy);
        self.spinner.set_spinning(busy);
        self.pages.show(view);
    }
}

impl Face {
    fn new() -> Self {
        let tint: Rc<Cell<Option<RgbColor>>> = Rc::default();
        let tinted = Rc::clone(&tint);
        let tile = SnapshotArea::new(ICON_TILE_PX, ICON_TILE_PX, move |snapshot, size, _| {
            let mut fill = tinted.get().map_or(gtk4::gdk::RGBA::WHITE, opaque_rgba);
            fill.set_alpha(if tinted.get().is_some() {
                ICON_TILE_TINT
            } else {
                ICON_TILE_TINT / 2.0
            });
            append_rounded_color(
                snapshot,
                graphene::Rect::new(0.0, 0.0, size.width(), size.height()),
                ICON_TILE_RADIUS_PX,
                &fill,
            );
        });
        let icon = AppearanceIconImage::new(ICON_PX);
        icon.widget().set_halign(gtk4::Align::Center);
        let plus = gtk4::Image::builder()
            .icon_name("list-add-symbolic")
            .pixel_size(ICON_PX)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .build();
        let root = gtk4::Overlay::builder()
            .child(&tile)
            .valign(gtk4::Align::Center)
            .build();
        root.add_overlay(icon.widget());
        root.add_overlay(&plus);
        Self {
            root,
            icon,
            plus,
            tile,
            tint,
        }
    }

    fn show(&self, view: &CatalogEditorView) {
        self.icon.widget().set_visible(view.look.is_some());
        self.plus.set_visible(matches!(
            view.target,
            CatalogEditorTarget::NewProject | CatalogEditorTarget::NewProfile
        ));
        if let Some(LookView { icon, color, .. }) = &view.look {
            self.icon.show_project(icon, *color);
        }
        self.tint
            .set(view.look.as_ref().map(|look| RgbColor::from(look.color)));
        self.tile.queue_draw();
    }
}

impl PageSwitch {
    fn new(handler: &CatalogEditorHandler) -> Self {
        let look = gtk4::ToggleButton::builder()
            .label("Look")
            .tooltip_text("Ctrl+1")
            .css_classes(["catalog-page-button"])
            .build();
        let details = gtk4::ToggleButton::builder()
            .label("Details")
            .tooltip_text("Ctrl+2")
            .group(&look)
            .css_classes(["catalog-page-button"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .valign(gtk4::Align::Center)
            .css_classes(["catalog-page-switch"])
            .build();
        for (button, page) in [
            (&look, CatalogEditorPage::Look),
            (&details, CatalogEditorPage::Details),
        ] {
            root.append(button);
            connect_command(button, handler, &CatalogEditorCommand::ShowPage(page));
        }
        Self {
            root,
            look,
            details,
        }
    }

    fn show(&self, view: &CatalogEditorView) {
        self.root.set_visible(view.look.is_some());
        match view.page {
            CatalogEditorPage::Look => self.look.set_active(true),
            CatalogEditorPage::Details => self.details.set_active(true),
        }
    }
}

const fn is_loaded(view: &CatalogEditorView) -> bool {
    view.project.is_some() || view.profile.is_some() || view.new_profile.is_some()
}

fn connect_command(
    button: &impl IsA<gtk4::Button>,
    handler: &CatalogEditorHandler,
    command: &CatalogEditorCommand,
) {
    let handler = Rc::clone(handler);
    let command = command.clone();
    button.connect_clicked(move |_| handler(command.clone()));
}

/// `content`, which a window shorter than its least height scrolls.
fn scrolled(content: &gtk4::Box) -> gtk4::ScrolledWindow {
    gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .child(content)
        .build()
}

/// A page the body scrolls once it has too little room, sideways too on a narrow card.
fn page_scroller(page: &gtk4::Box) -> gtk4::ScrolledWindow {
    gtk4::ScrolledWindow::builder()
        .min_content_height(BODY_HEIGHT_MIN_PX)
        .child(page)
        .build()
}

#[cfg(test)]
mod tests;
