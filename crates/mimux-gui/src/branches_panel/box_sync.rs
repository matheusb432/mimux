//! A shared menu for cards and up-to-date chips. Opening it previews the local Git changes.

use std::{cell::RefCell, rc::Rc};

use gtk4::prelude::*;
use gtl_models::projects::catalogue::ProjectId;
use mimux_gui::window_shell::agents::BranchRowView;

use super::{BranchesPanelCommand, BranchesPanelHandler};
use crate::{
    context_menu::{ContextMenu, menu_item},
    overlay_layer::{OverlayLayer, PanelAnchor, PanelSide, panel_text},
};

const PREVIEW: &str = "With sync on, Mimux adds or updates a Git remote named after each box \
    with this checkout at the same path. It clears separate push URLs for these remotes and \
    fetches from them.\n\n\
    Mimux sets receive.denyCurrentBranch=updateInstead so pushes can update a clean checkout. \
    If the configured upstream box has the project, the local branch tracks its branch of the \
    same name.\n\n\
    When a clean branch is behind, Mimux copies missing Git LFS objects and fast-forwards with \
    git merge --ff-only. This can run post-merge hooks. Turning sync off leaves Git settings \
    in place.";

pub(super) struct BoxSyncMenu {
    menu: ContextMenu,
    handler: BranchesPanelHandler,
    opened: RefCell<Option<Preview>>,
}

#[derive(Clone)]
struct Preview {
    project: ProjectId,
    name: String,
    setting: Option<bool>,
    default_enabled: bool,
}

impl BoxSyncMenu {
    pub(super) fn new(layer: &OverlayLayer, handler: BranchesPanelHandler) -> Rc<Self> {
        Rc::new(Self {
            menu: ContextMenu::new(layer, &["box-sync-menu"]),
            handler,
            opened: RefCell::default(),
        })
    }

    pub(super) fn button(
        self: &Rc<Self>,
        row: &BranchRowView,
        chip: Option<&gtk4::Box>,
    ) -> gtk4::Button {
        let enabled = row.box_sync.unwrap_or(row.box_sync_default);
        let label = if row.box_sync_saving {
            "Saving…"
        } else if enabled {
            "Sync on"
        } else {
            "Sync off"
        };
        let button = gtk4::Button::new();
        button.set_valign(gtk4::Align::Center);
        button.set_sensitive(!row.box_sync_saving);
        button.add_css_class("branch-sync");
        if let Some(chip) = chip {
            let state = gtk4::Label::new(Some(label));
            state.add_css_class("branch-sync-state");
            chip.append(&state);
            button.set_child(Some(chip));
            button.add_css_class("branch-up-to-date-chip");
        } else {
            button.set_label(label);
        }
        if enabled {
            button.add_css_class("enabled");
        }
        let source = if row.box_sync.is_some() {
            "override on this box"
        } else {
            "server default"
        };
        let branch = row
            .branch
            .as_deref()
            .map_or_else(String::new, |branch| format!(" on {branch}"));
        let status = if row.up_to_date {
            " · Nothing uncommitted and level with its remotes"
        } else {
            ""
        };
        button.set_tooltip_text(Some(&format!(
            "{} ({}){branch}{status}\n{label} ({source}) · Review box sync settings",
            row.name, row.project
        )));
        let preview = Preview {
            project: row.project.clone(),
            name: row.name.clone(),
            setting: row.box_sync,
            default_enabled: row.box_sync_default,
        };
        let menu = Rc::clone(self);
        button.connect_clicked(move |button| menu.open(button, &preview));
        button
    }

    fn open(&self, button: &gtk4::Button, preview: &Preview) {
        self.menu.clear();
        self.opened.replace(Some(preview.clone()));
        let title = panel_text(
            &format!("Box sync for {} on this box", preview.name),
            "menu-title",
            44,
        );
        title.add_css_class("menu-header");
        self.menu.append_header(&title);
        let changes = gtk4::Label::builder()
            .label(PREVIEW)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .max_width_chars(48)
            .selectable(true)
            .xalign(0.0)
            .css_classes(["box-sync-preview"])
            .build();
        self.menu.append(&changes);
        let default = if preview.default_enabled {
            "Server default (on)"
        } else {
            "Server default (off)"
        };
        for (enabled, label) in [(None, default), (Some(true), "On"), (Some(false), "Off")] {
            self.append_choice(preview, enabled, label);
        }
        self.menu
            .open(PanelAnchor::beside(button, PanelSide::Left).toggled_by(button));
    }

    fn append_choice(&self, preview: &Preview, enabled: Option<bool>, label: &str) {
        let item = menu_item("object-select-symbolic", label, None);
        item.add_css_class("choice-item");
        let menu = self.menu.panel().downgrade();
        if enabled == preview.setting {
            item.add_css_class("chosen");
            self.menu.panel().focus_item(&item);
            item.connect_clicked(move |_| menu.close());
        } else {
            let project = preview.project.clone();
            let handler = self.handler.clone();
            item.connect_clicked(move |_| {
                menu.close();
                handler(BranchesPanelCommand::UpdateBoxSync {
                    project: project.clone(),
                    enabled,
                });
            });
        }
        self.menu.append_item(&item);
    }

    /// Unrelated branch updates can rebuild the rows while someone reads the preview.
    pub(super) fn follow(&self, rows: &[BranchRowView]) {
        if self.menu.panel().is_open()
            && let Some(preview) = self.opened.borrow().as_ref()
            && !rows.iter().any(|row| {
                row.project == preview.project
                    && row.name == preview.name
                    && row.box_sync == preview.setting
                    && row.box_sync_default == preview.default_enabled
                    && !row.box_sync_saving
            })
        {
            self.menu.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_gui::window_shell::agents::{BranchPush, BranchesView};

    use super::*;
    use crate::branches_panel::BranchesPanel;

    fn label_in(root: &gtk4::Widget, text: &str) -> Option<gtk4::Label> {
        if let Some(label) = root.downcast_ref::<gtk4::Label>()
            && label.label() == text
        {
            return Some(label.clone());
        }
        std::iter::successors(root.first_child(), gtk4::Widget::next_sibling)
            .find_map(|child| label_in(&child, text))
    }

    #[test]
    #[ignore = "requires GTK on a private display"]
    fn both_chips_and_cards_preview_sync_before_enabling_or_restoring_an_on_default() {
        gtk4::init().unwrap();
        let layer = OverlayLayer::new();
        let commands = Rc::new(RefCell::new(Vec::new()));
        let recorded = Rc::clone(&commands);
        let panel = BranchesPanel::new(
            &layer,
            Rc::new(move |command| recorded.borrow_mut().push(command)),
        );
        let project = ProjectId::try_new("MAP".to_owned()).unwrap();
        let mut view = BranchesView {
            loaded: true,
            rows: vec![BranchRowView {
                project: project.clone(),
                name: "map".to_owned(),
                appearance: mimux_models::ProjectAppearance::default(),
                branch: Some("main".to_owned()),
                up_to_date: true,
                marks: Vec::new(),
                push: BranchPush::Hidden,
                box_sync: Some(false),
                box_sync_default: true,
                box_sync_saving: false,
                notice: None,
                worktrees: Vec::new(),
            }],
            ..BranchesView::default()
        };
        layer.set_child(&panel.root);
        let window = gtk4::Window::builder().child(layer.widget()).build();
        window.present();
        let click = |text| {
            label_in(layer.widget().upcast_ref(), text)
                .unwrap()
                .ancestor(gtk4::Button::static_type())
                .unwrap()
                .downcast::<gtk4::Button>()
                .unwrap()
                .emit_clicked();
        };
        for (up_to_date, choice, expected) in [
            (true, "Server default (on)", None),
            (false, "On", Some(true)),
        ] {
            view.rows[0].up_to_date = up_to_date;
            panel.show(&view);
            click("Sync off");
            assert!(commands.borrow().is_empty());
            assert!(layer.holds_keyboard());
            assert!(label_in(layer.widget().upcast_ref(), PREVIEW).is_some());
            click(choice);
            assert!(!layer.holds_keyboard());
            assert!(matches!(
                commands.borrow_mut().pop(),
                Some(BranchesPanelCommand::UpdateBoxSync { project: target, enabled })
                    if target == project && enabled == expected
            ));
        }
        window.close();
    }
}
