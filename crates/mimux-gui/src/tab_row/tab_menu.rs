//! The menu a right click on a tab opens: it draws the [`TabMenuView`] the window derives for the
//! tab as it opens, and again as Kill asks to confirm, and hands the window the command an item
//! carries. Its header and the agents' headings can be selected; each agent's items sit in their
//! own group.

use std::{cell::Cell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::window_shell::{
    tab_menu::{
        KillStep, TabMenuAction, TabMenuAgentSection, TabMenuCommand, TabMenuItem, TabMenuItemKind,
        TabMenuView,
    },
    tabs::NativeTabId,
};

use crate::{
    context_menu::{ContextMenu, menu_item, menu_section},
    harness_icon::harness_icon,
    overlay_layer::{OverlayLayer, PanelAnchor, PanelSide, panel_text},
};

const SECTION_HARNESS_PX: i32 = 12;
const HEADER_WIDTH_CHARS_MAX: i32 = 30;

/// Derives a tab's menu, with its Kill item at a step; none once the row no longer shows the tab.
pub(crate) type TabMenuSource = Rc<dyn Fn(NativeTabId, KillStep) -> Option<TabMenuView>>;
/// Runs an item's command on the tab whose menu it is.
pub(crate) type TabMenuHandler = Rc<dyn Fn(NativeTabId, TabMenuCommand)>;

/// How the tab row reaches the window for its menus.
#[derive(Clone)]
pub(crate) struct TabMenuHooks {
    pub(crate) source: TabMenuSource,
    pub(crate) handler: TabMenuHandler,
}

pub(super) struct TabMenu {
    menu: ContextMenu,
    /// The side of a tab the menu opens on, toward the terminal.
    side: PanelSide,
    hooks: TabMenuHooks,
    /// The tab whose menu shows.
    opened: Cell<Option<NativeTabId>>,
}

impl TabMenu {
    /// A menu on `layer` that opens on `side` of a tab, starting at the pointer.
    pub(super) fn new(layer: &OverlayLayer, side: PanelSide, hooks: TabMenuHooks) -> Rc<Self> {
        let menu = ContextMenu::new(layer, &["tab-menu"]);
        Rc::new(Self {
            menu,
            side,
            hooks,
            opened: Cell::new(None),
        })
    }

    /// Opens tab `id`'s menu beside `tab`, its widget, starting at `x` within it.
    pub(super) fn open(self: &Rc<Self>, id: NativeTabId, tab: &gtk4::Widget, x: f64) {
        let Some(view) = (self.hooks.source)(id, KillStep::Offered) else {
            return;
        };
        self.opened.set(Some(id));
        self.draw(&view);
        self.menu
            .open(PanelAnchor::beside(tab, self.side).starting_at(x));
    }

    /// Closes the menu once its tab is no longer among `shown`.
    pub(super) fn follow(&self, shown: impl IntoIterator<Item = NativeTabId>) {
        if let Some(opened) = self.opened.get()
            && !shown.into_iter().any(|id| id == opened)
        {
            self.menu.close();
            self.opened.set(None);
        }
    }

    fn draw(self: &Rc<Self>, view: &TabMenuView) {
        self.menu.clear();
        self.menu.append_header(&header(view));
        for item in &view.items {
            let button = self.item(view.tab, item);
            self.menu.append_item(&button);
            if matches!(
                item.action,
                Some(TabMenuAction::Run(TabMenuCommand::Kill(_)))
            ) {
                button.add_css_class("confirm-kill");
                self.menu.panel().focus_item(&button);
            }
        }
        for section in &view.agents {
            let group = menu_section(&section_heading(section));
            for item in &section.items {
                let button = self.item(view.tab, item);
                group.append(&button);
                self.menu.add_item(&button);
            }
            self.menu.append(&group);
        }
    }

    fn item(self: &Rc<Self>, tab: NativeTabId, item: &TabMenuItem) -> gtk4::Button {
        let button = menu_item(icon_name(item.kind), &item.label, item.detail.as_deref());
        let Some(action) = item.action.clone() else {
            button.set_sensitive(false);
            button.set_tooltip_text(item.detail.as_deref());
            return button;
        };
        let menu = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.activate(tab, action.clone());
            }
        });
        button
    }

    fn activate(self: &Rc<Self>, tab: NativeTabId, action: TabMenuAction) {
        let command = match action {
            TabMenuAction::AskKill => {
                if let Some(view) = (self.hooks.source)(tab, KillStep::Confirming) {
                    self.draw(&view);
                }
                return;
            }
            TabMenuAction::Run(command) => command,
        };
        self.menu.close();
        self.opened.set(None);
        (self.hooks.handler)(tab, command);
    }
}

/// The session's name, with its program's title below it.
fn header(view: &TabMenuView) -> gtk4::Box {
    let header = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["menu-header"])
        .build();
    header.append(&panel_text(
        &view.title,
        "menu-title",
        HEADER_WIDTH_CHARS_MAX,
    ));
    if let Some(program) = &view.program {
        header.append(&panel_text(program, "menu-program", HEADER_WIDTH_CHARS_MAX));
    }
    header
}

/// An agent's maker mark and title.
fn section_heading(section: &TabMenuAgentSection) -> gtk4::Box {
    let heading = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(7)
        .css_classes(["menu-section-heading"])
        .build();
    heading.append(&harness_icon(section.harness, SECTION_HARNESS_PX));
    heading.append(&panel_text(
        &section.title,
        "menu-section-title",
        HEADER_WIDTH_CHARS_MAX,
    ));
    heading
}

const fn icon_name(kind: TabMenuItemKind) -> &'static str {
    match kind {
        TabMenuItemKind::Reopen | TabMenuItemKind::Retry => "view-refresh-symbolic",
        TabMenuItemKind::NewSession => "list-add-symbolic",
        TabMenuItemKind::EditProject => "document-edit-symbolic",
        TabMenuItemKind::Close => "window-close-symbolic",
        TabMenuItemKind::Kill => "process-stop-symbolic",
        TabMenuItemKind::ShowAgent => "sidebar-show-symbolic",
        TabMenuItemKind::Pin => "view-pin-symbolic",
    }
}
