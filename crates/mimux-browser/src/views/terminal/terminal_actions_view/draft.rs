use leptos::prelude::*;
use mimux_models::{CmdPaletteMenuId, TerminalActionPlacement, terminal_keybar::TerminalKeybarId};
#[derive(Clone, Copy)]
pub(super) struct ActionPlacementDraftState {
    pub(super) draft: RwSignal<TerminalActionPlacement>,
    saved: RwSignal<TerminalActionPlacement>,
}
impl ActionPlacementDraftState {
    pub(super) fn new(placement: TerminalActionPlacement) -> Self {
        Self {
            draft: RwSignal::new(placement.clone()),
            saved: RwSignal::new(placement),
        }
    }
    pub(super) fn dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }
    pub(super) fn mark_saved(self, placement: TerminalActionPlacement) {
        self.saved.set(placement);
    }
    pub(super) fn set_menu(self, id: CmdPaletteMenuId, selected: bool) {
        let current = self.draft.get_untracked();
        let mut ids = current.command_palette_menu_ids().to_vec();
        ids.retain(|value| *value != id);
        if selected {
            ids.push(id);
        }
        if let Ok(placement) = TerminalActionPlacement::try_new(ids, current.keybar_ids().to_vec())
        {
            self.draft.set(placement);
        }
    }
    pub(super) fn set_keybar(self, id: TerminalKeybarId, selected: bool) {
        let current = self.draft.get_untracked();
        let mut ids = current.keybar_ids().to_vec();
        ids.retain(|value| *value != id);
        if selected {
            ids.push(id);
        }
        if let Ok(placement) =
            TerminalActionPlacement::try_new(current.command_palette_menu_ids().to_vec(), ids)
        {
            self.draft.set(placement);
        }
    }
}
