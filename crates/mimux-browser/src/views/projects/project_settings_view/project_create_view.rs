use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, create_project_error_message, use_i18n};
use mimux_models::ProjectId;

use super::project_form::{ProjectForm, ProjectFormMode, ValidatedProjectForm};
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
    views::{
        profiles::api::query::invalidate_profile_queries,
        projects::api::{CreateProject, use_create_project},
    },
};

fn report_create_project_result(
    result: Result<(), crate::shared::grpc::RequestError>,
    submitted_project_id: RwSignal<Option<ProjectId>>,
    dirty: RwSignal<bool>,
    toasts: ToastContext,
    locale: Locale,
    app_navigation: &AppNavigation,
) {
    match result {
        Ok(()) => {
            let Some(project_id) = submitted_project_id.get_untracked() else {
                return;
            };
            dirty.set(false);
            toasts.success(td_string!(
                locale,
                project_create.created,
                project_id = project_id.as_ref()
            ));
            app_navigation.settings.projects();
        }
        Err(error) => {
            submitted_project_id.set(None);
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
    let submitted_project_id = RwSignal::new(None::<ProjectId>);
    let dirty = RwSignal::new(false);
    use_unsaved_changes(move || dirty.get());
    let create_project = use_create_project(move |result| {
        invalidate_profile_queries();
        report_create_project_result(
            result,
            submitted_project_id,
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
                on_back=Callback::new(move |()| app_navigation.settings.projects())
                back_label=t_string!(i18n, project_create.back_to_projects)
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>{t_string!(i18n, project_create.details)}</Eyebrow>
                <Note>{t_string!(i18n, project_create.description)}</Note>
                <ProjectForm
                    mode=ProjectFormMode::Create {
                        on_submit: Callback::new(move |values: ValidatedProjectForm| {
                            submitted_project_id.set(Some(values.project_id.clone()));
                            create_project
                                .dispatch_local(CreateProject {
                                    project_id: values.project_id,
                                    metadata: values.metadata,
                                });
                        }),
                    }
                    pending=pending.into()
                    dirty
                    submit_label=t_string!(i18n, project_create.create)
                />
            </ScreenBody>
        </Screen>
    }
}
