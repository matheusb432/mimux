use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::use_i18n;
use mimux_models::{ProfileName, ProjectAppearance, ProjectId};
use mimux_ui_contracts::test_ids;

use super::{
    ProfileProjectsEditorState,
    use_project_gesture::{ProjectReorder, use_project_gesture},
};
use crate::{
    shared::ui::{
        disclosure::use_disclosure_with_initial,
        icon_button::IconButton,
        list_item_text::{ListItemText, ListItemTextPresentation},
        lucide_icon::LucideIcon,
        reorderable_list_item::{ReorderableListItem, ReorderableListPlacement},
        settings_row::{SettingsRow, SettingsRowPresentation},
    },
    views::projects::project_appearance::ProjectAppearanceMark,
};

#[component]
#[expect(
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    reason = "Leptos props own row identity; composed markup keeps swipe, identity, and menu in one presentation boundary"
)]
pub(super) fn ProfileProjectRow(
    state: ProfileProjectsEditorState,
    profile_name: ProfileName,
    project_id: ProjectId,
    path: String,
    appearance: Option<ProjectAppearance>,
    selected: bool,
    pending: Signal<bool>,
    reorder: ProjectReorder,
) -> impl IntoView {
    let preview = reorder.preview;
    let animate_placement = Memo::new(move |_| preview.with(Option::is_none));
    let i18n = use_i18n();
    let id = StoredValue::new(project_id.clone());
    let position = Memo::new(move |_| state.project_position(&id.get_value()));
    let placement = Memo::new(move |_| {
        state.draft.with(|draft| {
            let ids = draft.as_ref()?.project_ids();
            ReorderableListPlacement::try_new(position.get()?, ids.len())
        })
    });
    let disclosure = use_disclosure_with_initial(false);
    let row = disclosure.container_ref();
    let gesture = use_project_gesture(
        row,
        state,
        project_id.clone(),
        selected,
        pending,
        disclosure,
        reorder,
    );
    let menu_id = StoredValue::new(format!("profile-project-actions-{}", project_id.as_ref()));
    let test_id = test_ids::profile_project_option(project_id.as_ref());
    let drag_label = td_string!(
        i18n.get_locale(),
        profile_projects.drag,
        project_id = project_id.as_ref()
    );
    let menu_label = td_string!(
        i18n.get_locale(),
        profile_projects.actions,
        project_id = project_id.as_ref()
    );
    let action_label = if selected {
        td_string!(
            i18n.get_locale(),
            profile_projects.remove_from,
            project_id = project_id.as_ref(),
            profile_name = profile_name.as_str()
        )
    } else {
        td_string!(
            i18n.get_locale(),
            profile_projects.add_to,
            project_id = project_id.as_ref(),
            profile_name = profile_name.as_str()
        )
    };
    view! {
        <ReorderableListItem placement test_id animate=animate_placement>
            <div
                node_ref=row
                class="profile-project-row"
                data-reordering=move || (!animate_placement.get()).then_some("true")
                data-membership=if selected { "selected" } else { "available" }
                data-dragging=move || gesture.dragging().then_some("true")
                data-menu-open=move || disclosure.is_open().then_some("true")
                style=move || {
                    let offset = if gesture.dragging() {
                        gesture.active.get().map_or(0.0, |active| active.delta_y)
                    } else {
                        preview
                            .get()
                            .zip(position.get())
                            .map_or(0.0, |(preview, position)| preview.offset(position))
                    };
                    format!("transform:translate3d(0,{offset}px,0)")
                }
                on:contextmenu=move |event| event.prevent_default()
                on:keydown=move |event| {
                    disclosure.close_on_escape(&event);
                    if event.key() == "Escape" {
                        gesture.cancel.run(());
                    }
                }
            >
                <div class="profile-project-swipe-viewport">
                    <button
                        type="button"
                        class="profile-project-row-action"
                        data-action=if selected { "remove" } else { "add" }
                        data-armed=move || gesture.armed().then_some("true")
                        data-swiping=move || {
                            gesture
                                .active
                                .with(|active| {
                                    active
                                        .is_some_and(|active| {
                                            active.motion == super::project_gesture::Motion::Swipe
                                        })
                                })
                                .then_some("true")
                        }
                        data-visible=move || (gesture.offset() != 0.0).then_some("true")
                        style=move || {
                            let width = if gesture.armed() {
                                gesture
                                    .displayed
                                    .with(|active| active.map_or(44.0, |active| active.width - 8.0))
                            } else {
                                (gesture.offset().abs() - 8.0).max(44.0)
                            };
                            format!("--profile-project-action-width:{width}px")
                        }
                        aria-label=action_label
                        tabindex=move || if gesture.offset() == 0.0 { -1 } else { 0 }
                        disabled=move || pending.get() || (!selected && !state.can_add())
                        on:click=move |_| gesture.commit.run(())
                    >
                        <span class="profile-project-action-icon">
                            <LucideIcon
                                icon=if selected { icondata::LuTrash2 } else { icondata::LuPlus }
                                size=22
                            />
                        </span>
                    </button>
                    <div
                        class="profile-project-row-surface"
                        node_ref=gesture.surface
                        data-armed=move || gesture.armed().then_some("true")
                        data-swiping=move || gesture.active.get().is_some().then_some("true")
                        style=move || {
                            let offset = gesture
                                .displayed
                                .get()
                                .filter(|active| active.armed())
                                .map_or_else(
                                    || gesture.offset(),
                                    |active| active.offset.signum() * active.width,
                                );
                            format!("transform:translate3d({offset}px,0,0)")
                        }
                        on:pointerdown=move |event| gesture.start.run(event)
                    >
                        {if selected {
                            view! {
                                <button
                                    type="button"
                                    class="profile-project-drag-handle"
                                    aria-label=drag_label
                                    disabled=move || pending.get()
                                >
                                    <LucideIcon icon=icondata::LuGripVertical size=20 />
                                </button>
                            }
                                .into_any()
                        } else {
                            view! {
                                <span class="profile-project-drag-placeholder" aria-hidden="true">
                                    <LucideIcon icon=icondata::LuGripVertical size=20 />
                                </span>
                            }
                                .into_any()
                        }}
                        <span class="profile-project-position" aria-hidden="true">
                            {move || {
                                position
                                    .get()
                                    .map(|position| {
                                        preview
                                            .get()
                                            .map_or(position, |preview| preview.position(position))
                                            .saturating_add(1)
                                    })
                            }}
                        </span>
                        {appearance
                            .map(|appearance| {
                                view! { <ProjectAppearanceMark appearance size=20 /> }
                            })}
                        <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                            <span>{project_id.to_string()}</span>
                            <span>{path}</span>
                        </ListItemText>
                        <div
                            class="profile-project-menu-trigger"
                            style:visibility=move || {
                                if gesture.offset() != 0.0 || gesture.dragging() {
                                    "hidden"
                                } else {
                                    "visible"
                                }
                            }
                        >
                            <IconButton
                                node_ref=disclosure.trigger_ref()
                                aria_label=menu_label
                                aria_controls=menu_id.get_value()
                                aria_expanded=Signal::derive(move || disclosure.is_open())
                                disabled=pending
                                on_click=Callback::new(move |()| disclosure.toggle())
                            >
                                <LucideIcon icon=icondata::LuEllipsisVertical size=20 />
                            </IconButton>
                        </div>
                    </div>
                </div>
                <Show when=move || disclosure.is_open() && !pending.get()>
                    <div id=menu_id.get_value() class="profile-project-menu" role="menu">
                        {if selected {
                            view! {
                                <SelectedProjectMenu state disclosure project_id=id.get_value() />
                            }
                                .into_any()
                        } else {
                            view! {
                                <AvailableProjectMenu state disclosure project_id=id.get_value() />
                            }
                                .into_any()
                        }}
                    </div>
                </Show>
            </div>
        </ReorderableListItem>
    }
}

#[component]
fn SelectedProjectMenu(
    state: ProfileProjectsEditorState,
    disclosure: crate::shared::ui::disclosure::Disclosure,
    project_id: ProjectId,
) -> impl IntoView {
    let i18n = use_i18n();
    let position_project_id = project_id.clone();
    let at_start = Signal::derive(move || state.project_position(&position_project_id) == Some(0));
    let end_project_id = project_id.clone();
    let at_end = Signal::derive(move || {
        let project_ids = state.project_ids();
        project_ids
            .iter()
            .position(|candidate| candidate == &end_project_id)
            .is_some_and(|position| position.saturating_add(1) == project_ids.len())
    });
    let project_id_for_end = project_id.clone();
    let project_id_for_start = project_id.clone();
    let project_id_for_remove = project_id.clone();
    let move_to_end_label = td_string!(i18n.get_locale(), profile_projects.move_to_end);
    let move_to_start_label = td_string!(i18n.get_locale(), profile_projects.move_to_start);
    let remove_label = td_string!(i18n.get_locale(), profile_projects.remove);

    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            role="menuitem"
            disabled=at_end
            on_click=Callback::new(move |()| {
                disclosure.close_and_focus_trigger();
                let _ = state.move_to_end(&project_id_for_end);
            })
        >
            {move_to_end_label}
        </SettingsRow>
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            role="menuitem"
            disabled=at_start
            on_click=Callback::new(move |()| {
                disclosure.close_and_focus_trigger();
                let _ = state.move_to_start(&project_id_for_start);
            })
        >
            {move_to_start_label}
        </SettingsRow>
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            role="menuitem"
            on_click=Callback::new(move |()| {
                disclosure.close();
                let _ = state.remove(&project_id_for_remove);
            })
        >
            <span class="text-danger">{remove_label}</span>
        </SettingsRow>
    }
}

#[component]
fn AvailableProjectMenu(
    state: ProfileProjectsEditorState,
    disclosure: crate::shared::ui::disclosure::Disclosure,
    project_id: ProjectId,
) -> impl IntoView {
    let i18n = use_i18n();
    let project_id_for_add = project_id.clone();
    let add_label = td_string!(i18n.get_locale(), profile_projects.add);
    view! {
        <SettingsRow
            presentation=SettingsRowPresentation::CompactMenu
            role="menuitem"
            disabled=Signal::derive(move || !state.can_add())
            on_click=Callback::new(move |()| {
                disclosure.close();
                let _ = state.add(project_id_for_add.clone());
            })
        >
            {add_label}
        </SettingsRow>
    }
}
