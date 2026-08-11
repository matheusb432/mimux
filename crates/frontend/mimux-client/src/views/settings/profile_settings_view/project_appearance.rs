use leptos::prelude::*;
use mimux_models::{ProfileName, ProjectAppearance, ProjectColor, ProjectIcon, ProjectId};
use mimux_ui_contracts::test_ids;

use super::profile_helpers::{
    PROJECT_ICON_PAGE_SIZE, ProjectIconFilter, project_icon_matches, project_icon_page,
};
use crate::{
    entities::profiles::{
        PROJECT_COLOR_OPTIONS, PROJECT_ICON_OPTIONS, ProjectAppearanceMark,
        SetProfileProjectAppearance, project_color_css, project_icon_label,
        use_set_profile_project_appearance,
    },
    shared::{
        http::ClientApiError,
        toast::ToastContext,
        ui::{
            Badge, BadgeTone, Button, ButtonVariant, DialogActions, DialogActionsPresentation,
            DialogCloseButton, DialogRoot, DialogSheet, DialogSheetPresentation, DialogTrigger,
            DialogTriggerPresentation, LucideIcon, NoticePanel, NoticePanelPresentation, Overline,
            PaginatedGrid, SelectableTile, SelectableTilePresentation, TextInput, TextInputSurface,
            TextInputType, ToggleGroup, ToggleGroupPresentation, ToggleOption,
            ToggleOptionPresentation, use_dialog_control, use_pagination,
        },
    },
};

#[component]
pub(super) fn ProjectAppearanceDialog(
    profile_name: ProfileName,
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
    inherited_color: ProjectColor,
) -> impl IntoView {
    view! {
        <DialogRoot>
            <ProjectAppearanceDialogContent
                profile_name=profile_name.clone()
                project_id=project_id.clone()
                appearance
                inherited_color
            />
        </DialogRoot>
    }
}

#[component]
fn ProjectAppearanceDialogContent(
    profile_name: ProfileName,
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
    inherited_color: ProjectColor,
) -> impl IntoView {
    let draft = use_project_appearance_draft(appearance);
    let project_label = project_id.to_string();

    view! {
        <DialogTrigger
            presentation=DialogTriggerPresentation::IconTile
            aria_label=format!("Edit {project_label} icon and color")
        >
            <LucideIcon icon=icondata::LuPalette size=18 />
        </DialogTrigger>
        <DialogSheet
            title="Project appearance"
            description="Choose an icon and inherit the project color or set an override."
            presentation=DialogSheetPresentation::Floating
        >
            <ProjectAppearanceEditor
                profile_name=profile_name.clone()
                project_id=project_id.clone()
                draft
                inherited_color
            />
        </DialogSheet>
    }
}

fn use_project_appearance_draft(
    appearance: Signal<Option<ProjectAppearance>>,
) -> RwSignal<ProjectAppearance> {
    let dialog = use_dialog_control();
    let draft = RwSignal::new(appearance.get_untracked().unwrap_or_default());
    Effect::new(move |_| {
        if let Some(appearance) = appearance.get() {
            draft.set(appearance);
        }
    });
    Effect::new(move |_| {
        if dialog.is_open() {
            draft.set(appearance.get_untracked().unwrap_or_default());
        }
    });

    draft
}

#[component]
fn ProjectAppearanceEditor(
    profile_name: ProfileName,
    project_id: ProjectId,
    draft: RwSignal<ProjectAppearance>,
    inherited_color: ProjectColor,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let toasts = expect_context::<ToastContext>();
    let icon_query = RwSignal::new(String::new());
    let icon_filter = RwSignal::new(ProjectIconFilter::default());
    let filtered_icons = Signal::derive(move || {
        let query = icon_query.get().trim().to_ascii_lowercase();
        let filter = icon_filter.get();
        // TODO: optimize to use BTreeMap? 2k+ items array here
        PROJECT_ICON_OPTIONS
            .iter()
            .filter(|option| project_icon_matches(option, &query, filter))
            .copied()
            .collect::<Vec<_>>()
    });
    let filtered_icon_count = Signal::derive(move || filtered_icons.with(Vec::len));
    let pagination_data = use_pagination(
        filtered_icon_count,
        PROJECT_ICON_PAGE_SIZE,
        project_icon_page(draft.get_untracked().icon()),
    );
    Effect::new(
        move |previous_filter: Option<(String, ProjectIconFilter)>| {
            let current_filter = (icon_query.get(), icon_filter.get());
            if previous_filter.is_some_and(|previous_filter| previous_filter != current_filter) {
                pagination_data.first();
            }
            current_filter
        },
    );
    let saved_project_id = project_id.to_string();
    let set_profile_project_appearance = use_set_profile_project_appearance(
        move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                toasts.success(format!("Updated appearance for \"{saved_project_id}\""));
                dialog.close();
            }
            Err(error) => toasts.error(error.to_string()),
        },
    );
    let save_profile_name = profile_name;
    let save_project_id = project_id.clone();

    view! {
        <>
            <div class="absolute right-4 top-4 flex min-w-0 items-center gap-2 rounded-xl border border-line bg-surface px-2.5 py-2">
                {move || {
                    let appearance = draft.get();
                    let icon_label = project_icon_label(appearance.icon());
                    view! {
                        <ProjectAppearanceMark appearance=appearance size=20 />
                        <span class="sr-only">{icon_label}</span>
                    }
                }}
                <span class="max-w-24 truncate text-xs font-semibold">
                    {project_id.to_string()}
                </span>
            </div>

            <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
                <div class="flex items-center justify-between gap-3">
                    <div>
                        <p>
                            <Overline>"Icon"</Overline>
                        </p>
                        <p class="mt-1 text-xs text-dim">
                            {format!("{} Lucide icons", PROJECT_ICON_OPTIONS.len())}
                        </p>
                    </div>
                    {move || {
                        let appearance = draft.get();
                        view! {
                            <Badge tone=BadgeTone::Muted>
                                {project_icon_label(appearance.icon())}
                            </Badge>
                        }
                    }}
                </div>
                <label class="mt-3 block">
                    <span class="sr-only">"Search Lucide icons"</span>
                    <TextInput
                        value=icon_query
                        input_type=TextInputType::Search
                        surface=TextInputSurface::Raised
                        placeholder="Search icons: game, pizza, cat..."
                        aria_label="Search Lucide icons"
                        leading=Box::new(|| {
                            view! { <LucideIcon icon=icondata::LuSearch size=18 /> }.into_any()
                        })
                    />
                </label>
                <ToggleGroup
                    presentation=ToggleGroupPresentation::Scrollable
                    aria_label="Icon categories"
                >
                    {ProjectIconFilter::ALL
                        .into_iter()
                        .map(|filter| {
                            view! {
                                <ToggleOption
                                    presentation=ToggleOptionPresentation::Chip
                                    selected=Signal::derive(move || icon_filter.get() == filter)
                                    on_click=Callback::new(move |()| {
                                        icon_filter.set(filter);
                                    })
                                >
                                    {filter.label()}
                                </ToggleOption>
                            }
                        })
                        .collect_view()}
                </ToggleGroup>

                <div class="mt-2 flex items-center justify-between text-xs text-faint">
                    <span>"Choose one"</span>
                    {move || format!("{} matches", filtered_icons.get().len())}
                </div>
                <PaginatedGrid
                    pagination_data=pagination_data
                    aria_label="Lucide icon choices"
                    reserve_pagination_space=true
                >
                    {move || {
                        let icons = filtered_icons.get();
                        let visible_icons = icons[pagination_data.visible_range()]
                            .iter()
                            .copied()
                            .map(|option| {

                                view! {
                                    <SelectableTile
                                        aria_label=option.label
                                        selected=Signal::derive(move || {
                                            draft.get().icon().as_str() == option.id
                                        })
                                        title=option.label
                                        test_id=test_ids::PROJECT_ICON_OPTION.value()
                                        on_click=Callback::new(move |()| {
                                            let Ok(icon) = ProjectIcon::try_new(option.id) else {
                                                toasts.error("The selected icon is invalid");
                                                return;
                                            };
                                            draft
                                                .update(|appearance| {
                                                    *appearance = appearance.clone().with_icon(icon);
                                                });
                                        })
                                    >
                                        <LucideIcon icon=option.data size=20 />
                                        <span class="sr-only">{option.label}</span>
                                    </SelectableTile>
                                }
                            })
                            .collect_view();
                        let placeholder_count = PROJECT_ICON_PAGE_SIZE
                            .get()
                            .saturating_sub(icons[pagination_data.visible_range()].len());

                        view! {
                            <NoticePanel
                                presentation=NoticePanelPresentation::Overlay
                                hidden=Signal::derive(move || {
                                    filtered_icons.with(|icons| !icons.is_empty())
                                })
                            >
                                <LucideIcon icon=icondata::LuSearchX size=22 />
                                <p class="mt-2 text-xs font-semibold text-text">"No icons found"</p>
                                <p class="mt-1 text-xs text-faint">
                                    "Try a broader search or another category."
                                </p>
                            </NoticePanel>
                            {visible_icons}
                            {(0..placeholder_count)
                                .map(|_| {
                                    view! {
                                        <div
                                            class="invisible aspect-square min-h-11"
                                            aria-hidden="true"
                                        ></div>
                                    }
                                })
                                .collect_view()}
                        }
                    }}
                </PaginatedGrid>

                <p class="mb-2 mt-4">
                    <Overline>"Color"</Overline>
                </p>
                <p class="text-xs leading-relaxed text-faint">
                    "Inherit from Loom, with Mimux orange as the fallback, or choose an override."
                </p>
                <div role="group" aria-label="Project color">
                    <div class="mt-2 grid">
                        <SelectableTile
                            presentation=SelectableTilePresentation::Color
                            aria_label="Use project color"
                            title="Inherit from Loom, then Mimux orange"
                            selected=Signal::derive(move || {
                                draft.get().color_override().is_none()
                            })
                            on_click=Callback::new(move |()| {
                                draft
                                    .update(|appearance| {
                                        *appearance = ProjectAppearance::with_inherited_color(
                                            appearance.icon().clone(),
                                            inherited_color,
                                        );
                                    });
                            })
                        >
                            <span class="flex items-center gap-2">
                                <span
                                    class="h-5 w-5 rounded-full border-2 border-white/30"
                                    style=format!(
                                        "background:{}",
                                        project_color_css(inherited_color),
                                    )
                                    aria-hidden="true"
                                ></span>
                                <span class="max-w-full truncate px-1 text-xs font-semibold text-dim">
                                    "Project color"
                                </span>
                            </span>
                        </SelectableTile>
                    </div>
                    <div class="mt-2 grid grid-cols-5 gap-2">
                        {PROJECT_COLOR_OPTIONS
                            .into_iter()
                            .map(|option| {
                                let color = option.color;
                                let css = project_color_css(color);
                                view! {
                                    <SelectableTile
                                        presentation=SelectableTilePresentation::Color
                                        aria_label=option.label
                                        selected=Signal::derive(move || {
                                            draft.get().color_override() == Some(color)
                                        })
                                        on_click=Callback::new(move |()| {
                                            draft
                                                .update(|appearance| {
                                                    *appearance = ProjectAppearance::with_color_override(
                                                        appearance.icon().clone(),
                                                        color,
                                                    );
                                                });
                                        })
                                    >
                                        <span
                                            class="h-5 w-5 rounded-full border-2 border-white/30"
                                            style=format!("background:{css}")
                                            aria-hidden="true"
                                        ></span>
                                        <span class="max-w-full truncate px-1 text-xs font-semibold text-dim">
                                            {option.label}
                                        </span>
                                    </SelectableTile>
                                }
                            })
                            .collect_view()}
                    </div>
                </div>
            </div>

            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>"Cancel"</DialogCloseButton>
                <Button
                    variant=ButtonVariant::Primary
                    loading=set_profile_project_appearance.pending()
                    on_click=Callback::new(move |()| {
                        set_profile_project_appearance
                            .dispatch_local(SetProfileProjectAppearance {
                                profile_name: save_profile_name.clone(),
                                project_id: save_project_id.clone(),
                                appearance: draft.get_untracked(),
                            });
                    })
                >
                    "Save"
                </Button>
            </DialogActions>
        </>
    }
}
