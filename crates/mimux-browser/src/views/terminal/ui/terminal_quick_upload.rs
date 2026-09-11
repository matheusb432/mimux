use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::UploadDirectoryPath;

use super::super::{
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_runtime::terminal_clipboard::request_clipboard_write,
    terminal_state::TerminalSessionsContext,
};
use crate::{
    shared::toast::toast_context::ToastContext,
    views::{
        files::upload_file::{
            UploadDestination, UploadFileAction, UploadFileControl, UploadTestIds,
            constraints::use_upload_file_constraints,
        },
        projects::api::query::use_list_projects,
    },
};

#[derive(Clone, Copy)]
pub(super) struct QuickUploadContext(pub(super) UploadFileControl);

pub(in crate::views::terminal) fn provide_quick_upload() {
    provide_context(QuickUploadContext(UploadFileControl::new(
        mimux_ui_contracts::test_ids::TERMINAL_COMMAND_PALETTE.value(),
    )));
}

#[component]
pub(in crate::views::terminal) fn TerminalQuickUpload() -> impl IntoView {
    let control = expect_context::<QuickUploadContext>().0;
    let projects = use_list_projects();
    let tabs = expect_context::<ProfileTerminalTabsContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let constraints = use_upload_file_constraints();
    let directory = Signal::derive(move || {
        let active = sessions.active_terminal.get()?;
        let project_id = tabs.project_id_for_session(&active)?;
        let project = projects
            .get()?
            .ok()?
            .into_iter()
            .find(|project| project.id() == &project_id && project.is_enabled())?;
        let path = UploadDirectoryPath::try_new(project.upload_directory().resolve(project.path()))
            .ok()?;
        Some(UploadDestination::Project { project_id, path })
    });
    let toasts = expect_context::<ToastContext>();
    let i18n = use_i18n();
    let on_copy = Callback::new(move |path: String| {
        let request = request_clipboard_write(&path);
        spawn_local(async move {
            let copied = if let Ok(request) = request {
                let request = request.resolve();
                let timeout = TimeoutFuture::new(5000);
                futures_util::pin_mut!(request, timeout);
                matches!(select(request, timeout).await, Either::Left((Ok(()), _)))
            } else {
                false
            };
            if copied {
                toasts.success(t_string!(i18n, files.path_copied));
            } else {
                toasts.error(t_string!(i18n, files.path_copy_failed));
            }
        });
    });
    view! { <UploadFileAction directory constraints control test_ids=UploadTestIds::QUICK on_copy /> }
}
