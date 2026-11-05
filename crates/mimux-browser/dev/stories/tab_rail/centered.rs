use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        disclosure::use_disclosure_with_initial,
        lucide_icon::LucideIcon,
        tab_rail::{
            TabRail, TabRailAction, TabRailActionTone, TabRailItem, TabRailItemTrigger,
            TabRailLabel, TabRailPresentation, drawer::TabRailDrawer,
        },
    },
    views::apps::app_mark::AppMark,
};

const PROJECTS: &[&str] = &["git-tools", "mimux", "harbor", "pwf"];
/// The configured app's mode, which the drawer lists after Terminal and Files.
const APP_MODE: &str = "Kestrel";
/// An invented app's mark.
const APP_ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" rx="4" fill="#1e3a8a"/><path d="M3 9.5 8 4l5 5.5" fill="none" stroke="#fbbf24" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="8" cy="11.5" r="1.5" fill="#fbbf24"/></svg>"##;

fn app_icon() -> Option<mimux_models::apps::items::AppIcon> {
    mimux_models::apps::items::AppIcon::try_new(
        mimux_models::apps::items::AppIconFormat::Svg,
        APP_ICON_SVG.as_bytes().to_vec(),
    )
    .ok()
}
const LONG_NAMES: &[&str] = &[
    "infrastructure",
    "a-project-with-a-long-name",
    "payment-service",
];

#[component]
fn CenteredRailDemo(
    #[prop(default = PROJECTS)] projects: &'static [&'static str],
    #[prop(default = 1)] initial: usize,
    #[prop(default = false)] open: bool,
    #[prop(default = "Terminal")] initial_mode: &'static str,
) -> impl IntoView {
    let active = RwSignal::new(initial);
    let mode = RwSignal::new(initial_mode);
    // The section the gear left, which leaving settings returns to.
    let returns_to = RwSignal::new("Terminal");
    let settings_shown = Signal::derive(move || mode.get() == "Settings");
    let sessions = RwSignal::new(1);
    let drawer = use_disclosure_with_initial(open);
    let select = Callback::new(move |index: usize| {
        let index = index.min(projects.len() - 1);
        if index != active.get_untracked() {
            active.set(index);
            drawer.close();
        }
    });

    view! {
        <ComponentPreview wide=true>
            <div data-component-preview-fill data-centered-rail-story>
                <TabRail
                    presentation=TabRailPresentation::Centered
                    aria_label="Project terminals"
                    test_id="centered-tab-rail"
                    on_centered_change=select
                    leading=ViewFn::from(move || {
                        view! {
                            <TabRailAction
                                tone=TabRailActionTone::Accent
                                aria_label="Home"
                                on_click=Callback::new(|()| {})
                            >
                                <LucideIcon icon=icondata::LuHouse size=18 />
                            </TabRailAction>
                        }
                    })
                    trailing=ViewFn::from(move || {
                        view! {
                            <TabRailAction
                                aria_label="Project settings"
                                pressed=settings_shown
                                on_click=Callback::new(move |()| {
                                    if settings_shown.get_untracked() {
                                        mode.set(returns_to.get_untracked());
                                    } else {
                                        returns_to.set(mode.get_untracked());
                                        mode.set("Settings");
                                    }
                                })
                            >
                                <LucideIcon icon=icondata::LuSettings size=18 />
                            </TabRailAction>
                        }
                    })
                >
                    {projects
                        .iter()
                        .enumerate()
                        .map(move |(index, &name)| {
                            let selected = Signal::derive(move || active.get() == index);
                            view! {
                                <TabRailItem active=selected available=true data_name=name>
                                    <TabRailItemTrigger
                                        active=selected
                                        available=true
                                        aria_label=name.to_owned()
                                        on_click=Callback::new(move |()| select.run(index))
                                    >
                                        <Show when=move || {
                                            selected.get() && mode.get() == APP_MODE
                                        }>
                                            <AppMark icon=Signal::stored(app_icon()) size=15 />
                                        </Show>
                                        <TabRailLabel>{name}</TabRailLabel>
                                    </TabRailItemTrigger>
                                </TabRailItem>
                            }
                        })
                        .collect_view()}
                    <TabRailDrawer
                        slot:drawer
                        disclosure=drawer
                        label=Signal::derive(move || {
                            format!("{} project controls", projects[active.get()])
                        })
                    >
                        <div class="centered-rail-story-modes">
                            {[
                                ("Terminal", icondata::LuSquareTerminal),
                                ("Files", icondata::LuFolder),
                            ]
                                .into_iter()
                                .map(move |(label, icon)| {
                                    view! {
                                        <button
                                            type="button"
                                            class="ui-tab-rail-control centered-rail-story-mode"
                                            aria-pressed=move || (mode.get() == label).to_string()
                                            on:click=move |_| {
                                                mode.set(label);
                                                drawer.close_and_focus_trigger();
                                            }
                                        >
                                            <LucideIcon icon size=16 />
                                            {label}
                                        </button>
                                    }
                                })
                                .collect_view()}
                            <button
                                type="button"
                                class="ui-tab-rail-control centered-rail-story-mode"
                                aria-pressed=move || (mode.get() == APP_MODE).to_string()
                                on:click=move |_| {
                                    mode.set(APP_MODE);
                                    drawer.close_and_focus_trigger();
                                }
                            >
                                <AppMark icon=Signal::stored(app_icon()) size=16 />
                                {APP_MODE}
                            </button>
                        </div>
                        <button
                            type="button"
                            class="ui-tab-rail-control centered-rail-story-new-session"
                            on:click=move |_| {
                                sessions.update(|count| *count += 1);
                                mode.set("Terminal");
                                drawer.close_and_focus_trigger();
                            }
                        >
                            <LucideIcon icon=icondata::LuPlus size=16 />
                            "New session"
                            <span>{move || format!("Shell {}", sessions.get())}</span>
                        </button>
                    </TabRailDrawer>
                </TabRail>
                <div class="centered-rail-story-body" data-story-workspace>
                    {move || match mode.get() {
                        APP_MODE => {
                            view! {
                                <div class="centered-rail-story-app">
                                    <p>{format!("{APP_MODE}'s page")}</p>
                                    <p>{format!("Scoped to ~/projects/{}", projects[active.get()])}</p>
                                </div>
                            }
                                .into_any()
                        }
                        "Files" => {
                            view! {
                                <div class="centered-rail-story-files">
                                    <p>{format!("~/projects/{}", projects[active.get()])}</p>
                                    <p>"crates/"</p>
                                    <p>"docs/"</p>
                                    <p>"Cargo.toml"</p>
                                    <p>"justfile"</p>
                                </div>
                            }
                                .into_any()
                        }
                        "Settings" => {
                            view! {
                                <div class="centered-rail-story-settings">
                                    <h2>{projects[active.get()]} " settings"</h2>
                                    <p>"Terminal layout" <span>"Inherit from profile"</span></p>
                                    <p>
                                        "Directory"
                                        <span>{format!("~/projects/{}", projects[active.get()])}</span>
                                    </p>
                                </div>
                            }
                                .into_any()
                        }
                        _ => {
                            view! {
                                <pre class="centered-rail-story-terminal">
                                    <span class="centered-rail-story-prompt">
                                        {format!("~/projects/{}", projects[active.get()])}
                                    </span>
                                    " on "
                                    <span class="centered-rail-story-branch">"main"</span>
                                    "\n"
                                    "$ just check\n\n"
                                    <span class="centered-rail-story-muted">
                                        "    Checking workspace\n"
                                    </span>
                                    "    Finished `dev` profile\n\n"
                                    <span class="centered-rail-story-prompt">
                                        {format!("~/projects/{}", projects[active.get()])}
                                    </span>
                                    " on "
                                    <span class="centered-rail-story-branch">"main"</span>
                                    "\n"
                                    "$ "
                                    <span class="centered-rail-story-cursor">" "</span>
                                </pre>
                            }
                                .into_any()
                        }
                    }}
                </div>
            </div>
        </ComponentPreview>
    }
}

#[variant]
fn collapsed() -> AnyView {
    view! { <CenteredRailDemo /> }.into_any()
}

#[variant]
fn expanded() -> AnyView {
    view! { <CenteredRailDemo open=true /> }.into_any()
}

#[variant]
fn settings_from_the_gear() -> AnyView {
    view! { <CenteredRailDemo initial_mode="Settings" /> }.into_any()
}

#[variant]
fn app_tab() -> AnyView {
    view! { <CenteredRailDemo initial_mode=APP_MODE /> }.into_any()
}

#[variant]
fn first_project() -> AnyView {
    view! { <CenteredRailDemo initial=0 /> }.into_any()
}

#[variant]
fn last_project() -> AnyView {
    view! { <CenteredRailDemo initial=3 /> }.into_any()
}

#[variant]
fn long_names() -> AnyView {
    view! { <CenteredRailDemo projects=LONG_NAMES /> }.into_any()
}

#[variant]
fn single_project() -> AnyView {
    view! { <CenteredRailDemo projects=&["mimux"] initial=0 /> }.into_any()
}

#[story(id = "tab-rail-centered", name = "Tab Rail / Centered drawer")]
const CENTERED_TAB_RAIL: () = &[
    collapsed,
    expanded,
    settings_from_the_gear,
    app_tab,
    first_project,
    last_project,
    long_names,
    single_project,
];
