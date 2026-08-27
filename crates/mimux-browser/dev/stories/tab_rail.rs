use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    lucide_icon::LucideIcon,
    preview::ComponentPreview,
    tab_rail::{
        TabRail, TabRailAction, TabRailActionTone, TabRailDismissButton, TabRailItem,
        TabRailItemTrigger, TabRailLabel,
    },
    tab_rail_multi_option::TabRailMultiOption,
};

#[variant]
fn grouped_session_options() -> AnyView {
    let active_project = RwSignal::new("mux");
    let selected_session_index = RwSignal::new(1_usize);
    let session_options = Signal::derive(|| {
        vec![
            "mux - session 1 of 3".to_owned(),
            "mux-1 - session 2 of 3".to_owned(),
            "mux-2 - session 3 of 3".to_owned(),
        ]
    });
    let selected_session_label = Signal::derive(move || {
        ["mux", "mux-1", "mux-2"]
            .get(selected_session_index.get())
            .copied()
            .unwrap_or("mux")
            .to_owned()
    });

    view! {
        <ComponentPreview>
            <div data-component-preview-fill>
                <TabRail
                    aria_label="Preview grouped terminal tabs"
                    fixed_start_el=move || {
                        view! {
                            <TabRailAction
                                tone=TabRailActionTone::Accent
                                aria_label="Return to sessions"
                                on_click=Callback::new(move |()| active_project.set("mux"))
                            >
                                <LucideIcon icon=icondata::LuArrowLeft size=18 />
                            </TabRailAction>
                        }
                    }
                >
                    <TabRailItem
                        active=move || active_project.get() == "mux"
                        available=Signal::derive(|| true)
                        data_name="mux"
                    >
                        {move || {
                            if active_project.get() == "mux" {
                                view! {
                                    <TabRailMultiOption
                                        options=session_options
                                        selected_index=selected_session_index.into()
                                        selected_label=selected_session_label
                                        aria_label=Signal::derive(|| {
                                            "Choose a mux session".to_owned()
                                        })
                                        on_select=Callback::new(move |index| {
                                            selected_session_index.set(index);
                                        })
                                    >
                                        <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                                    </TabRailMultiOption>
                                    <TabRailDismissButton
                                        aria_label="Close mux tab"
                                        on_click=Callback::new(move |()| {
                                            active_project.set("loom");
                                        })
                                    >
                                        <LucideIcon icon=icondata::LuX size=15 />
                                    </TabRailDismissButton>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <TabRailItemTrigger
                                        active=Signal::derive(|| false)
                                        available=Signal::derive(|| true)
                                        aria_label=Signal::derive(|| {
                                            "Open mux project".to_owned()
                                        })
                                        on_click=Callback::new(move |()| active_project.set("mux"))
                                    >
                                        <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                                        <TabRailLabel>"mux"</TabRailLabel>
                                    </TabRailItemTrigger>
                                }
                                    .into_any()
                            }
                        }}
                    </TabRailItem>
                    <TabRailItem
                        active=move || active_project.get() == "loom"
                        available=Signal::derive(|| true)
                        data_name="loom"
                    >
                        <TabRailItemTrigger
                            active=move || active_project.get() == "loom"
                            available=Signal::derive(|| true)
                            aria_label=Signal::derive(|| "Open loom project".to_owned())
                            on_click=Callback::new(move |()| active_project.set("loom"))
                        >
                            <LucideIcon icon=icondata::LuBoxes size=16 />
                            <TabRailLabel>"loom"</TabRailLabel>
                        </TabRailItemTrigger>
                    </TabRailItem>
                </TabRail>
                <div class="flex min-h-52 flex-col items-center justify-center gap-2 px-4 text-center">
                    <span class="text-sm font-semibold">"One project tab, stacked sessions"</span>
                    <span class="text-xs text-dim">
                        "The active project keeps its place while the native selector exposes exact session names."
                    </span>
                    <span class="font-mono text-xs text-accent" aria-live="polite">
                        {move || {
                            session_options
                                .with(|options| options.get(selected_session_index.get()).cloned())
                        }}
                    </span>
                </div>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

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
const TAB_RAIL: () = &[grouped_session_options, interactive_overflow];
