//! Home at launch: placeholders before anything is known, and the saved workspace while no
//! computer has answered yet.

use holt_book::{story, variant};
use leptos::prelude::*;

use super::connection_status::{InventedHome, PHONE_FRAME_STYLE, provide_status};
use crate::{
    preview::ComponentPreview,
    shared::ui::{
        app_bar::AppBar,
        screen_body::{ScreenBody, ScreenBodyPresentation},
        skeleton::{Skeleton, SkeletonScreen, SkeletonShape},
    },
    views::{
        connections::connection_status::ConnectionStatus,
        details::details_project::DetailsProjectPlaceholders,
    },
};

#[variant]
fn placeholders() -> AnyView {
    view! {
        <ComponentPreview>
            <div style=PHONE_FRAME_STYLE>
                <AppBar title="Home" title_visually_hidden=true>
                    <div class="terminal-picker-heading">
                        <span class="ui-page-title-text">
                            <Skeleton width="8rem" />
                        </span>
                    </div>
                </AppBar>
                <ScreenBody presentation=ScreenBodyPresentation::Picker>
                    <DetailsProjectPlaceholders count=4 />
                </ScreenBody>
                <section class="usage-strip" aria-busy="true">
                    <div class="usage-bar">
                        <div class="usage-chips">
                            {["5.5rem", "7rem", "5rem"]
                                .into_iter()
                                .map(|width| {
                                    view! {
                                        <span class="usage-chip">
                                            <Skeleton shape=SkeletonShape::Round width="1rem" />
                                            <Skeleton width />
                                        </span>
                                    }
                                })
                                .collect_view()}
                        </div>
                    </div>
                </section>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn saved_workspace() -> AnyView {
    provide_status(
        Signal::stored(ConnectionStatus::Connecting {
            gateway: "tower".to_owned(),
        }),
        Signal::stored(true),
        Callback::new(|()| {}),
    );
    view! {
        <ComponentPreview>
            <div style=PHONE_FRAME_STYLE>
                <InventedHome title="studio" />
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn first_pairing_check() -> AnyView {
    view! {
        <ComponentPreview>
            <div style=PHONE_FRAME_STYLE>
                <SkeletonScreen />
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[story(id = "home-launch", name = "Home launch")]
const HOME_LAUNCH: () = &[placeholders, saved_workspace, first_pairing_check];
