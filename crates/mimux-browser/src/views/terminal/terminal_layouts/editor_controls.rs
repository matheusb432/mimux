use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::unknown_entries::UnknownEntries;

use crate::shared::ui::{
    app_bar::{RoutedAppBarConfig, RoutedAppBarController},
    guided_tour::{GuidedTour, GuidedTourAnchor},
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
};

pub(super) const SAVE_TOUR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-setup-save");

#[derive(Clone, Copy)]
pub(crate) struct EditorControls {
    pub(super) save: Callback<()>,
    pub(super) dirty: Signal<bool>,
    pub(super) pending: Signal<bool>,
    pub(super) disabled: Signal<bool>,
}

/// Says why the editor cannot save a setup from which this app version left out entries.
#[component]
pub(super) fn NewerEntriesNote(unknown_entries: Signal<UnknownEntries>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Show when=move || !unknown_entries.get().allows_saving()>
            <p class="profile-editor-status" role="note">
                {t_string!(i18n, terminal_layouts.newer_entries_note)}
            </p>
        </Show>
    }
}

#[component]
pub(super) fn SetupSaveButton(
    controls: EditorControls,
    #[prop(into)] label: Signal<String>,
    test_id: &'static str,
) -> impl IntoView {
    view! {
        <IconButton
            variant=IconButtonVariant::Primary
            attr:data-tour=SAVE_TOUR_ANCHOR.value()
            aria_label_signal=label
            test_id
            disabled=controls.disabled
            aria_busy=controls.pending
            on_click=controls.save
        >
            <LucideIcon icon=icondata::LuSave size=22 />
        </IconButton>
    }
}

impl EditorControls {
    pub(super) fn bind(
        self,
        on_ready: Option<Callback<Self>>,
        route: RoutedAppBarConfig,
        guide: GuidedTour,
        save_label: String,
        test_id: &'static str,
    ) {
        if let Some(on_ready) = on_ready {
            on_ready.run(self);
        } else {
            let save_label = Signal::stored(save_label);
            RoutedAppBarController::expect().configure(
                route
                    .with_action(ViewFn::from(
                        move || view! { <SetupSaveButton controls=self label=save_label test_id /> },
                    ))
                    .with_guide(guide),
            );
        }
    }
}
