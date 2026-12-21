use leptos::{html, prelude::*};
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{
    delete_project_error_message, list_projects_error_message, pause_project_error_message,
    resume_project_error_message, set_project_appearance_error_message,
    update_project_error_message, use_i18n,
};
use mimux_models::{
    Project, ProjectChanges, ProjectId, ProjectUpdateWarnings, project::metadata::ProjectMetadata,
};
use mimux_ui_contracts::test_ids;

use super::{
    project_appearance::{ProjectAppearanceEditor, ProjectAppearanceEditorState},
    project_detail_tour,
    project_form::{PROJECT_METADATA_FORM_ID, ProjectForm, ProjectFormMode},
    project_update_confirmation::ProjectUpdateConfirmation,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize, ButtonType, ButtonVariant},
            dialog::{
                ConfirmationDialog, ConfirmationDialogContent, ConfirmationDialogTrigger,
                ConfirmationDialogTriggerPresentation, DialogActions,
            },
            eyebrow::Eyebrow,
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            select::{Select, SelectOption},
            status_state::{StatusState, StatusStateVariant},
            tab_rail::{
                TabRail, TabRailItem, TabRailItemTrigger, TabRailLabel, TabRailPresentation,
            },
            toggle::Toggle,
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::projects::api::{
        SetProjectAppearance, UpdateProject,
        query::{invalidate_project_queries, use_get_project},
        unacknowledged_warnings, use_delete_project, use_pause_project, use_resume_project,
        use_set_project_appearance, use_update_project,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProjectEditorTab {
    Terminal,
    Details,
    Appearance,
}

#[component]
pub(crate) fn ProjectDetailView() -> impl IntoView {
    let app_navigation = use_app_navigation();
    let i18n = use_i18n();
    let params = use_params_map();
    let project_id = params.with(|params| {
        params
            .get("project_id")
            .and_then(|project_id| ProjectId::try_new(project_id.clone()).ok())
    });
    let title = project_id.as_ref().map_or_else(
        || t_string!(i18n, project_overview.title).to_owned(),
        ToString::to_string,
    );
    RoutedAppBarController::expect().configure(RoutedAppBarConfig::new(
        title,
        t_string!(i18n, project_detail.back_to_projects),
        Callback::new(move |()| app_navigation.terminal.picker()),
    ));

    match project_id {
        Some(project_id) => view! { <ProjectDetail project_id /> }.into_any(),
        None => view! { <ProjectNotFound /> }.into_any(),
    }
}

#[component]
pub(crate) fn ProjectDetail(project_id: ProjectId) -> impl IntoView {
    let i18n = use_i18n();
    let project_resource = use_get_project(project_id);
    // Invalidation republishes the cached value before fetching; it must not reset the form.
    let project_resource = Memo::new(move |_| project_resource.get());
    let active_tab = RwSignal::new(ProjectEditorTab::Details);

    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, project_overview.loading)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match project_resource.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    let message = report_request_error(
                        "loading projects failed",
                        i18n.get_locale(),
                        &error,
                        list_projects_error_message,
                    );
                    let action: Children = Box::new(move || {
                        view! {
                            <Button
                                variant=ButtonVariant::AccentSubtle
                                size=ButtonSize::Compact
                                on_click=Callback::new(move |()| invalidate_project_queries())
                            >
                                {t_string!(i18n, project_overview.retry)}
                            </Button>
                        }
                            .into_any()
                    });
                    view! {
                        <StatusState
                            message
                            action=Some(action)
                            variant=StatusStateVariant::Error
                        />
                    }
                        .into_any()
                }
                Some(Ok(project)) => {
                    view! { <ProjectDetailContent project active_tab /> }.into_any()
                }
            }}
        </Transition>
    }
}

#[component]
fn ProjectDetailContent(project: Project, active_tab: RwSignal<ProjectEditorTab>) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let editor_scroll = NodeRef::<html::Div>::new();
    let select_tab = Callback::new(move |tab: ProjectEditorTab| {
        active_tab.set(tab);
        if let Some(body) = editor_scroll.get_untracked() {
            body.set_scroll_top(0);
        }
    });
    let project_id = project.id().clone();
    let project_name = project.display_name().to_string();
    let project_deleted = RwSignal::new(false);
    let metadata_dirty = RwSignal::new(false);
    let appearance_state = ProjectAppearanceEditorState::new(project.appearance().clone());
    use_unsaved_changes(move || {
        !project_deleted.get() && (metadata_dirty.get() || appearance_state.is_dirty())
    });

    let pending_update = RwSignal::new(None::<UpdateProject>);
    let update_warnings = RwSignal::new(ProjectUpdateWarnings::default());
    let update_confirmation_open = RwSignal::new(false);
    let current_metadata = StoredValue::new(ProjectMetadata::from(&project));
    let pending_metadata = Signal::derive(move || {
        pending_update.get().map(|update| {
            current_metadata
                .get_value()
                .with_changes(update.changes().clone())
        })
    });
    let previous_project_name = project_name.clone();
    let update_project = use_update_project(move |result| match result {
        Ok(()) => {
            update_confirmation_open.set(false);
            metadata_dirty.set(false);
            let updated_project_name = pending_metadata.get_untracked().map_or_else(
                || previous_project_name.clone(),
                |metadata| metadata.display_name.to_string(),
            );
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                project_detail.updated,
                project_name = updated_project_name.as_str()
            ));
        }
        Err(error) => {
            if let Some(warnings) = unacknowledged_warnings(&error) {
                update_warnings.set(warnings);
                update_confirmation_open.set(true);
                return;
            }
            update_confirmation_open.set(false);
            toasts.error(report_request_error(
                "updating a project failed",
                i18n.get_locale_untracked(),
                &error,
                update_project_error_message,
            ));
        }
    });
    let confirm_update = Callback::new(move |()| {
        if let Some(update) = pending_update.get_untracked() {
            update_project.dispatch_local(update.acknowledging(update_warnings.get_untracked()));
        }
    });

    let appearance_project_name = project_name.clone();
    let set_project_appearance = use_set_project_appearance(move |result| match result {
        Ok(()) => {
            appearance_state.mark_saved();
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                project_appearance.updated,
                project_name = appearance_project_name.as_str()
            ));
        }
        Err(error) => {
            toasts.error(report_request_error(
                "updating project appearance failed",
                i18n.get_locale_untracked(),
                &error,
                set_project_appearance_error_message,
            ));
        }
    });

    let paused_project_name = project_name.clone();
    let pause_project = use_pause_project(move |result| match result {
        Ok(()) => toasts.success(td_string!(
            i18n.get_locale_untracked(),
            project_detail.paused_project,
            project_name = paused_project_name.as_str()
        )),
        Err(error) => {
            toasts.error(report_request_error(
                "pausing a project failed",
                i18n.get_locale_untracked(),
                &error,
                pause_project_error_message,
            ));
        }
    });

    let resumed_project_name = project_name.clone();
    let resume_project = use_resume_project(move |result| match result {
        Ok(()) => toasts.success(td_string!(
            i18n.get_locale_untracked(),
            project_detail.resumed_project,
            project_name = resumed_project_name.as_str()
        )),
        Err(error) => {
            toasts.error(report_request_error(
                "resuming a project failed",
                i18n.get_locale_untracked(),
                &error,
                resume_project_error_message,
            ));
        }
    });

    let deleted_project_name = project_name.clone();
    let delete_project = use_delete_project(move |result| match result {
        Ok(()) => {
            project_deleted.try_set(true);
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                project_detail.deleted,
                project_name = deleted_project_name.as_str()
            ));
            app_navigation.terminal.picker();
        }
        Err(error) => {
            toasts.error(report_request_error(
                "deleting a project failed",
                i18n.get_locale_untracked(),
                &error,
                delete_project_error_message,
            ));
        }
    });

    let project_id_for_update = project_id.clone();
    let project_id_for_appearance = project_id.clone();
    let appearance_editor_project_id = project_id.clone();
    let appearance_project_name = project.display_name().clone();
    let appearance_session_name = project.mux_session_name().clone();
    let project_id_for_pause = RwSignal::new(project_id.clone());
    let project_id_for_resume = RwSignal::new(project_id.clone());
    let project_id_for_delete = RwSignal::new(project_id);
    let active = project.is_active();
    let managed = project.status().is_managed();
    let active_hint = StoredValue::new(if active {
        t_string!(i18n, project_detail.active_hint).to_owned()
    } else if managed {
        t_string!(i18n, project_detail.paused_hint).to_owned()
    } else {
        t_string!(i18n, project_detail.unmanaged_hint).to_owned()
    });
    let app_bar_title = project.display_name().to_string();
    let pause_dialog_project_name = project_name.clone();
    let delete_dialog_project_name = project_name;
    let pause_confirmation_open = RwSignal::new(false);
    let active_pending =
        Signal::derive(move || pause_project.pending().get() || resume_project.pending().get());
    // An unmanaged project returns through `mimux project manage`, not a resume.
    let active_disabled = Signal::derive(move || !managed || active_pending.get());
    let metadata_save_disabled =
        Signal::derive(move || !metadata_dirty.get() || update_project.pending().get());
    let appearance_save_disabled = Signal::derive(move || {
        !appearance_state.is_dirty() || set_project_appearance.pending().get()
    });
    let save_appearance = Callback::new(move |()| {
        set_project_appearance.dispatch_local(SetProjectAppearance {
            project_id: project_id_for_appearance.clone(),
            appearance: appearance_state.snapshot(),
        });
    });
    let app_bar_action = ViewFn::from(move || match active_tab.get() {
        ProjectEditorTab::Terminal | ProjectEditorTab::Details => view! {
            <IconButton
                variant=IconButtonVariant::Primary
                button_type=ButtonType::Submit
                form_id=PROJECT_METADATA_FORM_ID
                attr:data-tour=project_detail_tour::SAVE_ANCHOR.value()
                aria_label=t_string!(i18n, project_detail.save)
                test_id=test_ids::PROJECT_SAVE.value()
                disabled=metadata_save_disabled
                aria_busy=update_project.pending()
            >
                <LucideIcon icon=icondata::LuSave size=18 />
            </IconButton>
        }
        .into_any(),
        ProjectEditorTab::Appearance => view! {
            <IconButton
                variant=IconButtonVariant::Primary
                attr:data-tour=project_detail_tour::SAVE_ANCHOR.value()
                aria_label=t_string!(i18n, project_appearance.save)
                test_id=test_ids::PROJECT_SAVE.value()
                disabled=appearance_save_disabled
                aria_busy=set_project_appearance.pending()
                on_click=save_appearance
            >
                <LucideIcon icon=icondata::LuSave size=18 />
            </IconButton>
        }
        .into_any(),
    });
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            app_bar_title,
            t_string!(i18n, project_detail.back_to_projects),
            Callback::new(move |()| app_navigation.terminal.picker()),
        )
        .with_action(app_bar_action)
        .with_guide(project_detail_tour::PROJECT_DETAIL_TOUR),
    );

    view! {
        <div
            class="settings-editor-section-selector"
            data-tour=project_detail_tour::SECTIONS_ANCHOR.value()
        >
            <label for="project-editor-section">{t_string!(i18n, project_detail.section)}</label>
            <Select
                id="project-editor-section"
                aria_label=Signal::derive(move || {
                    t_string!(i18n, project_detail.section).to_owned()
                })
                options=Signal::derive(move || {
                    vec![
                        SelectOption::new("terminal", t_string!(i18n, workspace.layout), false),
                        SelectOption::new(
                            "details",
                            t_string!(i18n, project_detail.details_tab),
                            false,
                        ),
                        SelectOption::new(
                            "appearance",
                            t_string!(i18n, project_detail.appearance_tab),
                            false,
                        ),
                    ]
                })
                selected_value=Signal::derive(move || {
                    match active_tab.get() {
                        ProjectEditorTab::Terminal => "terminal",
                        ProjectEditorTab::Details => "details",
                        ProjectEditorTab::Appearance => "appearance",
                    }
                        .to_owned()
                })
                on_change=Callback::new(move |section: String| {
                    select_tab
                        .run(
                            match section.as_str() {
                                "details" => ProjectEditorTab::Details,
                                "appearance" => ProjectEditorTab::Appearance,
                                _ => ProjectEditorTab::Terminal,
                            },
                        );
                })
            />
        </div>
        <div
            class="settings-editor-section-tabs"
            data-tour=project_detail_tour::SECTIONS_ANCHOR.value()
        >
            <TabRail
                presentation=TabRailPresentation::Embedded
                aria_label=t_string!(i18n, project_detail.editor_tabs).to_owned()
            >
                <ProjectEditorTabItem
                    tab=ProjectEditorTab::Terminal
                    active_tab
                    select_tab
                    label=t_string!(i18n, workspace.layout).to_owned()
                />
                <ProjectEditorTabItem
                    tab=ProjectEditorTab::Details
                    active_tab
                    select_tab
                    label=t_string!(i18n, project_detail.details_tab).to_owned()
                />
                <ProjectEditorTabItem
                    tab=ProjectEditorTab::Appearance
                    active_tab
                    select_tab
                    label=t_string!(i18n, project_detail.appearance_tab).to_owned()
                />
            </TabRail>
        </div>
        <ScreenBody presentation=ScreenBodyPresentation::Settings node_ref=editor_scroll>
            <div
                class="project-details-pane"
                hidden=move || active_tab.get() == ProjectEditorTab::Appearance
            >
                <div class="project-details-heading">
                    <Show when=move || active_tab.get() == ProjectEditorTab::Details>
                        <Eyebrow>{t_string!(i18n, project_detail.metadata)}</Eyebrow>
                    </Show>
                    <Show when=move || metadata_dirty.get()>
                        <Badge tone=BadgeTone::Accent>
                            {t_string!(i18n, project_detail.unsaved)}
                        </Badge>
                    </Show>
                </div>
                <ProjectForm
                    terminal_only=Signal::derive(move || {
                        active_tab.get() == ProjectEditorTab::Terminal
                    })
                    mode=ProjectFormMode::Update {
                        project: Box::new(project.clone()),
                        on_submit: Callback::new(move |changes: ProjectChanges| {
                            if changes.is_unchanged() {
                                toasts.warning(t_string!(i18n, project_detail.no_changes));
                                return;
                            }
                            let update = UpdateProject::new(project_id_for_update.clone(), changes);
                            let warnings = update.warnings();
                            if warnings.is_empty() {
                                update_project.dispatch_local(update);
                                return;
                            }
                            update_warnings.set(warnings);
                            pending_update.set(Some(update));
                            update_confirmation_open.set(true);
                        }),
                    }
                    pending=update_project.pending().into()
                    dirty=metadata_dirty
                    submit_label=t_string!(i18n, project_detail.save)
                />
                <ProjectUpdateConfirmation
                    open=update_confirmation_open
                    current=ProjectMetadata::from(&project)
                    updated=pending_metadata
                    warnings=update_warnings.into()
                    pending=update_project.pending().into()
                    on_confirm=confirm_update
                />

                <div
                    class="project-details-pane"
                    hidden=move || active_tab.get() != ProjectEditorTab::Details
                >
                    <div
                        class="project-details-section"
                        data-tour=project_detail_tour::AVAILABILITY_ANCHOR.value()
                    >
                        <Eyebrow>{t_string!(i18n, project_detail.availability)}</Eyebrow>
                        <div class="ui-form-panel">
                            <ConfirmationDialog
                                open=pause_confirmation_open
                                trigger_test_id=test_ids::PROJECT_ACTIVE.value()
                            >
                                <div class="project-availability-field">
                                    <ListItemText>
                                        <span>{t_string!(i18n, project_detail.active)}</span>
                                        <span>{active_hint.get_value()}</span>
                                    </ListItemText>
                                    <Toggle
                                        checked=Signal::derive(move || active)
                                        disabled=active_disabled
                                        aria_busy=active_pending
                                        aria_label=t_string!(i18n, project_detail.active)
                                        test_id=test_ids::PROJECT_ACTIVE.value()
                                        on_change=Callback::new(move |active| {
                                            if active {
                                                resume_project
                                                    .dispatch_local(project_id_for_resume.get_untracked());
                                            } else {
                                                pause_confirmation_open.set(true);
                                            }
                                        })
                                    />
                                </div>
                                <ConfirmationDialogContent
                                    close_label=t_string!(i18n, common.close)
                                    close_disabled=pause_project.pending()
                                    title=td_string!(
                                        i18n.get_locale(),
                                   project_detail.pause_title,
                                   project_name = pause_dialog_project_name.as_str()
                                    )
                                    description=t_string!(i18n, project_detail.pause_description)
                                >
                                    <DialogActions slot:actions>
                                        <IconButton
                                            variant=IconButtonVariant::Primary
                                            aria_label=t_string!(i18n, project_detail.pause)
                                            tone=IconButtonTone::Danger
                                            aria_busy=pause_project.pending()
                                            on_click=Callback::new(move |()| {
                                                pause_project
                                                    .dispatch_local(project_id_for_pause.get_untracked());
                                            })
                                        >
                                            <LucideIcon icon=icondata::LuPower size=24 />
                                        </IconButton>
                                    </DialogActions>
                                </ConfirmationDialogContent>
                            </ConfirmationDialog>
                        </div>
                    </div>
                    <div class="project-details-section">
                        <Eyebrow>{t_string!(i18n, project_detail.danger_zone)}</Eyebrow>
                        <div
                            class="ui-danger-zone"
                            data-tour=project_detail_tour::DELETE_ANCHOR.value()
                        >
                            <p class="project-danger-title">
                                {t_string!(i18n, project_detail.delete)}
                            </p>
                            <p class="project-danger-hint">
                                {t_string!(i18n, project_detail.delete_hint)}
                            </p>
                            <ConfirmationDialog>
                                <ConfirmationDialogTrigger presentation=ConfirmationDialogTriggerPresentation::DangerAction>
                                    {t_string!(i18n, project_detail.delete)}
                                </ConfirmationDialogTrigger>
                                <ConfirmationDialogContent
                                    close_label=t_string!(i18n, common.close)
                                    close_disabled=delete_project.pending()
                                    title=td_string!(
                                        i18n.get_locale(),
                                       project_detail.delete_title,
                                       project_name = delete_dialog_project_name.as_str()
                                    )
                                    description=t_string!(i18n, project_detail.delete_description)
                                >
                                    <DialogActions slot:actions>
                                        <IconButton
                                            variant=IconButtonVariant::Primary
                                            aria_label=t_string!(i18n, common.delete)
                                            tone=IconButtonTone::Danger
                                            aria_busy=delete_project.pending()
                                            on_click=Callback::new(move |()| {
                                                delete_project
                                                    .dispatch_local(project_id_for_delete.get_untracked());
                                            })
                                        >
                                            <LucideIcon icon=icondata::LuTrash2 size=24 />
                                        </IconButton>
                                    </DialogActions>
                                </ConfirmationDialogContent>
                            </ConfirmationDialog>
                        </div>
                    </div>
                </div>
            </div>
            <div
                class="project-details-pane"
                hidden=move || active_tab.get() != ProjectEditorTab::Appearance
            >
                <ProjectAppearanceEditor
                    project_label=appearance_editor_project_id.to_string()
                    project_name=appearance_project_name
                    session_name=appearance_session_name
                    state=appearance_state
                />
            </div>
        </ScreenBody>
    }
}

#[component]
fn ProjectEditorTabItem(
    tab: ProjectEditorTab,
    active_tab: RwSignal<ProjectEditorTab>,
    select_tab: Callback<ProjectEditorTab>,
    label: String,
) -> impl IntoView {
    let active = Signal::derive(move || active_tab.get() == tab);
    let available = Signal::derive(|| true);
    let aria_label = Signal::derive({
        let label = label.clone();
        move || label.clone()
    });

    view! {
        <TabRailItem active available>
            <TabRailItemTrigger
                active
                available
                aria_label
                on_click=Callback::new(move |()| select_tab.run(tab))
            >
                <TabRailLabel>{label}</TabRailLabel>
            </TabRailItemTrigger>
        </TabRailItem>
    }
}

#[component]
fn ProjectNotFound() -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <StatusState
            message=t_string!(i18n, project_detail.not_found)
            variant=StatusStateVariant::Error
        />
    }
}
