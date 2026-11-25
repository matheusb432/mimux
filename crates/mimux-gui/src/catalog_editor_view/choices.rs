//! The details pages' choices from one list: an enumeration's values, and the terminal layouts with
//! the inherited one first.

use std::{cell::RefCell, rc::Rc};

use mimux_gui::window_shell::catalog_editor::TerminalLayoutChoice;
use mimux_models::terminal_layout::TerminalLayoutId;

use super::fields::{ChoiceRow, hint};
use crate::overlay_layer::OverlayLayer;

/// A choice among fixed values, each under its label.
pub(super) struct ValueRow<T: 'static> {
    row: ChoiceRow,
    choices: &'static [(T, &'static str)],
}

impl<T: Copy + PartialEq + 'static> ValueRow<T> {
    /// A row that tells `chosen` each value the user chooses.
    pub(super) fn new(
        layer: &OverlayLayer,
        (label, hint): (&str, Option<&gtk4::Label>),
        choices: &'static [(T, &'static str)],
        chosen: impl Fn(T) + 'static,
    ) -> Self {
        let below: Vec<_> = hint.into_iter().collect();
        let row = ChoiceRow::new(layer, label, &below, move |position| {
            if let Some((value, _)) = choices.get(position) {
                chosen(*value);
            }
        });
        Self { row, choices }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        self.row.widget()
    }

    pub(super) fn show(&self, value: T) {
        self.row.show(
            self.choices
                .iter()
                .map(|(_, label)| (*label).to_owned())
                .collect(),
            self.choices.iter().position(|(listed, _)| *listed == value),
        );
    }
}

/// The terminal layout of a profile or project, or the one it inherits.
pub(super) struct LayoutRow {
    row: ChoiceRow,
    inherited: &'static str,
    layouts: Rc<RefCell<Vec<TerminalLayoutChoice>>>,
}

impl LayoutRow {
    /// A row naming the inherited layout `inherited`, which tells `chosen` each layout the user
    /// chooses, none for the inherited one.
    pub(super) fn new(
        layer: &OverlayLayer,
        (inherited, hint_text): (&'static str, &str),
        chosen: impl Fn(Option<TerminalLayoutId>) + 'static,
    ) -> Self {
        let layouts: Rc<RefCell<Vec<TerminalLayoutChoice>>> = Rc::default();
        let listed = Rc::clone(&layouts);
        let row = ChoiceRow::new(
            layer,
            "Terminal layout",
            &[&hint(hint_text)],
            move |position| {
                let layout = position
                    .checked_sub(1)
                    .and_then(|index| listed.borrow().get(index).map(|layout| layout.id));
                chosen(layout);
            },
        );
        Self {
            row,
            inherited,
            layouts,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        self.row.widget()
    }

    pub(super) fn show(&self, layouts: &[TerminalLayoutChoice], chosen: Option<TerminalLayoutId>) {
        self.layouts.replace(layouts.to_vec());
        let labels = std::iter::once(self.inherited.to_owned())
            .chain(layouts.iter().map(|layout| layout.title.clone()))
            .collect();
        let selected = match chosen {
            None => Some(0),
            Some(id) => layouts
                .iter()
                .position(|layout| layout.id == id)
                .map(|position| position + 1),
        };
        self.row.show(labels, selected);
    }
}
