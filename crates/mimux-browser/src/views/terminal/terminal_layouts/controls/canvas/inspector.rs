use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::terminal_controls::{TerminalControlProjection, TerminalControlTarget};

use super::{super::state::Workspace, move_control, preview::PreviewControl};
use crate::{
    shared::ui::{
        arrow_keys::ArrowKeys,
        card::Card,
        cardinal_direction::{CardinalDirection, DirectionalInputLabels},
        chevron::Chevron,
        dialog::{DialogModal, DialogRoot},
        icon_button::{IconButton, IconButtonTone},
        icon_tile::{IconTile, IconTileSize},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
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
pub(super) fn ControlInspector(
    workspace: Workspace,
    projection: Memo<TerminalControlProjection>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        {move || {
            workspace
                .selected
                .get()
                .map(|target| {
                    view! {
                        <aside
                            class="controls-inspector"
                            aria-label=t_string!(i18n,floating_controls.selected)
                        >
                            <SelectedControl workspace target projection />
                        </aside>
                    }
                })
        }}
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
        <div class="controls-selected-heading">
            <LucideIcon icon=item.icon color=item.color size=20 />
            <strong>{item.label}</strong>
            <IconButton
                aria_label=t_string!(i18n,floating_controls.edit_opacity)
                disabled=Signal::derive(move || workspace.appearance(target).is_none())
                on_click=Callback::new(move |()| {
                    if let Some(appearance) = workspace.appearance(target) {
                        workspace.appearance_request().set(Some(appearance));
                    }
                })
            >
                <LucideIcon icon=icondata::LuBlend size=17 />
            </IconButton>
            <Show when=move || matches!(target, TerminalControlTarget::Action(_))>
                <IconButton
                    aria_label=t_string!(i18n,command_palette.edit_shared_action)
                    on_click=Callback::new(move |()| {
                        if let TerminalControlTarget::Action(id) = target
                            && let Some(action) = workspace
                                .actions()
                                .get_untracked()
                                .and_then(Result::ok)
                                .and_then(|actions| {
                                    actions.into_iter().find(|action| action.id() == id)
                                })
                        {
                            workspace.action_request().set(Some(ActionDialogRequest::Edit(action)));
                        }
                    })
                >
                    <LucideIcon icon=icondata::LuPencil size=17 />
                </IconButton>
            </Show>
            <IconButton
                aria_label=td_string!(
                    i18n.get_locale(),floating_controls.remove,label=workspace.label(target)
                )
                tone=IconButtonTone::Danger
                on_click=Callback::new(move |()| {
                    workspace.edit(|variant| variant.remove(target));
                    workspace.selected.set(None);
                })
            >
                <LucideIcon icon=icondata::LuTrash2 size=17 />
            </IconButton>
        </div>
        <p class="controls-hint">{item.detail}</p>
        <p class="controls-position">
            {move || {
                position
                    .get()
                    .map_or_else(
                        || t_string!(i18n,floating_controls.overflow_selected).to_owned(),
                        |point| format!("X {:.0} / Y {:.0}", point.x(), point.y()),
                    )
            }}
        </p>
        <ArrowKeys
            labels=arrow_keys_labels
            repeat_delay_ms=TERMINAL_KEY_REPEAT_DELAY_MS
            repeat_interval_ms=TERMINAL_KEY_REPEAT_INTERVAL_MS
            disabled=Signal::derive(move || position.get().is_none())
            on_direction_start=Callback::new(move |()| position.get_untracked().is_some())
            on_direction=Callback::new(move |direction| {
                if let Some(point) = position.get_untracked() {
                    let (x, y) = match direction {
                        CardinalDirection::Left => (point.x() - 4.0, point.y()),
                        CardinalDirection::Down => (point.x(), point.y() + 4.0),
                        CardinalDirection::Up => (point.x(), point.y() - 4.0),
                        CardinalDirection::Right => (point.x() + 4.0, point.y()),
                    };
                    move_control(workspace, target, x, y);
                }
            })
            on_direction_end=Callback::new(|()| {})
        />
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
