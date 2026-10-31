use mimux_models::terminal_controls::TerminalControlAppearanceCatalog;
pub(crate) mod presentation;

use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use leptos_use_element_bounding::{UseElementBoundingReturn, use_element_bounding};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    TerminalAction, TerminalActionDefinition, TerminalBuiltInAction,
    terminal_controls::{
        TerminalControlAppearance, TerminalControlFrame, TerminalControlOpacityBehavior,
        TerminalControlProjection, TerminalControlTarget, TerminalControlWidget,
    },
};
use mimux_wire::terminal::input::TerminalModifier;

use super::{
    terminal_actions::{TerminalActionHandlers, api::query::use_list_terminal_actions},
    terminal_layouts::{
        api::use_effective_terminal_layout,
        controls::api::{use_control_appearances, use_controls},
    },
    terminal_state::TerminalSessionsContext,
    ui::{
        terminal_arrow_keys::TerminalArrowKeys,
        terminal_command_palette::TerminalCommandPalette,
        terminal_floating_control_visibility::{
            TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
        },
        terminal_keyboard_dpad::TerminalKeyboardDpad,
        terminal_keyboard_joystick::TerminalKeyboardJoystick,
        terminal_navigation_joystick::TerminalNavigationJoystick,
        terminal_quick_read::TerminalQuickRead,
        terminal_scroll_joystick::TerminalScrollJoystick,
        terminal_selection_interaction::TerminalSelectionInteraction,
    },
};
use crate::shared::{
    grpc::RequestError,
    keyboard_viewport::SoftwareKeyboardContext,
    ui::{
        button::{Button, ButtonSize},
        dialog::{DialogModal, DialogRoot},
        lucide_icon::LucideIcon,
    },
};

#[component]
pub(super) fn TerminalFloatingControls() -> impl IntoView {
    let i18n = use_i18n();
    let controls = use_controls();
    let appearances = use_control_appearances();
    let layout = use_effective_terminal_layout();
    let keyboard = expect_context::<SoftwareKeyboardContext>();
    let selection = expect_context::<TerminalSelectionInteraction>();
    let actions = use_list_terminal_actions();
    let overlay = NodeRef::<html::Div>::new();
    let UseElementBoundingReturn { width, height, .. } = use_element_bounding(overlay);
    let projection = Memo::new(move |_| {
        let frame = TerminalControlFrame::try_new(width.get(), height.get()).ok()?;
        let id = layout.get()?.configuration().controls_id();
        controls
            .get()?
            .ok()?
            .into_iter()
            .find(|controls| controls.id() == id)
            .map(|controls| {
                controls
                    .variants()
                    .variant(keyboard.shown.get())
                    .project(frame)
            })
    });
    let overflow_open = RwSignal::new(false);
    view! {
        <div
            node_ref=overlay
            class="terminal-controls-overlay"
            data-keyboard-shown=move || keyboard.shown.get().to_string()
        >
            <Show when=move || !selection.is_selecting()>
                <For
                    each=move || {
                        projection
                            .get()
                            .map(|projection| {
                                projection
                                    .visible()
                                    .iter()
                                    .map(|placement| placement.target())
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default()
                    }
                    key=|target| *target
                    let:target
                >
                    <PlacedControl target projection actions appearances />
                </For>
                <Show when=move || {
                    projection.get().is_some_and(|projection| !projection.overflow().is_empty())
                }>
                    <button
                        type="button"
                        class="controls-control terminal-control-node"
                        aria-label=t_string!(i18n,floating_controls.overflow)
                        style=move || {
                            projection
                                .get()
                                .map(|projection| {
                                    format!(
                                        "left:{}px;top:{}px",
                                        projection.overflow_point().x(),
                                        projection.overflow_point().y(),
                                    )
                                })
                        }
                        on:click=move |_| overflow_open.set(true)
                    >
                        <LucideIcon icon=icondata::LuEllipsis size=22 />
                    </button>
                </Show>
                <Show when=move || {
                    controls.get().is_some_and(|result| result.is_err())
                        || appearances.get().is_some_and(|result| result.is_err())
                }>
                    <div class="terminal-control-node terminal-control-overflow-anchor">
                        <Button
                            size=ButtonSize::Compact
                            on_click=Callback::new(move |()| {
                                controls.refetch();
                                appearances.refetch();
                            })
                        >
                            {t_string!(i18n,common.retry)}
                        </Button>
                    </div>
                </Show>
            </Show>
        </div>
        <OverflowControls projection actions appearances overflow_open />
    }
}
#[component]
fn RuntimeControl(
    target: TerminalControlTarget,
    actions: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    opacity_behavior: Memo<TerminalControlOpacityBehavior>,
) -> impl IntoView {
    match target {
        TerminalControlTarget::Widget(widget) => match widget {
            TerminalControlWidget::KeyboardJoystick => {
                view! { <TerminalKeyboardJoystick opacity_behavior /> }.into_any()
            }
            TerminalControlWidget::SessionNavigation => {
                view! { <TerminalNavigationJoystick opacity_behavior /> }.into_any()
            }
            TerminalControlWidget::KeyboardDpad => {
                view! { <TerminalKeyboardDpad opacity_behavior /> }.into_any()
            }
            TerminalControlWidget::ArrowKeys => {
                view! { <TerminalArrowKeys opacity_behavior /> }.into_any()
            }
            TerminalControlWidget::ScrollRoller => {
                view! { <TerminalScrollJoystick opacity_behavior /> }.into_any()
            }
            TerminalControlWidget::CommandMenu => {
                view! { <TerminalCommandPalette opacity_behavior /> }.into_any()
            }
            TerminalControlWidget::QuickRead => {
                view! { <TerminalQuickRead opacity_behavior /> }.into_any()
            }
        },
        TerminalControlTarget::Action(id) => {
            let action = Signal::derive(move || {
                actions
                    .get()
                    .and_then(Result::ok)
                    .and_then(|actions| actions.into_iter().find(|action| action.id() == id))
            });
            view! { <RuntimeAction action target actions opacity_behavior /> }.into_any()
        }
    }
}
#[component]
fn RuntimeAction(
    action: Signal<Option<TerminalAction>>,
    target: TerminalControlTarget,
    actions: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    opacity_behavior: Memo<TerminalControlOpacityBehavior>,
) -> impl IntoView {
    let i18n = use_i18n();
    let handlers = expect_context::<TerminalActionHandlers>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let pressed = Signal::derive(move || {
        let modifier = match action.get()?.definition() {
            TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Control) => {
                TerminalModifier::Ctrl
            }
            TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Alt) => TerminalModifier::Alt,
            _ => return None,
        };
        Some((sessions.armed_modifier.get() == Some(modifier)).to_string())
    });
    let interaction = TerminalFloatingControlInteraction::new();
    let item = Memo::new(move |_| control_presentation(target, i18n.get_locale(), actions));
    let disabled = Signal::derive(move || {
        action
            .get()
            .is_none_or(|action| !handlers.is_available(action))
    });
    view! {
        <TerminalFloatingControlSurface interaction opacity_behavior disabled>
            <button
                type="button"
                class="controls-control"
                aria-label=move || item.get().label
                title=move || item.get().detail
                aria-pressed=move || pressed.get()
                disabled=move || disabled.get()
                on:mousedown=|event| event.prevent_default()
                on:click=move |_| {
                    if let Some(action) = action.get_untracked() {
                        interaction.pulse_interaction();
                        handlers.activate(action);
                    }
                }
            >
                {move || {
                    let item = item.get();
                    view! { <LucideIcon icon=item.icon color=item.color size=22 /> }
                }}
            </button>
        </TerminalFloatingControlSurface>
    }
}

#[component]
fn OverflowControls(
    projection: Memo<Option<TerminalControlProjection>>,
    actions: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    appearances: LocalResource<Result<TerminalControlAppearanceCatalog, RequestError>>,
    overflow_open: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <DialogRoot open=overflow_open>
            <DialogModal
                title=t_string!(i18n,floating_controls.overflow)
                description=t_string!(i18n,floating_controls.overflow_hint)
                close_label=t_string!(i18n,common.close)
            >
                <For
                    each=move || {
                        projection
                            .get()
                            .map(|projection| projection.overflow().to_vec())
                            .unwrap_or_default()
                    }
                    key=|target| *target
                    let:target
                >
                    <div class="controls-overflow-preview">
                        <RuntimeControl
                            target
                            actions
                            opacity_behavior=control_opacity_behavior(target, appearances)
                        />
                        <span>
                            {move || {
                                control_presentation(target, i18n.get_locale(), actions).label
                            }}
                        </span>
                    </div>
                </For>
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn PlacedControl(
    target: TerminalControlTarget,
    projection: Memo<Option<TerminalControlProjection>>,
    actions: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    appearances: LocalResource<Result<TerminalControlAppearanceCatalog, RequestError>>,
) -> impl IntoView {
    view! {
        <div
            class="terminal-control-node"
            style=move || {
                projection
                    .get()
                    .and_then(|projection| {
                        projection
                            .visible()
                            .iter()
                            .find(|placement| placement.target() == target)
                            .copied()
                    })
                    .map(|placement| {
                        let footprint = target.footprint();
                        format!(
                            "left:{}px;top:{}px;width:{}px;height:{}px",
                            placement.point().x(),
                            placement.point().y(),
                            footprint.width(),
                            footprint.height(),
                        )
                    })
            }
        >
            <RuntimeControl
                target
                actions
                opacity_behavior=control_opacity_behavior(target, appearances)
            />
        </div>
    }
}

fn control_opacity_behavior(
    target: TerminalControlTarget,
    appearances: LocalResource<Result<TerminalControlAppearanceCatalog, RequestError>>,
) -> Memo<TerminalControlOpacityBehavior> {
    Memo::new(move |_| {
        appearances
            .get()
            .and_then(Result::ok)
            .and_then(|appearances| {
                appearances
                    .into_iter()
                    .find(|appearance| appearance.target() == target)
            })
            .map_or_else(
                || target.default_opacity_behavior(),
                TerminalControlAppearance::opacity_behavior,
            )
    })
}

fn control_presentation(
    target: TerminalControlTarget,
    locale: Locale,
    actions: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
) -> presentation::ControlPresentation {
    presentation::presentation(
        target,
        locale,
        &actions.get().and_then(Result::ok).unwrap_or_default(),
    )
}
