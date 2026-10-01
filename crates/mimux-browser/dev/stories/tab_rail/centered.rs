use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        disclosure::use_disclosure_with_initial,
        lucide_icon::LucideIcon,
        tab_rail::{
            TabRail, TabRailItem, TabRailItemTrigger, TabRailLabel, TabRailPresentation,
            drawer::TabRailDrawer,
        },
    },
};

const PROJECTS: &[&str] = &["git-tools", "mimux", "harbor", "pwf"];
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
) -> impl IntoView {
    let active = RwSignal::new(initial);
    let mode = RwSignal::new("Terminal");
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
                                ("Settings", icondata::LuSettings2),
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
    first_project,
    last_project,
    long_names,
    single_project,
];
