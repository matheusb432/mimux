use leptos::prelude::*;
use leptos_fetch::QueryClient;
use leptos_i18n::t_string;
use mimux_i18n::{list_profiles_error_message, use_i18n};

use super::api::query::ProfileQuery;
use crate::shared::{
    grpc::{RequestError, report_request_error},
    ui::{
        button::{Button, ButtonSize, ButtonVariant},
        status_state::{StatusState, StatusStateVariant},
    },
};

#[component]
pub(crate) fn ProfileLoadError(query: ProfileQuery, error: RequestError) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<QueryClient>();
    let fetching = query.fetching(client);
    let retry = Callback::new(move |()| query.retry(client));
    move || {
        let message = report_request_error(
            "loading profile data failed",
            i18n.get_locale(),
            &error,
            list_profiles_error_message,
        );
        let action = Box::new(move || {
            view! {
                <Button
                    variant=ButtonVariant::AccentSubtle
                    size=ButtonSize::Compact
                    loading=fetching
                    on_click=retry
                >
                    {move || t_string!(i18n, common.retry)}
                </Button>
            }
            .into_any()
        }) as Children;
        view! { <StatusState message variant=StatusStateVariant::Error action=Some(action) /> }
    }
}
