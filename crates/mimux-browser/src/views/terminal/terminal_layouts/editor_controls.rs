use leptos::prelude::*;

use crate::shared::ui::{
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
        route: crate::shared::ui::app_bar::RoutedAppBarConfig,
        guide: GuidedTour,
        save_label: String,
        test_id: &'static str,
    ) {
        if let Some(on_ready) = on_ready {
            on_ready.run(self);
        } else {
            use crate::shared::ui::app_bar::RoutedAppBarController;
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
