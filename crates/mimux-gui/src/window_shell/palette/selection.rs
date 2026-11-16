//! Which row the palette selects: the row it follows across updates, stepping and searching,
//! moving a host offer to another host, and expanding a host's diagnostics.

use super::{Page, Palette, PaletteContext, PaletteRow, QUERY_CHARS_MAX, RowAction, RowKey};

impl Palette {
    /// The selected row's index: the remembered row, else the profile in use, else the first.
    pub(super) fn selected_index(&self, rows: &[PaletteRow]) -> Option<usize> {
        if rows.is_empty() {
            return None;
        }
        self.selected
            .as_ref()
            .and_then(|key| rows.iter().position(|row| &row.key == key))
            .or_else(|| {
                let RowKey::Session(selected) = self.selected.as_ref()? else {
                    return None;
                };
                selected.host()?;
                rows.iter().position(|row| {
                    matches!(&row.key, RowKey::Session(session) if session.host().is_none() && session.name() == selected.name())
                })
            })
            .or_else(|| {
                rows.iter()
                    .position(|row| row.action == RowAction::CurrentProfile)
            })
            .or(Some(0))
    }

    pub(super) fn select_index(&mut self, rows: &[PaletteRow], index: usize) {
        if let Some(row) = rows.get(index.min(rows.len().saturating_sub(1))) {
            self.selected = Some(row.key.clone());
        }
    }

    pub(super) fn step(&mut self, rows: &[PaletteRow], delta: isize) {
        let Some(current) = self.selected_index(rows) else {
            return;
        };
        let index = current.saturating_add_signed(delta);
        self.select_index(rows, index);
    }

    pub(super) fn set_text(&mut self, mut text: String, context: &PaletteContext<'_>) {
        if let Some((cut, _)) = text.char_indices().nth(QUERY_CHARS_MAX) {
            text.truncate(cut);
        }
        if text == self.text() {
            return;
        }
        self.kill_pending = None;
        let cleared = text.is_empty();
        match self.page {
            Page::Sessions => self.query = text,
            // Clearing a filter keeps the selected profile or project.
            Page::Profiles | Page::Hosts | Page::Projects(_) if cleared => {
                self.filter.clear();
                return;
            }
            Page::Profiles | Page::Hosts | Page::Projects(_) => self.filter = text,
        }
        let rows = self.rows(context);
        self.selected = rows
            .closest
            .and_then(|index| rows.rows.get(index))
            .map(|row| row.key.clone());
    }

    pub(super) fn toggle_host_diagnostics(&mut self, rows: &[PaletteRow]) -> bool {
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            return false;
        };
        let RowKey::Host(host) = &row.key else {
            return false;
        };
        if !self.diagnostics_expanded.remove(host) {
            self.diagnostics_expanded.insert(host.clone());
        }
        true
    }

    pub(super) fn cycle_host(&mut self, rows: &[PaletteRow], forward: bool) {
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            return;
        };
        let RowKey::Session(current) = &row.key else {
            return;
        };
        let hosts = &row.offer_hosts;
        let Some(position) = hosts.iter().position(|session| session == current) else {
            return;
        };
        if hosts.len() < 2 {
            return;
        }
        let next = if forward {
            (position + 1) % hosts.len()
        } else {
            (position + hosts.len() - 1) % hosts.len()
        };
        let Some(next) = hosts.get(next) else {
            return;
        };
        let (Some(host), Some(project)) = (next.host(), row.project.clone()) else {
            return;
        };
        self.chosen_offer_hosts.insert(project, host.clone());
        self.selected = Some(RowKey::Session(next.clone()));
    }
}
