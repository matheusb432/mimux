//! Selection handles and actions placed beside the selection inside the terminal viewport.

use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use leptos_use_element_size::{UseElementSizeReturn, use_element_size};
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{
    super::terminal_model::terminal_selection::{
        TerminalSelectionHandle, TerminalSelectionMarks, selection_toolbar_top_px,
    },
    terminal_path_selection::TerminalPathSelection,
    terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::shared::ui::{
    button::{Button, ButtonSize, ButtonVariant},
    floating_control::FloatingToolbar,
    lucide_icon::LucideIcon,
};

/// Keeps selection affordances within the terminal area, which ends above the keybar and the
/// software keyboard.
#[component]
pub(in crate::views::terminal) fn TerminalSelectionOverlay() -> impl IntoView {
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let overlay = NodeRef::<html::Div>::new();
    let UseElementSizeReturn {
        height: overlay_height_px,
        ..
    } = use_element_size(overlay);
    let marks_interaction = selection_interaction.clone();
    let marks = Memo::new(move |_| {
        overlay_height_px.track();
        let origin = overlay.get()?.get_bounding_client_rect();
        marks_interaction.selection_marks(origin.left(), origin.top())
    });
    let start = Signal::derive(move || marks.get().and_then(|marks| marks.start));
    let end = Signal::derive(move || marks.get().and_then(|marks| marks.end));

    view! {
        <div node_ref=overlay class="terminal-selection-overlay">
            <Show when=move || selection_interaction.is_selecting()>
                <TerminalSelectionHandleMark handle=start edge="start" />
                <TerminalSelectionHandleMark handle=end edge="end" />
                <TerminalSelectionToolbar marks container_height_px=overlay_height_px />
            </Show>
        </div>
    }
}

#[component]
fn TerminalSelectionHandleMark(
    handle: Signal<Option<TerminalSelectionHandle>>,
    edge: &'static str,
) -> impl IntoView {
    view! {
        <span
            class="terminal-selection-handle"
            data-edge=edge
            aria-hidden="true"
            hidden=move || handle.get().is_none()
            style=move || {
                handle
                    .get()
                    .map(|handle| {
                        format!(
                            "left:{}px;top:{}px;height:{}px",
                            handle.x_px,
                            handle.top_px,
                            handle.height_px,
                        )
                    })
            }
        ></span>
    }
}

#[component]
fn TerminalSelectionToolbar(
    marks: Memo<Option<TerminalSelectionMarks>>,
    container_height_px: Signal<f64>,
) -> impl IntoView {
    let i18n = use_i18n();
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let pending_interaction = selection_interaction.clone();
    let copy_interaction = selection_interaction.clone();
    let path_selection = expect_context::<TerminalPathSelection>();
    let openable_path = path_selection.clone();
    let toolbar = NodeRef::<html::Div>::new();
    let UseElementSizeReturn {
        height: toolbar_height_px,
        ..
    } = use_element_size(toolbar);
    let top_px = move || {
        selection_toolbar_top_px(
            marks.get(),
            toolbar_height_px.get(),
            container_height_px.get(),
        )
    };

    view! {
        <div
            node_ref=toolbar
            class="terminal-selection-toolbar"
            style=move || format!("top:{}px", top_px())
        >
            <FloatingToolbar>
                <Button
                    test_id=test_ids::TERMINAL_COPY_SELECTION.value()
                    size=ButtonSize::Compact
                    variant=ButtonVariant::AccentSubtle
                    aria_label=t_string!(i18n, terminal_controls.copy_selection)
                    disabled=Signal::derive(move || pending_interaction.is_copy_pending())
                    on_click=Callback::new(move |()| copy_interaction.copy_selection())
                >
                    <LucideIcon icon=icondata::LuCopy size=17 />
                    {move || t_string!(i18n, common.copy)}
                </Button>
                <Show when=move || openable_path.is_openable()>
                    <TerminalSelectionOpenButton path_selection=path_selection.clone() />
                </Show>
                <Button
                    test_id=test_ids::TERMINAL_CANCEL_SELECTION.value()
                    size=ButtonSize::Compact
                    variant=ButtonVariant::Ghost
                    aria_label=t_string!(i18n, terminal_controls.cancel_selection)
                    on_click=Callback::new(move |()| selection_interaction.cancel_selection())
                >
                    <LucideIcon icon=icondata::LuX size=17 />
                    {move || t_string!(i18n, common.cancel)}
                </Button>
            </FloatingToolbar>
        </div>
    }
}

#[component]
fn TerminalSelectionOpenButton(path_selection: TerminalPathSelection) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Button
            size=ButtonSize::Compact
            variant=ButtonVariant::Secondary
            aria_label=t_string!(i18n, terminal_paths.open_path)
            on_click=Callback::new(move |()| path_selection.open())
        >
            <LucideIcon icon=icondata::LuExternalLink size=17 />
            {move || t_string!(i18n, terminal_paths.open)}
        </Button>
    }
}
