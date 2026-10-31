use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use leptos_use_fn_debounce_throttle::use_debounce_fn;
use mimux_i18n::use_i18n;

use super::super::state::Workspace;
use crate::shared::{
    keyboard_viewport::SoftwareKeyboardContext,
    ui::{
        dialog::{DialogActions, DialogModal, DialogRoot},
        field_label::FieldLabel,
        icon_button::IconButton,
        lucide_icon::LucideIcon,
    },
};

#[component]
pub(super) fn KeyboardCalibration(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let keyboard = expect_context::<SoftwareKeyboardContext>();
    let open = RwSignal::new(false);
    let measured = RwSignal::new(None::<f64>);
    let input = NodeRef::<html::Textarea>::new();
    let id = StoredValue::new(format!(
        "controls-calibration-{}",
        workspace.saved.get_untracked().id()
    ));
    let settle = use_debounce_fn(
        move || {
            let height = keyboard.inset_height_px.get_untracked();
            if open.get_untracked() && height > 0.0 {
                measured.set(Some(height));
            }
        },
        250.0,
    );
    Effect::new(move |_| {
        keyboard.inset_height_px.track();
        if open.get() {
            settle();
        }
    });
    view! {
        <IconButton
            aria_label=t_string!(i18n,floating_controls.calibrate)
            on_click=Callback::new(move |()| {
                measured.set(None);
                open.set(true);
            })
        >
            <LucideIcon icon=icondata::LuRuler size=20 />
        </IconButton>
        <DialogRoot open>
            <DialogModal
                title=t_string!(i18n,floating_controls.calibrate)
                description=t_string!(i18n,floating_controls.calibration_hint)
                close_label=t_string!(i18n,common.close)
            >
                <FieldLabel
                    for_id=id.get_value()
                    label=t_string!(i18n,floating_controls.calibration_input)
                />
                // Match xterm's input behavior so prediction bars do not alter the measurement.
                {view! {
                    <textarea
                        id=id.get_value()
                        node_ref=input
                        class="ui-text-input ui-text-input-standard controls-calibration-input"
                        rows="1"
                        placeholder=t_string!(i18n,floating_controls.calibration_input)
                        aria-label=t_string!(i18n,floating_controls.calibration_input)
                        aria-multiline="false"
                        autocomplete="off"
                        autocapitalize="off"
                        spellcheck="false"
                    ></textarea>
                }
                    .attr("autocorrect", "off")}
                <p class="controls-calibration-status" role="status">
                    {move || {
                        measured
                            .get()
                            .map_or_else(
                                || t_string!(i18n,floating_controls.calibration_waiting).to_owned(),
                                |height| format!("{height:.0}px"),
                            )
                    }}
                </p>
                <DialogActions slot:actions>
                    <IconButton
                        aria_label=t_string!(i18n,floating_controls.use_measurement)
                        disabled=Signal::derive(move || measured.get().is_none())
                        on_click=Callback::new(move |()| {
                            if let Some(height) = measured.get_untracked() {
                                workspace.calibrate(height);
                                workspace
                                    .status
                                    .set(t_string!(i18n,floating_controls.calibrated).to_owned());
                                if let Some(input) = input.get_untracked() {
                                    let _ = input.blur();
                                }
                                open.set(false);
                            }
                        })
                    >
                        <LucideIcon icon=icondata::LuCheck size=20 />
                    </IconButton>
                </DialogActions>
            </DialogModal>
        </DialogRoot>
    }
}
