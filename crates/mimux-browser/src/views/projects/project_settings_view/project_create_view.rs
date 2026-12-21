use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, create_project_error_message, use_i18n};
use mimux_models::ProjectName;

use super::{
    project_create_tour::PROJECT_CREATE_TOUR,
    project_form::{ProjectForm, ProjectFormMode, ValidatedProjectForm},
};
use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            eyebrow::Eyebrow,
            note::Note,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::projects::api::{CreateProject, use_create_project},
};

fn report_create_project_result(
    result: Result<(), crate::shared::grpc::RequestError>,
    submitted_project_name: RwSignal<Option<ProjectName>>,
    dirty: RwSignal<bool>,
    toasts: ToastContext,
    locale: Locale,
    app_navigation: &AppNavigation,
) {
    match result {
        Ok(()) => {
            let Some(project_name) = submitted_project_name.get_untracked() else {
                return;
            };
            dirty.set(false);
            toasts.success(td_string!(
                locale,
                project_create.created,
                project_name = project_name.as_ref()
            ));
            app_navigation.terminal.picker();
        }
        Err(error) => {
            submitted_project_name.set(None);
            toasts.error(report_request_error(
                "creating a project failed",
                locale,
                &error,
                create_project_error_message,
            ));
        }
    }
}

#[component]
pub(crate) fn ProjectCreateView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let submitted_project_name = RwSignal::new(None::<ProjectName>);
    let profile = crate::views::profiles::api::query::use_get_active_profile();
    let dirty = RwSignal::new(false);
    use_unsaved_changes(move || dirty.get());
    let create_project = use_create_project(move |result| {
        report_create_project_result(
            result,
            submitted_project_name,
            dirty,
            toasts,
            i18n.get_locale_untracked(),
            &app_navigation,
        );
    });
    let pending = create_project.pending();

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, project_create.title)
                on_back=Callback::new(move |()| app_navigation.terminal.picker())
                back_label=t_string!(i18n, project_create.back_to_projects)
                guide=PROJECT_CREATE_TOUR
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>{t_string!(i18n, project_create.details)}</Eyebrow>
                <Note>{t_string!(i18n, workspace.project_added)}</Note>
                <ProjectForm
                    mode=ProjectFormMode::Create {
                        on_submit: Callback::new(move |values: ValidatedProjectForm| {
                            let Some(profile) = profile
                                .get_untracked()
                                .and_then(Result::ok)
                                .flatten() else {
                                return;
                            };
                            submitted_project_name.set(Some(values.metadata.display_name.clone()));
                            create_project
                                .dispatch_local(CreateProject {
                                    profile_id: Some(profile.id()),
                                    project: values.metadata.into_new_project(values.project_id),
                                });
                        }),
                    }
                    pending=Signal::derive(move || {
                        pending.get() || !matches!(profile.get(), Some(Ok(Some(_))))
                    })
                    dirty
                    submit_label=t_string!(i18n, project_create.create)
                />
            </ScreenBody>
        </Screen>
    }
}
