//! The window shell's side of the card: showing it, describing the profiles behind it, and applying
//! the effects its commands return.

use super::{
    CatalogEditorCommand, CatalogEditorContext, CatalogEditorEffect, CatalogEditorReply,
    CatalogEditorTarget, CatalogEditorView, Leave,
};
use crate::window_shell::{RequestedProfile, ShellEvent, WindowShell};

impl WindowShell {
    /// Shows the card for `target` over the stage, hiding the palette when a tab can take its
    /// place; a card with unsaved details asks to discard them first, and a palette with unsaved
    /// project changes stays and says so. Returns false for a window without the card and a closing
    /// one.
    pub fn open_catalog_editor(&mut self, target: CatalogEditorTarget) -> bool {
        if self.closing || !self.capabilities.catalog_editor {
            return false;
        }
        if self.palette_shown() {
            if self.palette.refuse_unsaved_projects() {
                return true;
            }
            if self.picker_closable() {
                self.dismiss_picker();
            }
        }
        self.close_task_picker();
        let effects = self.catalog_editor.open(target);
        self.apply_catalog_editor_effects(effects);
        true
    }

    #[must_use]
    pub const fn catalog_editor_shown(&self) -> bool {
        !self.closing && self.catalog_editor.is_shown()
    }

    /// Closes the card, asking first when that discards unsaved details; returns whether no card
    /// shows any more, so another card can take its place.
    pub fn close_catalog_editor(&mut self) -> bool {
        self.leave_catalog_editor(Leave::Close);
        !self.catalog_editor_shown()
    }

    /// Lets a shown card give way to what `leave` names; returns false while no card shows.
    pub(in crate::window_shell) fn leave_catalog_editor(&mut self, leave: Leave) -> bool {
        if !self.catalog_editor_shown() {
            return false;
        }
        let effects = self.catalog_editor.give_way(leave);
        self.apply_catalog_editor_effects(effects);
        true
    }

    /// What the card shows; `None` while it is hidden.
    #[must_use]
    pub fn catalog_editor_view(&self) -> Option<CatalogEditorView> {
        if self.closing {
            return None;
        }
        self.catalog_editor.view(&self.catalog_editor_context())
    }

    pub fn catalog_editor_command(&mut self, command: CatalogEditorCommand) {
        if !self.catalog_editor_shown() {
            return;
        }
        let effects = self.with_lifted(
            |shell| &mut shell.catalog_editor,
            |editor, shell| editor.command(command, &shell.catalog_editor_context()),
        );
        self.apply_catalog_editor_effects(effects);
    }

    pub(in crate::window_shell) fn catalog_editor_reply(&mut self, reply: CatalogEditorReply) {
        let effects = self.catalog_editor.reply(reply);
        self.apply_catalog_editor_effects(effects);
    }

    pub(in crate::window_shell) fn catalog_read(&mut self) {
        let effects = self.catalog_editor.catalog_read();
        self.apply_catalog_editor_effects(effects);
    }

    /// Closes the card with its window, sending the look still waiting to be saved.
    pub(in crate::window_shell) fn abandon_catalog_editor(&mut self) {
        let effects = self.catalog_editor.abandon();
        self.apply_catalog_editor_effects(effects);
    }

    fn catalog_editor_context(&self) -> CatalogEditorContext<'_> {
        CatalogEditorContext {
            profiles: self
                .catalog
                .as_ref()
                .map_or(&[], |catalog| catalog.profiles.as_slice()),
            profile_id: self.status.profile_id,
        }
    }

    fn apply_catalog_editor_effects(&mut self, effects: Vec<CatalogEditorEffect>) {
        for effect in effects {
            match effect {
                CatalogEditorEffect::Request(request) => {
                    self.send(ShellEvent::CatalogEditor(request));
                }
                CatalogEditorEffect::SelectProfile(profile_id) => {
                    self.select_profile(RequestedProfile::Id(profile_id));
                }
                CatalogEditorEffect::ShowPalette(opening) => self.show_palette(opening),
                CatalogEditorEffect::ShowTaskPicker => {
                    self.open_task_picker();
                }
                CatalogEditorEffect::JumpToWaitingAgent => self.jump_to_waiting_agent(),
            }
        }
    }
}
