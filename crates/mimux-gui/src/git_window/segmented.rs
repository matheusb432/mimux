//! A row of linked toggle buttons that picks one of a few choices in place, where a dropdown would
//! open a popup surface.

use std::rc::Rc;

use libadwaita::prelude::*;

#[derive(Clone)]
pub(super) struct Segmented {
    root: gtk4::Box,
    buttons: Rc<[gtk4::ToggleButton]>,
}

impl Segmented {
    pub(super) fn from_labels(labels: &[&str]) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        root.add_css_class("linked");
        let buttons: Rc<[gtk4::ToggleButton]> = labels
            .iter()
            .map(|label| gtk4::ToggleButton::with_label(label))
            .collect();
        for button in buttons.iter() {
            if let Some(first) = buttons.first()
                && first != button
            {
                button.set_group(Some(first));
            }
            root.append(button);
        }
        if let Some(first) = buttons.first() {
            first.set_active(true);
        }
        Self { root, buttons }
    }

    pub(super) fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// The index of the chosen button.
    pub(super) fn selected(&self) -> u32 {
        self.buttons
            .iter()
            .position(gtk4::ToggleButton::is_active)
            .and_then(|index| u32::try_from(index).ok())
            .unwrap_or(0)
    }

    /// Chooses the button at `index`, which runs the handlers as a click does.
    pub(super) fn set_selected(&self, index: u32) {
        if let Some(button) = usize::try_from(index)
            .ok()
            .and_then(|index| self.buttons.get(index))
        {
            button.set_active(true);
        }
    }

    /// Runs `changed` whenever another button is chosen.
    pub(super) fn connect_selected_notify(&self, changed: impl Fn(&Self) + 'static) {
        let changed: Rc<dyn Fn(&Self)> = Rc::new(changed);
        for button in self.buttons.iter() {
            button.connect_toggled(chosen(self.clone(), Rc::clone(&changed)));
        }
    }

    pub(super) fn set_tooltip_text(&self, text: Option<&str>) {
        self.root.set_tooltip_text(text);
    }
}

/// A toggle handler that runs `changed` when its button becomes the chosen one.
fn chosen(
    segmented: Segmented,
    changed: Rc<dyn Fn(&Segmented)>,
) -> impl Fn(&gtk4::ToggleButton) + 'static {
    move |button| {
        if button.is_active() {
            changed(&segmented);
        }
    }
}
