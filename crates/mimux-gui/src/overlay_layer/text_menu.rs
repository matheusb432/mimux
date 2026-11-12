//! The layer's menu for selectable and editable text, in place of the text's own context menu,
//! which GTK draws on a popup surface of its own: Cut, Copy, Paste, Delete, and Select all for
//! editable text, Copy and Select all for selectable text, each acting through the text's own
//! clipboard and selection actions. Of the keys that open the text's own popups, the Menu key and
//! Shift+F10 open this menu instead, and Ctrl+. and Ctrl+;, which open its emoji chooser, do
//! nothing.

use gtk4::{gdk, glib, prelude::*};

use super::{OverlayLayer, PanelAnchor};
use crate::context_menu::{ContextMenu, menu_item};

/// What a key pressed in text does instead of opening one of the text's own popups.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TextKey {
    /// Opens the layer's text menu, as the Menu key and Shift+F10 ask.
    OpenMenu,
    /// Does nothing, as the emoji chooser's keys.
    Swallow,
}

/// What `key` with `modifiers` does in text, or `None` when it opens none of the text's popups.
pub(super) fn text_key(key: gdk::Key, modifiers: gdk::ModifierType) -> Option<TextKey> {
    let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
    match key {
        gdk::Key::Menu => Some(TextKey::OpenMenu),
        gdk::Key::F10 if shift && !control => Some(TextKey::OpenMenu),
        gdk::Key::period | gdk::Key::semicolon if control => Some(TextKey::Swallow),
        _ => None,
    }
}

/// Keeps `text`, a text widget that no overlay layer holds, such as one in a dialog, from opening
/// its own context menu or emoji chooser, whose popup surfaces GTK draws; it keeps its keyboard
/// copying.
pub(crate) fn refuse_own_popups(text: &impl IsA<gtk4::Widget>) {
    let presses = gtk4::EventControllerLegacy::new();
    presses.set_propagation_phase(gtk4::PropagationPhase::Capture);
    presses.connect_event(|_, event| {
        if event.event_type() == gdk::EventType::ButtonPress && event.triggers_context_menu() {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    text.add_controller(presses);
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(|_, key, _, modifiers| {
        if text_key(key, modifiers).is_some() {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    text.add_controller(keys);
}

/// The selectable or editable text `widget` belongs to: itself or an ancestor that is a text
/// field, a text view, or a selectable label.
pub(super) fn text_target(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
    std::iter::successors(Some(widget.clone()), gtk4::Widget::parent).find(|candidate| {
        candidate.is::<gtk4::Text>()
            || candidate.is::<gtk4::TextView>()
            || candidate
                .downcast_ref::<gtk4::Label>()
                .is_some_and(gtk4::Label::is_selectable)
    })
}

/// One of the menu's items: its label, icon, the text's action it runs, whether it acts only on a
/// selection, and whether only editable text offers it.
struct TextItem {
    label: &'static str,
    icon: &'static str,
    action: &'static str,
    needs_selection: bool,
    editable_only: bool,
}

const ITEMS: [TextItem; 5] = [
    TextItem {
        label: "Cut",
        icon: "edit-cut-symbolic",
        action: "clipboard.cut",
        needs_selection: true,
        editable_only: true,
    },
    TextItem {
        label: "Copy",
        icon: "edit-copy-symbolic",
        action: "clipboard.copy",
        needs_selection: true,
        editable_only: false,
    },
    TextItem {
        label: "Paste",
        icon: "edit-paste-symbolic",
        action: "clipboard.paste",
        needs_selection: false,
        editable_only: true,
    },
    TextItem {
        label: "Delete",
        icon: "edit-delete-symbolic",
        action: "selection.delete",
        needs_selection: true,
        editable_only: true,
    },
    TextItem {
        label: "Select all",
        icon: "edit-select-all-symbolic",
        action: "selection.select-all",
        needs_selection: false,
        editable_only: false,
    },
];

pub(super) struct TextMenu {
    menu: ContextMenu,
}

impl TextMenu {
    pub(super) fn new(layer: &OverlayLayer) -> Self {
        Self {
            menu: ContextMenu::new(layer, &["text-menu"]),
        }
    }

    /// Opens at `anchor` with the items `target`, a text widget, offers now.
    pub(super) fn open(&self, target: &gtk4::Widget, anchor: PanelAnchor) {
        self.menu.clear();
        let editable = is_editable(target);
        let selected = has_selection(target);
        for item in &ITEMS {
            if item.editable_only && !editable {
                continue;
            }
            let button = menu_item(item.icon, item.label, None);
            button.set_sensitive(selected || !item.needs_selection);
            let menu = self.menu.panel().downgrade();
            let target = target.downgrade();
            let action = item.action;
            button.connect_clicked(move |_| {
                menu.close();
                run_text_action(target.upgrade(), action);
            });
            self.menu.append_item(&button);
        }
        self.menu.open(anchor);
    }
}

/// Runs the text's own `action` on `target`, unless the text is gone.
fn run_text_action(target: Option<gtk4::Widget>, action: &str) {
    if let Some(target) = target
        && let Err(error) = target.activate_action(action, None)
    {
        eprintln!("running the text's {action}: {error}");
    }
}

fn is_editable(target: &gtk4::Widget) -> bool {
    if let Some(text) = target.downcast_ref::<gtk4::Text>() {
        return text.is_editable();
    }
    target
        .downcast_ref::<gtk4::TextView>()
        .is_some_and(gtk4::TextView::is_editable)
}

fn has_selection(target: &gtk4::Widget) -> bool {
    if let Some(text) = target.downcast_ref::<gtk4::Text>() {
        return text.selection_bounds().is_some();
    }
    if let Some(view) = target.downcast_ref::<gtk4::TextView>() {
        return view.buffer().has_selection();
    }
    target
        .downcast_ref::<gtk4::Label>()
        .is_some_and(|label| label.selection_bounds().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_of_the_texts_own_popups_open_the_menu_or_do_nothing() {
        let none = gdk::ModifierType::empty();
        let control = gdk::ModifierType::CONTROL_MASK;
        let shift = gdk::ModifierType::SHIFT_MASK;
        assert_eq!(text_key(gdk::Key::Menu, none), Some(TextKey::OpenMenu));
        assert_eq!(text_key(gdk::Key::F10, shift), Some(TextKey::OpenMenu));
        assert_eq!(text_key(gdk::Key::F10, none), None);
        assert_eq!(text_key(gdk::Key::period, control), Some(TextKey::Swallow));
        assert_eq!(
            text_key(gdk::Key::semicolon, control),
            Some(TextKey::Swallow)
        );
        assert_eq!(text_key(gdk::Key::period, none), None);
        assert_eq!(text_key(gdk::Key::c, control), None);
    }
}
