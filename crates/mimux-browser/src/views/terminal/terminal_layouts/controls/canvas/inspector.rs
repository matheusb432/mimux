use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::terminal_controls::{
    TERMINAL_CONTROLS_MAX, TerminalControlProjection, TerminalControlTarget,
};

use super::{
    super::state::Workspace, CONTROL_NUDGE_STEP_PX, move_control, preview::PreviewControl,
};
use crate::{
    shared::ui::{
        arrow_keys::ArrowKeys,
        button::{Button, ButtonSize, ButtonVariant},
        card::Card,
        cardinal_direction::{CardinalDirection, DirectionalInputLabels},
        chevron::Chevron,
        dialog::{DialogModal, DialogRoot},
        disclosure::{use_disclosure_with_initial, use_presence},
        icon_button::IconButton,
        icon_tile::{IconTile, IconTileSize},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        select::{Select, SelectOption},
        settings_row::SettingsRow,
    },
    views::terminal::{
        terminal_model::terminal_input::{
            TERMINAL_KEY_REPEAT_DELAY_MS, TERMINAL_KEY_REPEAT_INTERVAL_MS,
        },
        ui::shared_action_dialog::ActionDialogRequest,
    },
};

#[component]
pub(super) fn PlacedControls(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let options = Signal::derive(move || {
        std::iter::once(SelectOption::new(
            "",
            t_string!(i18n, floating_controls.selected),
            false,
        ))
        .chain(
            workspace
                .variant()
                .placements()
                .iter()
                .enumerate()
                .map(|(index, placement)| {
                    SelectOption::new(
                        index.to_string(),
                        workspace.label(placement.target()),
                        false,
                    )
                }),
        )
        .collect()
    });
    let selected_value = Signal::derive(move || {
        workspace
            .selected
            .get()
            .and_then(|target| {
                workspace
                    .variant()
                    .placements()
                    .iter()
                    .position(|placement| placement.target() == target)
            })
            .map_or_else(String::new, |index| index.to_string())
    });
    view! {
        <div class="controls-placed-picker">
            <span>
                {t_string!(i18n,floating_controls.placed_controls)}
                <small>
                    {move || {
                        format!(
                            "{} / {TERMINAL_CONTROLS_MAX}",
                            workspace.variant().placements().len(),
                        )
                    }}
                </small>
            </span>
            <Select
                options
                selected_value
                aria_label=Signal::derive(move || {
                    t_string!(i18n,floating_controls.placed_controls).to_owned()
                })
                disabled=Signal::derive(move || workspace.variant().placements().is_empty())
                on_change=Callback::new(move |value: String| {
                    let target = value
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| {
                            workspace
                                .variant()
                                .placements()
                                .get(index)
                                .map(|placement| placement.target())
                        });
                    workspace.preview.set(false);
                    workspace.selected.set(target);
                })
            />
        </div>
    }
}

#[component]
pub(super) fn ControlInspector(
    workspace: Workspace,
    projection: Memo<TerminalControlProjection>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <aside class="controls-inspector" aria-label=t_string!(i18n,floating_controls.selected)>
            {move || {
                workspace
                    .selected
                    .get()
                    .map_or_else(
                        || {
                            view! {
                                <p class="controls-edit-guidance">
                                    {t_string!(i18n,floating_controls.edit_hint)}
                                </p>
                            }
                                .into_any()
                        },
                        |target| {
                            view! { <SelectedControl workspace target projection /> }.into_any()
                        },
                    )
            }}
        </aside>
    }
}
#[component]
fn SelectedControl(
    workspace: Workspace,
    target: TerminalControlTarget,
    projection: Memo<TerminalControlProjection>,
) -> impl IntoView {
    let i18n = use_i18n();
    let item = workspace.presentation(target);
    let arrow_keys_labels = DirectionalInputLabels::new(
        td_string!(
            i18n.get_locale(),
            floating_controls.move_control,
            label = item.label.as_str()
        ),
        t_string!(i18n, terminal_controls.move_up),
        t_string!(i18n, terminal_controls.move_right),
        t_string!(i18n, terminal_controls.move_down),
        t_string!(i18n, terminal_controls.move_left),
    );
    let position = Memo::new(move |_| {
        projection
            .get()
            .visible()
            .iter()
            .find(|placement| placement.target() == target)
            .map(|placement| placement.point())
    });
    view! {
        <div class="controls-selected-row">
            <p class="controls-position">
                {move || {
                    position
                        .get()
                        .map_or_else(
                            || String::from("—"),
                            |point| format!("X {:.0}\nY {:.0}", point.x(), point.y()),
                        )
                }}
            </p>
            <ArrowKeys
                labels=arrow_keys_labels
                repeat_delay_ms=TERMINAL_KEY_REPEAT_DELAY_MS
                repeat_interval_ms=TERMINAL_KEY_REPEAT_INTERVAL_MS
                disabled=Signal::derive(move || position.get().is_none())
                on_direction_start=Callback::new(move |()| position.get_untracked().is_some())
                on_direction=Callback::new(move |direction: CardinalDirection| {
                    if let Some(point) = position.get_untracked() {
                        let (dx, dy) = direction.offset(CONTROL_NUDGE_STEP_PX);
                        move_control(workspace, target, point.x() + dx, point.y() + dy);
                    }
                })
                on_direction_end=Callback::new(|()| {})
            />
            <ControlOptions workspace target />
        </div>
        <Show when=move || position.get().is_none()>
            <p class="controls-overflow-hint">
                {t_string!(i18n,floating_controls.overflow_selected)}
            </p>
        </Show>
    }
}

#[component]
fn ControlOptions(workspace: Workspace, target: TerminalControlTarget) -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    let menu_open = move || disclosure.is_open();
    let menu_present = use_presence(menu_open);
    view! {
        <div
            class="controls-selected-options"
            node_ref=disclosure.container_ref()
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <IconButton
                node_ref=disclosure.trigger_ref()
                aria_label=t_string!(i18n,common.settings)
                aria_expanded=Signal::derive(move || disclosure.is_open())
                on_click=Callback::new(move |()| disclosure.toggle())
            >
                <LucideIcon icon=icondata::LuSettings2 size=20 />
            </IconButton>
            <Show when=move || menu_present.get()>
                <div
                    inert=move || !menu_open()
                    class="controls-selected-options-panel"
                    role="group"
                    aria-label=workspace.label(target)
                >
                    <strong>{workspace.label(target)}</strong>
                    <p>{workspace.presentation(target).detail}</p>
                    <Button
                        size=ButtonSize::Compact
                        variant=ButtonVariant::Secondary
                        disabled=Signal::derive(move || workspace.appearance(target).is_none())
                        on_click=Callback::new(move |()| {
                            if let Some(appearance) = workspace.appearance(target) {
                                disclosure.close_and_focus_trigger();
                                workspace.appearance_request().set(Some(appearance));
                            }
                        })
                    >
                        <LucideIcon icon=icondata::LuBlend size=17 />
                        {t_string!(i18n,floating_controls.edit_opacity)}
                    </Button>
                    <Show when=move || matches!(target, TerminalControlTarget::Action(_))>
                        <Button
                            size=ButtonSize::Compact
                            variant=ButtonVariant::Secondary
                            on_click=Callback::new(move |()| {
                                if let TerminalControlTarget::Action(id) = target
                                    && let Some(action) = workspace
                                        .actions()
                                        .get_untracked()
                                        .and_then(Result::ok)
                                        .and_then(|actions| actions.find_supported(id).cloned())
                                {
                                    disclosure.close_and_focus_trigger();
                                    workspace
                                        .action_request()
                                        .set(Some(ActionDialogRequest::Edit(action)));
                                }
                            })
                        >
                            <LucideIcon icon=icondata::LuPencil size=17 />
                            {t_string!(i18n,command_palette.edit_shared_action)}
                        </Button>
                    </Show>
                    <Button
                        size=ButtonSize::Compact
                        variant=ButtonVariant::Danger
                        on_click=Callback::new(move |()| {
                            disclosure.close();
                            workspace.edit(|variant| variant.remove(target));
                            workspace.selected.set(None);
                        })
                    >
                        <LucideIcon icon=icondata::LuTrash2 size=17 />
                        {td_string!(
                            i18n.get_locale(),floating_controls.remove,label=workspace.label(target)
                        )}
                    </Button>
                </div>
            </Show>
        </div>
    }
}
#[component]
pub(super) fn OverflowControls(
    workspace: Workspace,
    projection: Memo<TerminalControlProjection>,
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
                {move || {
                    let targets = projection.get().overflow().to_vec();
                    if workspace.preview.get() {
                        view! {
                            <div class="controls-overflow-items">
                                {targets
                                    .into_iter()
                                    .map(|target| {
                                        view! {
                                            <div class="controls-overflow-preview">
                                                <PreviewControl workspace target />
                                                <span>{workspace.label(target)}</span>
                                            </div>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        }
                            .into_any()
                    } else {
                        view! {
                            <Card>
                                {targets
                                    .into_iter()
                                    .map(|target| {
                                        let item = workspace.presentation(target);
                                        let label = StoredValue::new(item.label);
                                        view! {
                                            <SettingsRow
                                                aria_label=label.get_value()
                                                on_click=Callback::new(move |()| {
                                                    workspace.selected.set(Some(target));
                                                    overflow_open.set(false);
                                                })
                                            >
                                                <IconTile size=IconTileSize::Compact>
                                                    <LucideIcon icon=item.icon color=item.color size=18 />
                                                </IconTile>
                                                <ListItemText>
                                                    <span>{label.get_value()}</span>
                                                </ListItemText>
                                                <Chevron />
                                            </SettingsRow>
                                        }
                                    })
                                    .collect_view()}
                            </Card>
                        }
                            .into_any()
                    }
                }}
            </DialogModal>
        </DialogRoot>
    }
}
