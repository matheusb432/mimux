use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    TerminalActionCatalog,
    terminal_controls::{
        TerminalControlAppearance, TerminalControlAppearanceCatalog, TerminalControlFrame,
        TerminalControlOpacityBehavior, TerminalControlTarget, TerminalControlVariant,
        TerminalControlVariants, TerminalControls,
    },
    unknown_entries::UnknownEntries,
};

use crate::{
    shared::grpc::RequestError,
    views::terminal::{
        terminal_actions::api::query::use_list_terminal_actions,
        terminal_controls::presentation::{ControlPresentation, presentation},
        ui::shared_action_dialog::ActionDialogRequest,
    },
};

#[derive(Clone, Copy)]
struct WorkspaceCatalogs {
    action_request: RwSignal<Option<ActionDialogRequest>>,
    appearance_request: RwSignal<Option<TerminalControlAppearance>>,
    actions: LocalResource<Result<TerminalActionCatalog, RequestError>>,
    appearances: LocalResource<Result<TerminalControlAppearanceCatalog, RequestError>>,
}

#[derive(Clone, Copy)]
pub(super) struct Workspace {
    catalogs: StoredValue<WorkspaceCatalogs>,
    pub saved: RwSignal<TerminalControls>,
    pub title: RwSignal<String>,
    pub draft: RwSignal<TerminalControlVariants>,
    pub shown: RwSignal<bool>,
    pub frame: RwSignal<TerminalControlFrame>,
    pub viewport: RwSignal<super::viewport::Viewport>,
    pub selected: RwSignal<Option<TerminalControlTarget>>,
    pub status: RwSignal<String>,
    pub error: RwSignal<bool>,
    pub pending: RwSignal<bool>,
    pub preview: RwSignal<bool>,
    pub locale: Signal<Locale>,
    pub unknown_entries: Signal<UnknownEntries>,
}
impl Workspace {
    pub fn new(controls: TerminalControls) -> Self {
        let i18n = use_i18n();
        let hidden = controls.variants().variant(false).viewport();
        let keyboard_height =
            super::viewport::keyboard_height(controls.variants(), screen_frame(hidden));
        let catalog = super::api::use_controls();
        let id = controls.id();
        Self {
            catalogs: StoredValue::new(WorkspaceCatalogs {
                action_request: RwSignal::new(None),
                appearance_request: RwSignal::new(None),
                actions: use_list_terminal_actions(),
                appearances: super::api::use_control_appearances(),
            }),
            title: RwSignal::new(controls.title().to_string()),
            frame: RwSignal::new(controls.variants().variant(false).viewport()),
            viewport: RwSignal::new(super::viewport::Viewport {
                hidden,
                keyboard_height,
                fit: true,
            }),
            draft: RwSignal::new(controls.variants().clone()),
            saved: RwSignal::new(controls),
            shown: RwSignal::new(false),
            selected: RwSignal::new(None),
            status: RwSignal::new(String::new()),
            error: RwSignal::new(false),
            pending: RwSignal::new(false),
            preview: RwSignal::new(false),
            locale: Signal::derive(move || i18n.get_locale()),
            unknown_entries: Signal::derive(move || {
                catalog
                    .get()
                    .and_then(Result::ok)
                    .map_or_default(|read| read.unknown_entries(id))
            }),
        }
    }
    pub fn variant(self) -> TerminalControlVariant {
        self.draft
            .with(|draft| draft.variant(self.shown.get()).clone())
    }
    pub fn edit(self, change: impl FnOnce(&mut TerminalControlVariant)) {
        let shown = self.shown.get_untracked();
        self.draft.update(|draft| change(draft.variant_mut(shown)));
        self.error.set(false);
    }
    pub fn dirty(self) -> bool {
        self.saved.with(|saved| {
            self.title.get().trim() != saved.title().as_ref()
                || self.draft.with(|draft| draft != saved.variants())
        })
    }
    pub fn presentation(self, target: TerminalControlTarget) -> ControlPresentation {
        presentation(
            target,
            self.locale.get(),
            &self
                .actions()
                .get()
                .and_then(Result::ok)
                .unwrap_or_default(),
        )
    }
    pub fn label(self, target: TerminalControlTarget) -> String {
        self.presentation(target).label
    }
    pub fn appearance(self, target: TerminalControlTarget) -> Option<TerminalControlAppearance> {
        self.appearances()
            .get()
            .and_then(Result::ok)
            .and_then(|appearances| {
                appearances
                    .into_iter()
                    .find(|appearance| appearance.target() == target)
            })
    }
    pub fn opacity_behavior(self, target: TerminalControlTarget) -> TerminalControlOpacityBehavior {
        self.appearance(target).map_or_else(
            || target.default_opacity_behavior(),
            TerminalControlAppearance::opacity_behavior,
        )
    }
    pub fn action_request(self) -> RwSignal<Option<ActionDialogRequest>> {
        self.catalogs.get_value().action_request
    }
    pub fn appearance_request(self) -> RwSignal<Option<TerminalControlAppearance>> {
        self.catalogs.get_value().appearance_request
    }
    pub fn actions(self) -> LocalResource<Result<TerminalActionCatalog, RequestError>> {
        self.catalogs.get_value().actions
    }
    fn appearances(self) -> LocalResource<Result<TerminalControlAppearanceCatalog, RequestError>> {
        self.catalogs.get_value().appearances
    }
    pub fn mode_label(self, shown: bool) -> String {
        if shown {
            td_string!(self.locale.get(), floating_controls.keyboard_shown)
        } else {
            td_string!(self.locale.get(), floating_controls.keyboard_hidden)
        }
        .to_owned()
    }
    pub fn add(self, target: TerminalControlTarget) {
        let mut accepted = false;
        self.edit(|variant| {
            variant.rebase(
                self.frame.get_untracked(),
                screen_frame(self.frame.get_untracked()),
            );
            accepted = variant.add(target).is_ok();
        });
        if accepted {
            self.selected.set(Some(target));
            self.status
                .set(td_string!(self.locale.get_untracked(), floating_controls.added).to_owned());
        }
    }
    pub fn fail(self, status: String) {
        self.error.set(true);
        self.status.set(status);
    }
    pub fn load(self, controls: TerminalControls) {
        let keyboard_height = super::viewport::keyboard_height(
            controls.variants(),
            screen_frame(self.viewport.get_untracked().hidden),
        );
        self.viewport
            .update(|viewport| viewport.keyboard_height = keyboard_height);
        self.title.set(controls.title().to_string());
        self.draft.set(controls.variants().clone());
        self.saved.set(controls);
        self.selected.set(None);
        self.error.set(false);
    }
    pub fn calibrate(self, height: f64) {
        let hidden = self.viewport.get_untracked().hidden;
        let height = height.clamp(0.0, hidden.height() - 1.0);
        let shown = super::viewport::terminal_frame(hidden, height);
        let screen = screen_frame(hidden);
        self.viewport
            .update(|viewport| viewport.keyboard_height = height);
        self.draft.update(|variants| {
            variants.variant_mut(false).rebase(hidden, screen);
            variants.variant_mut(true).rebase(shown, screen);
        });
        self.error.set(false);
    }
}
pub(super) fn screen_frame(fallback: TerminalControlFrame) -> TerminalControlFrame {
    let screen = web_sys::window().and_then(|window| window.screen().ok());
    let width = screen
        .as_ref()
        .and_then(|screen| screen.width().ok())
        .map_or(390.0, f64::from)
        .clamp(1.0, 16_384.0);
    let height = screen
        .as_ref()
        .and_then(|screen| screen.height().ok())
        .map_or(844.0, f64::from)
        .clamp(1.0, 16_384.0);
    TerminalControlFrame::try_new(width, height).unwrap_or(fallback)
}
