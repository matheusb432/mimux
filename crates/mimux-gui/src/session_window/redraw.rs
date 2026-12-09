//! Redrawing the window from the shell's [`WindowView`] and applying the shell's effects.

use gtk4::prelude::*;
use mimux_gui::{
    summon_context::SummonContext,
    tab_terminal::{ClipboardRequest, TabTerminal},
    window_shell::{WindowEffect, WindowShell, side_panel::SidePanel, tabs::NativeTabId},
};
use mimux_terminal_engine::SurfaceLayout;

use super::{SessionWindow, gtk_content_scale, keyboard::KeyboardMoment};
use crate::{
    host_edge::HostEdge,
    surface_layout::SurfacePixels,
    terminal_clipboard,
    window_view::{Page, ViewSources, WindowView},
};

impl SessionWindow {
    pub(super) fn surface_resized(&self, pixels: SurfacePixels) {
        if let Some(Page::Terminal(id)) = self.page_shown.get() {
            let layout = self.layout(pixels);
            self.shell.borrow_mut().resize(id, layout);
        }
    }

    /// Lays out the surface with the cell and padding for its current content scale.
    fn layout(&self, pixels: SurfacePixels) -> SurfaceLayout {
        self.content.layout(pixels, gtk_content_scale(pixels.scale))
    }

    /// Redraws from the shell, lays out a newly shown surface, and applies the shell's effects.
    pub(super) fn refresh(&self) {
        let (effects, mut view) = {
            let mut shell = self.shell.borrow_mut();
            (shell.take_effects(), self.read_view(&shell))
        };
        if let Some(notice) = self.shell_absence.shown() {
            view.frame.add_notice(notice);
        }
        self.actions.profile.set_state(
            &view
                .profile_id
                .map_or_default(|id| id.to_string())
                .to_variant(),
        );
        self.publish_context();
        self.publish_attention();
        self.follow_launch_shell();
        let terminal_newly_shown = self.content.show(&view);
        let shown_tab = view.tabs.iter().find(|tab| tab.selected);
        self.host_edge.show(HostEdge::for_shown_tab(
            self.role(),
            shown_tab.map(|tab| &tab.key),
            &view.host_monograms,
        ));
        self.drop_card
            .show(view.drop_card.as_ref(), &view.host_monograms);
        self.expire_upload_status(view.upload_status.as_ref());
        let terminal_shown = matches!(view.page, Page::Terminal(_));
        let list_released_keyboard = self.show_chrome(&view);
        let card_closed = self.show_pickers(&view, terminal_shown) || list_released_keyboard;
        let appearance_open = view.end_panel == Some(SidePanel::Appearance);
        self.move_keyboard(
            KeyboardMoment::Redrawn {
                terminal_newly_shown,
                card_closed,
            },
            terminal_shown,
            appearance_open,
        );
        if let (Some(panel), Some(drawn)) = (&self.branches, &view.branches) {
            panel.show(drawn);
        }
        if let Some(change) = self.slot.show(view.end_panel) {
            self.side_panel_changed(change, terminal_shown, appearance_open);
        }
        if let Some(agents) = &self.agents
            && let Some(change) = agents
                .column
                .show(view.start_panel == Some(SidePanel::Agents))
        {
            self.side_panel_changed(change, terminal_shown, appearance_open);
        }
        if self.page_shown.replace(Some(view.page)) != Some(view.page)
            && let Page::Terminal(id) = view.page
            && let Some(pixels) = self.content.pixels()
        {
            let layout = self.layout(pixels);
            self.shell.borrow_mut().resize(id, layout);
        }
        for effect in effects {
            match effect {
                WindowEffect::Clipboard(id, request) => self.answer_clipboard(id, request),
                WindowEffect::ReloadConfig => self.config_reload.reload(),
                WindowEffect::PickFiles(tab) => self.pick_files(tab),
                WindowEffect::FocusTerminal => self.return_keyboard_after_paste(),
                WindowEffect::OpenInQuake(session) => self.open_in_quake(&session),
            }
        }
    }

    /// Draws the frame around the terminal and the features the window offers; returns whether
    /// a card over the stage, the session list, the needs-you sheet, or the Resume confirmation,
    /// let the keyboard go now.
    fn show_chrome(&self, view: &WindowView) -> bool {
        self.frame.show(view);
        if let Some(paths) = &self.paths {
            paths.show(view);
        }
        let list_released = self
            .session_list
            .as_ref()
            .is_some_and(|list| list.show(view, view.session_list.as_ref()));
        let resume_released = self
            .agents
            .as_ref()
            .zip(view.agents.as_ref())
            .is_some_and(|(agents, drawn)| agents.show(drawn));
        let inbox_released = self
            .inbox
            .as_ref()
            .is_some_and(|sheet| sheet.show(view.inbox.as_ref(), &view.host_monograms));
        list_released || resume_released || inbox_released
    }

    /// Shows the palette, the task picker, and the catalog editor as `view` asks; returns whether
    /// one closed and none shows.
    fn show_pickers(&self, view: &WindowView, terminal_shown: bool) -> bool {
        let palette_closed =
            self.palette
                .show(view.palette.as_ref(), terminal_shown, &view.host_monograms);
        let task_picker_closed = self
            .task_picker
            .show(view.task_picker.as_ref(), terminal_shown);
        let catalog_editor_closed = self
            .catalog_editor
            .show(view.catalog_editor.as_ref(), terminal_shown);
        // The shown tab, and with it whether the terminal blurs, may have changed beneath them.
        self.refresh_card_glass();
        (palette_closed || task_picker_closed || catalog_editor_closed)
            && !self.palette.is_open()
            && !self.task_picker.is_open()
            && !self.catalog_editor.is_open()
    }

    /// Reads what the window draws from `shell`, with what its frame and features read beside
    /// it.
    fn read_view(&self, shell: &WindowShell) -> WindowView {
        let usage_choices = self
            .agents
            .as_ref()
            .map(|agents| agents.usage_choices.borrow());
        let session_list = self.session_list.as_ref().map(|list| list.model.borrow());
        WindowView::new(
            shell,
            ViewSources {
                layout: self.capabilities.layout,
                usage_choices: usage_choices.as_deref(),
                session_list: session_list.as_deref(),
            },
        )
    }

    /// Publishes whether the window is active and what its shown tab shows.
    pub(super) fn publish_context(&self) {
        let context = SummonContext::from_shell(&self.shell.borrow(), self.window.is_active());
        self.actions.context.set_state(&context.to_variant());
    }

    /// Answers a tab terminal's clipboard request; pastes go back to that tab's terminal.
    fn answer_clipboard(&self, id: NativeTabId, request: ClipboardRequest) {
        let input = self.shell.borrow().terminal(id).map(TabTerminal::input);
        if let Some(input) = input {
            terminal_clipboard::handle(&self.window, input, request);
        }
    }
}
