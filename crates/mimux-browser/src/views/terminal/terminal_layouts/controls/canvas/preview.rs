use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::terminal_controls::{TerminalControlTarget, TerminalControlWidget};

use super::super::state::Workspace;
use crate::{
    shared::ui::{
        arrow_keys::ArrowKeys,
        cardinal_direction::{CardinalDirection, DirectionalInputLabels},
        dpad::Dpad,
        joystick::{Joystick, JoystickAxes},
        lucide_icon::LucideIcon,
    },
    views::terminal::{
        terminal_model::terminal_input::{
            TERMINAL_KEY_REPEAT_DELAY_MS, TERMINAL_KEY_REPEAT_INTERVAL_MS,
        },
        ui::terminal_floating_control_visibility::{
            TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
        },
    },
};

#[component]
pub(super) fn PreviewControl(workspace: Workspace, target: TerminalControlTarget) -> impl IntoView {
    let i18n = use_i18n();
    let item = workspace.presentation(target);
    let interaction = TerminalFloatingControlInteraction::new();
    let opacity_behavior = Memo::new(move |_| workspace.opacity_behavior(target));
    let control = match target {
        TerminalControlTarget::Widget(TerminalControlWidget::ArrowKeys) => {
            view! { <ArrowKeysPreview workspace label=item.label interaction /> }.into_any()
        }
        TerminalControlTarget::Widget(TerminalControlWidget::KeyboardDpad)=>view! {
            <Dpad
                labels=DirectionalInputLabels::new(
                    item.label,
                    t_string!(i18n,terminal_controls.move_up),
                    t_string!(i18n,terminal_controls.move_right),
                    t_string!(i18n,terminal_controls.move_down),
                    t_string!(i18n,terminal_controls.move_left),
                )
                repeat_delay_ms=TERMINAL_KEY_REPEAT_DELAY_MS
                repeat_interval_ms=TERMINAL_KEY_REPEAT_INTERVAL_MS
                on_direction_start=Callback::new(move |()| {
                    interaction.start_interaction();
                    true
                })
                on_direction_end=Callback::new(move |()| interaction.finish_interaction())
                on_direction=Callback::new(move |direction| {
                    let direction = cardinal_direction_label(i18n.get_locale(), direction);
                    workspace
                        .status
                        .set(
                            td_string!(
                                i18n.get_locale(),floating_controls.preview_direction,direction=direction
                            ),
                        );
                })
            />
        }.into_any(),
        TerminalControlTarget::Widget(widget @ (TerminalControlWidget::KeyboardJoystick|TerminalControlWidget::ScrollRoller|TerminalControlWidget::SessionNavigation))=>view! { <JoystickPreview workspace widget label=item.label icon=item.icon interaction /> }.into_any(),
        _=>view! {
            <button
                type="button"
                class="controls-control"
                aria-label=item.label
                title=item.detail
                on:click=move |_| {
                    interaction.pulse_interaction();
                    workspace
                        .status
                        .set(
                            td_string!(
                                i18n.get_locale(),floating_controls.preview_action,label=workspace.label(target)
                            ),
                        );
                }
            >
                <LucideIcon icon=item.icon color=item.color size=22 />
            </button>
        }.into_any(),
    };
    view! {
        <TerminalFloatingControlSurface interaction opacity_behavior>
            {control}
        </TerminalFloatingControlSurface>
    }
}

#[component]
fn JoystickPreview(
    workspace: Workspace,
    widget: TerminalControlWidget,
    label: String,
    icon: icondata::Icon,
    interaction: TerminalFloatingControlInteraction,
) -> impl IntoView {
    let i18n = use_i18n();
    let axes = match widget {
        TerminalControlWidget::ScrollRoller => JoystickAxes::Vertical,
        TerminalControlWidget::SessionNavigation => JoystickAxes::Horizontal,
        _ => JoystickAxes::HorizontalAndVertical,
    };
    view! {
        <Joystick
            axes
            aria_label=label
            ticks_per_second_maximum=if axes == JoystickAxes::Horizontal { 3.0 } else { 24.0 }
            initial_tick_on_engage=true
            on_drive_start=Callback::new(move |()| {
                interaction.start_interaction();
                true
            })
            on_drive_end=Callback::new(move |()| interaction.finish_interaction())
            on_drive=Callback::new(move |direction| {
                let direction = cardinal_direction_label(i18n.get_locale(), direction);
                workspace
                    .status
                    .set(
                        td_string!(
                            i18n.get_locale(), floating_controls.preview_direction, direction = direction
                        ),
                    );
            })
        >
            <LucideIcon icon size=22 />
        </Joystick>
    }
}

fn cardinal_direction_label(locale: Locale, direction: CardinalDirection) -> String {
    match direction {
        CardinalDirection::Up => td_string!(locale, terminal_controls.move_up),
        CardinalDirection::Right => td_string!(locale, terminal_controls.move_right),
        CardinalDirection::Down => td_string!(locale, terminal_controls.move_down),
        CardinalDirection::Left => td_string!(locale, terminal_controls.move_left),
    }
    .to_owned()
}

#[component]
fn ArrowKeysPreview(
    workspace: Workspace,
    label: String,
    interaction: TerminalFloatingControlInteraction,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <ArrowKeys
            labels=DirectionalInputLabels::new(
                label,
                t_string!(i18n,terminal_controls.move_up),
                t_string!(i18n,terminal_controls.move_right),
                t_string!(i18n,terminal_controls.move_down),
                t_string!(i18n,terminal_controls.move_left),
            )
            repeat_delay_ms=TERMINAL_KEY_REPEAT_DELAY_MS
            repeat_interval_ms=TERMINAL_KEY_REPEAT_INTERVAL_MS
            on_direction_start=Callback::new(move |()| {
                interaction.start_interaction();
                true
            })
            on_direction_end=Callback::new(move |()| interaction.finish_interaction())
            on_direction=Callback::new(move |direction| {
                let direction = cardinal_direction_label(i18n.get_locale(), direction);
                workspace
                    .status
                    .set(
                        td_string!(
                            i18n.get_locale(),
                    floating_controls.preview_direction,
                    direction = direction
                        ),
                    );
            })
        />
    }
}
