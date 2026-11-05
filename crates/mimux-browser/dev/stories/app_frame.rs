use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::app_bar::AppBar,
    views::apps::{
        app_frame_status::{AppFrameNotice, AppFrameStatus},
        app_mark::AppMark,
    },
};

const APP_NAME: &str = "Kestrel";

/// The app's standalone screen around one frame state.
#[component]
fn AppScreenDemo(notice: AppFrameNotice, #[prop(optional)] wide: bool) -> impl IntoView {
    view! {
        <ComponentPreview wide>
            <div data-component-preview-fill data-app-frame-story>
                <AppBar
                    title=APP_NAME
                    title_icon=ViewFn::from(|| {
                        view! { <AppMark icon=Signal::stored(None) size=20 /> }
                    })
                    on_back=Callback::new(|()| {})
                />
                <div class="app-frame">
                    <AppFrameStatus
                        app_name=APP_NAME.to_owned()
                        notice
                        on_retry=Callback::new(|()| {})
                    />
                </div>
            </div>
        </ComponentPreview>
    }
}

#[variant]
fn starting() -> AnyView {
    view! {
        <AppScreenDemo notice=AppFrameNotice::Starting {
            command: "kestrel server start".to_owned(),
        } />
    }
    .into_any()
}

#[variant]
fn starting_on_desktop() -> AnyView {
    view! {
        <AppScreenDemo
            notice=AppFrameNotice::Starting {
                command: "kestrel server start".to_owned(),
            }
            wide=true
        />
    }
    .into_any()
}

#[variant]
fn opening() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::Opening /> }.into_any()
}

#[variant]
fn expired_and_reopening() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::Reopening /> }.into_any()
}

#[variant]
fn start_failed() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::StartFailed /> }.into_any()
}

#[variant]
fn stopped() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::Stopped /> }.into_any()
}

#[variant]
fn unreachable() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::Unreachable /> }.into_any()
}

#[variant]
fn unreachable_on_desktop() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::Unreachable wide=true /> }.into_any()
}

#[variant]
fn not_configured() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::NotConfigured /> }.into_any()
}

#[variant]
fn project_unavailable() -> AnyView {
    view! { <AppScreenDemo notice=AppFrameNotice::ProjectUnavailable /> }.into_any()
}

#[variant]
fn request_failed() -> AnyView {
    view! {
        <AppScreenDemo notice=AppFrameNotice::RequestFailed {
            message: "Mimux could not reach the server.".to_owned(),
        } />
    }
    .into_any()
}

#[story(id = "app-frame", name = "App frame")]
const APP_FRAME: () = &[
    starting,
    starting_on_desktop,
    opening,
    expired_and_reopening,
    start_failed,
    stopped,
    unreachable,
    unreachable_on_desktop,
    not_configured,
    project_unavailable,
    request_failed,
];
