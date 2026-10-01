use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        chevron::Chevron,
        header_icon_button::HeaderIconButton,
        icon_tile::IconTile,
        lucide_icon::LucideIcon,
        page_title::{PageTitle, PageTitleHelp},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Terminal,
    Files,
}

impl Page {
    const fn title(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Files => "Files",
        }
    }

    const fn help(self) -> &'static str {
        match self {
            Self::Terminal => {
                "Open a project's terminal in the selected profile. Each status shows its connection and recent activity."
            }
            Self::Files => {
                "Browse folders from the selected profile. Search across project folders, or open a project to search within it."
            }
        }
    }
}

#[component]
fn HeaderExample(page: Page) -> impl IntoView {
    let status = RwSignal::new(String::new());
    view! {
        <section class="header-story-screen" aria-label=format!("{} header preview", page.title())>
            <header class="ui-app-bar">
                <PageTitle
                    title=page.title()
                    help=Some(PageTitleHelp {
                        label: format!("About {}", page.title()).into(),
                        text: page.help().into(),
                    })
                />
                <HeaderActions page status />
            </header>
            <div class="header-story-body">
                <p class="header-story-eyebrow">
                    {if page == Page::Terminal { "Projects" } else { "Project folders" }}
                </p>
                <ProjectRows page status />
                <p class="header-story-status" role="status">
                    {move || status.get()}
                </p>
            </div>
            <PreviewNavigation files_active=page == Page::Files />
        </section>
    }
}

#[component]
fn HeaderActions(page: Page, status: RwSignal<String>) -> impl IntoView {
    let action =
        move |message: &'static str| Callback::new(move |()| status.set(message.to_owned()));
    view! {
        <div class="header-story-actions">
            {if page == Page::Terminal {
                view! {
                    <HeaderIconButton
                        aria_label="Add terminal"
                        on_click=action("Add a project or standalone terminal.")
                    >
                        <LucideIcon icon=icondata::LuPlus size=22 />
                    </HeaderIconButton>
                    <HeaderIconButton
                        aria_label="Current profile: work"
                        on_click=action("The work profile is selected.")
                    >
                        <LucideIcon icon=icondata::LuGitBranch size=21 />
                    </HeaderIconButton>
                    <HeaderIconButton
                        aria_label="Terminal settings"
                        on_click=action("Terminal settings includes Layout, Input, and Appearance.")
                    >
                        <LucideIcon icon=icondata::LuSettings size=21 />
                    </HeaderIconButton>
                }
                    .into_any()
            } else {
                view! {
                    <HeaderIconButton
                        aria_label="Files options"
                        on_click=action(
                            "File options include hidden files and upload destinations.",
                        )
                    >
                        <LucideIcon icon=icondata::LuEllipsisVertical size=22 />
                    </HeaderIconButton>
                    <HeaderIconButton
                        aria_label="Search files"
                        on_click=action("Search across the project folders in this profile.")
                    >
                        <LucideIcon icon=icondata::LuSearch size=22 />
                    </HeaderIconButton>
                }
                    .into_any()
            }}
        </div>
    }
}

#[component]
fn ProjectRows(page: Page, status: RwSignal<String>) -> impl IntoView {
    [
        (
            "crm",
            "crm-mono",
            "/home/developer/projects/crm-mono",
            icondata::LuFolderGit2,
        ),
        (
            "pwf",
            "pwf",
            "/home/developer/projects/pwf",
            icondata::LuAmpersand,
        ),
        (
            "mux",
            "mimux",
            "/home/developer/projects/mimux",
            icondata::LuMonitorSmartphone,
        ),
    ]
    .into_iter()
    .map(move |(terminal, folder, path, icon)| {
        let name = if page == Page::Terminal {
            terminal
        } else {
            folder
        };
        view! {
            <button
                type="button"
                class="header-story-project"
                on:click=move |_| status.set(format!("Selected {name}"))
            >
                <IconTile>
                    <LucideIcon icon size=20 />
                </IconTile>
                <span class="header-story-project-text">
                    <strong>{name}</strong>
                    <span>{path}</span>
                </span>
                <Chevron />
            </button>
        }
    })
    .collect_view()
}

#[component]
pub(super) fn PreviewNavigation(#[prop(optional)] files_active: bool) -> impl IntoView {
    view! {
        <div class="header-story-navigation" aria-hidden="true">
            <span data-active=(!files_active).to_string()>
                <LucideIcon icon=icondata::LuSquareTerminal size=20 />
                "Terminal"
            </span>
            <span data-active=files_active.to_string()>
                <LucideIcon icon=icondata::LuFolder size=20 />
                "Files"
            </span>
        </div>
    }
}

#[variant]
fn comparison() -> AnyView {
    view! {
        <ComponentPreview wide=true>
            <div class="header-story-comparison">
                <HeaderExample page=Page::Terminal />
                <HeaderExample page=Page::Files />
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn project_context() -> AnyView {
    view! {
        <ComponentPreview>
            <section class="header-story-screen">
                <header class="ui-app-bar">
                    <HeaderIconButton aria_label="Back to folders" on_click=Callback::new(|()| {})>
                        <LucideIcon icon=icondata::LuArrowLeft size=22 />
                    </HeaderIconButton>
                    <PageTitle
                        title="shop-server-private"
                        icon=Some(
                            ViewFn::from(|| {
                                view! { <LucideIcon icon=icondata::LuDatabaseZap size=20 /> }
                            }),
                        )
                        help=Some(PageTitleHelp {
                            label: "About this folder".into(),
                            text: "This project uses its own visibility and upload settings. Search is scoped to the open folder."
                                .into(),
                        })
                    />
                </header>
                <div class="header-story-body">
                    <p class="header-story-eyebrow">"Project folder"</p>
                    <p class="header-story-context">"/home/developer/projects/shop-server-private"</p>
                </div>
                <PreviewNavigation files_active=true />
            </section>
        </ComponentPreview>
    }.into_any()
}

#[variant]
fn terminal() -> AnyView {
    view! {
        <ComponentPreview>
            <HeaderExample page=Page::Terminal />
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn files() -> AnyView {
    view! {
        <ComponentPreview>
            <HeaderExample page=Page::Files />
        </ComponentPreview>
    }
    .into_any()
}

/// Text-first headers with quiet help, matching typography, and a project identity example.
#[story(id = "page-headers", name = "Page Headers")]
const PAGE_HEADERS: () = &[comparison, terminal, files, project_context];
