use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    lucide_icon::LucideIcon,
    preview::ComponentPreview,
    tab_rail::{
        TabRail, TabRailAction, TabRailActionTone, TabRailDismissButton, TabRailItem,
        TabRailItemTrigger, TabRailLabel,
    },
};

#[variant]
fn interactive_overflow() -> AnyView {
    let active_tab = RwSignal::new(0_usize);
    let session_visible = RwSignal::new(true);

    view! {
        <ComponentPreview>
            <div data-component-preview-fill>
                <TabRail
                    aria_label="Preview terminal tabs"
                    fixed_start_el=move || {
                        view! {
                            <TabRailAction
                                tone=TabRailActionTone::Accent
                                aria_label="Return to sessions"
                                on_click=Callback::new(move |()| active_tab.set(0))
                            >
                                <LucideIcon icon=icondata::LuArrowLeft size=18 />
                            </TabRailAction>
                        }
                    }
                >
                    <Show when=move || session_visible.get()>
                        <TabRailItem
                            active=move || active_tab.get() == 0
                            available=Signal::derive(|| true)
                            data_name="session"
                        >
                            <TabRailItemTrigger
                                active=move || active_tab.get() == 0
                                available=Signal::derive(|| true)
                                aria_label=Signal::derive(|| "Open session".to_owned())
                                on_click=Callback::new(move |()| active_tab.set(0))
                            >
                                <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                                <TabRailLabel>"Session"</TabRailLabel>
                            </TabRailItemTrigger>
                            {move || {
                                (active_tab.get() == 0)
                                    .then(|| {
                                        view! {
                                            <TabRailDismissButton
                                                aria_label="Close session"
                                                on_click=Callback::new(move |()| {
                                                    session_visible.set(false);
                                                    active_tab.set(1);
                                                })
                                            >
                                                <LucideIcon icon=icondata::LuX size=15 />
                                            </TabRailDismissButton>
                                        }
                                    })
                            }}
                        </TabRailItem>
                    </Show>
                    <TabRailItem
                        active=move || active_tab.get() == 1
                        available=Signal::derive(|| true)
                        data_name="server"
                    >
                        <TabRailItemTrigger
                            active=move || active_tab.get() == 1
                            available=Signal::derive(|| true)
                            aria_label=Signal::derive(|| "Open server".to_owned())
                            on_click=Callback::new(move |()| active_tab.set(1))
                        >
                            <LucideIcon icon=icondata::LuServer size=16 />
                            <TabRailLabel>"Server"</TabRailLabel>
                        </TabRailItemTrigger>
                    </TabRailItem>
                    <TabRailItem
                        active=move || active_tab.get() == 2
                        available=Signal::derive(|| false)
                        data_name="staging"
                    >
                        <TabRailItemTrigger
                            active=move || active_tab.get() == 2
                            available=Signal::derive(|| false)
                            aria_label=Signal::derive(|| {
                                "Open unavailable staging session".to_owned()
                            })
                            on_click=Callback::new(move |()| active_tab.set(2))
                        >
                            <LucideIcon icon=icondata::LuCloudOff size=16 />
                            <TabRailLabel>"Staging"</TabRailLabel>
                        </TabRailItemTrigger>
                    </TabRailItem>
                    <TabRailItem
                        active=move || active_tab.get() == 3
                        available=Signal::derive(|| true)
                        data_name="long-running-build"
                    >
                        <TabRailItemTrigger
                            active=move || active_tab.get() == 3
                            available=Signal::derive(|| true)
                            aria_label=Signal::derive(|| "Open long running build".to_owned())
                            on_click=Callback::new(move |()| active_tab.set(3))
                        >
                            <LucideIcon icon=icondata::LuHammer size=16 />
                            <TabRailLabel>"Long running build"</TabRailLabel>
                        </TabRailItemTrigger>
                    </TabRailItem>
                    <TabRailItem
                        active=move || active_tab.get() == 4
                        available=Signal::derive(|| true)
                        data_name="logs"
                    >
                        <TabRailItemTrigger
                            active=move || active_tab.get() == 4
                            available=Signal::derive(|| true)
                            aria_label=Signal::derive(|| "Open logs".to_owned())
                            on_click=Callback::new(move |()| active_tab.set(4))
                        >
                            <LucideIcon icon=icondata::LuScrollText size=16 />
                            <TabRailLabel>"Logs"</TabRailLabel>
                        </TabRailItemTrigger>
                    </TabRailItem>
                    <TabRailAction
                        aria_label="Open another session"
                        on_click=Callback::new(move |()| active_tab.set(4))
                    >
                        <LucideIcon icon=icondata::LuPlus size=18 />
                    </TabRailAction>
                </TabRail>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Interactive active, available, unavailable, dismissible, and overflowing tab states.
#[story(id = "tab-rail", name = "Tab Rail")]
const TAB_RAIL: () = &[interactive_overflow];
