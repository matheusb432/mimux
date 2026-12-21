//! The window shell's side of the palette: asking the desktop to show it on a page, building its
//! context from the window's catalog and tabs, and applying the effects its commands return.

use super::{
    AppearanceOffer, PaletteCommand, PaletteContext, PaletteEffect, PaletteOpening, PalettePage,
    PaletteView, SessionsScope, SettingsOffer, TabContext,
};
use crate::window_shell::{
    RequestedProfile, ShellEvent, WindowShell,
    catalog_editor::Leave,
    row::TabLabel,
    side_panel::SidePanel,
    tabs::{PickerKind, Selection, SessionTab},
    uploads,
};

impl WindowShell {
    /// Asks the desktop for the picker, which shows the palette on its Sessions page.
    pub fn request_picker(&mut self) {
        self.request_sessions(SessionsScope::Every);
    }

    /// Shows the palette with every session, or hides it when a tab can take its place; returns
    /// whether either happened.
    pub fn toggle_picker(&mut self) -> bool {
        if self.palette_shown() {
            self.dismiss_picker();
            return !self.palette_shown();
        }
        self.request_picker();
        !self.closing
    }

    /// Asks the desktop for the picker, which shows the palette's Sessions page listing only
    /// sessions without a tab, with the shown tab's project's next one selected.
    pub fn request_new_tab_picker(&mut self) {
        self.request_sessions(SessionsScope::WithoutTab);
    }

    fn request_sessions(&mut self, scope: SessionsScope) {
        self.request_opening(PaletteOpening {
            scope,
            ..PaletteOpening::default()
        });
    }

    /// Shows the palette on `page`, asking the desktop for the picker when it is not shown.
    pub fn request_palette(&mut self, page: PalettePage) {
        self.request_opening(PaletteOpening {
            page,
            ..PaletteOpening::default()
        });
    }

    /// Shows the palette on `opening` once a shown catalog editor gave way to it.
    fn request_opening(&mut self, opening: PaletteOpening) {
        if !self.closing && !self.leave_catalog_editor(Leave::Palette(opening.clone())) {
            self.show_palette(opening);
        }
    }

    pub(in crate::window_shell) fn show_palette(&mut self, opening: PaletteOpening) {
        if opening.page != PalettePage::Hosts {
            self.palette_host_requested = None;
        }
        if !self.palette_shown {
            self.palette_requested = Some(opening);
            self.send(ShellEvent::NewTab);
        } else if let Some(host) = self.palette_host_requested.take() {
            self.with_lifted(
                |shell| &mut shell.palette,
                |palette, shell| palette.show_host(&host, &shell.palette_context()),
            );
        } else if opening.page == PalettePage::Sessions {
            self.with_lifted(
                |shell| &mut shell.palette,
                |palette, shell| palette.show_sessions(opening, &shell.palette_context()),
            );
        } else {
            let effect = self.palette.show_page(opening.page);
            self.apply_palette_effect(effect);
        }
    }

    /// Opens the palette on what was asked of it, or its Sessions page, now that the picker is
    /// selected; a Hosts page asked for a host opens on that host's tabs.
    pub(in crate::window_shell) fn open_requested_palette(&mut self) {
        let opening = self.palette_requested.take().unwrap_or_default();
        let host = self
            .palette_host_requested
            .take()
            .filter(|_| opening.page == PalettePage::Hosts);
        let effect = self.with_lifted(
            |shell| &mut shell.palette,
            |palette, shell| {
                let context = shell.palette_context();
                let effect = palette.open(opening, &context);
                if let Some(host) = host {
                    palette.show_host(&host, &context);
                }
                effect
            },
        );
        self.apply_palette_effect(effect);
    }

    /// Whether the palette shows: while the picker is selected, except beneath the catalog editor
    /// and while the lost-server panel takes the place of the startup picker, which waits for the
    /// server.
    #[must_use]
    pub fn palette_shown(&self) -> bool {
        let waits_for_server = matches!(
            self.tabs.selection(),
            Selection::Picker(PickerKind::Startup)
        ) && self.lost_server_covers();
        self.palette_shown && !self.closing && !self.catalog_editor.is_shown() && !waits_for_server
    }

    /// What the palette shows; `None` while it is hidden.
    #[must_use]
    pub fn palette_view(&self) -> Option<PaletteView> {
        self.palette_shown()
            .then(|| self.palette.view(&self.palette_context()))
    }

    pub fn palette_command(&mut self, command: PaletteCommand) {
        if !self.palette_shown() {
            return;
        }
        let effect = self.with_lifted(
            |shell| &mut shell.palette,
            |palette, shell| palette.command(command, &shell.palette_context()),
        );
        self.apply_palette_effect(effect);
    }

    pub(in crate::window_shell) fn palette_context(&self) -> PaletteContext<'_> {
        let settings = match (&self.launcher.settings, self.tabs.settings()) {
            (None, _) => SettingsOffer::Unavailable,
            (Some(_), None) => SettingsOffer::Closed,
            (Some(_), Some(_)) => SettingsOffer::Open,
        };
        let appearance = if self.side_panel.is_shown(SidePanel::Appearance) {
            AppearanceOffer::Open
        } else {
            AppearanceOffer::Closed
        };
        PaletteContext {
            remote_agents: self.agents.remote_agents(),
            catalog: self.catalog.as_ref(),
            profile_id: self.status.profile_id,
            profile_bound: self.capabilities.profile_tabs,
            tabs: self
                .tabs
                .sessions()
                .iter()
                .map(|tab| TabContext {
                    id: tab.id(),
                    session: tab.session(),
                    stopped: self.stop(tab.id()).is_some(),
                    program: TabLabel::new(tab.session(), tab.title()).program,
                })
                .collect(),
            shown: self
                .tabs
                .shown_in_row()
                .and_then(|id| self.tabs.session(id))
                .map(SessionTab::session),
            hideable: self.picker_closable() || self.tabs.settings().is_some(),
            settings,
            appearance,
            upload: uploads::upload_offer(
                &self.drop_plan(self.tabs.shown_in_row(), None),
                self.catalog.as_ref(),
            ),
            task_picker: self.capabilities.task_picker,
            host_wake_offers: self.host_wake_offers(),
        }
    }

    pub(in crate::window_shell) fn apply_palette_effect(&mut self, effect: Option<PaletteEffect>) {
        match effect {
            None => {}
            Some(PaletteEffect::SelectTab(id)) => self.select(id),
            Some(PaletteEffect::CloseTab(id)) => self.close_by_user(id),
            Some(PaletteEffect::SelectProfile(profile)) => {
                self.select_profile(RequestedProfile::Id(profile));
            }
            Some(PaletteEffect::Request(request)) => {
                self.send(ShellEvent::Palette(request));
            }
            Some(PaletteEffect::Refresh) => {
                self.send(ShellEvent::NewTab);
            }
            Some(PaletteEffect::Hide) => self.dismiss_picker(),
            Some(PaletteEffect::OpenSettings) => {
                self.open_settings();
            }
            Some(PaletteEffect::ToggleAppearance) => {
                self.toggle_side_panel(SidePanel::Appearance);
                self.dismiss_picker();
            }
            Some(PaletteEffect::PickUploads) => self.pick_uploads(),
            Some(PaletteEffect::OpenTaskPicker) => {
                self.open_task_picker();
            }
            Some(PaletteEffect::EditCatalog(target)) => {
                self.open_catalog_editor(target);
            }
            Some(PaletteEffect::WakeHost(host)) => self.wake_host(host),
        }
    }
}
