use std::num::NonZeroUsize;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, set_project_appearance_error_message, use_i18n};
use mimux_models::{ProjectAppearance, ProjectColor, ProjectIcon, ProjectId};
use mimux_ui_contracts::test_ids;

use crate::{
    entities::{
        profiles::project_appearance::{
            PROJECT_COLOR_OPTIONS, ProjectAppearanceMark, ProjectColorName, ProjectColorSample,
            project_icon_label,
        },
        project_icon_catalog::PROJECT_ICON_OPTIONS,
        projects::api::{SetProjectAppearance, use_set_project_appearance},
    },
    shared::{
        grpc::{EndpointApiError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            button::{Button, ButtonVariant},
            color_input::ColorInput,
            dialog::{
                DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot,
                DialogSheet, DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            eyebrow::Overline,
            lucide_icon::LucideIcon,
            notice_panel::{NoticePanel, NoticePanelPresentation},
            paginated_grid::{PaginatedGrid, use_pagination},
            selectable_tile::{SelectableTile, SelectableTilePresentation},
            tab_rail::{
                TabRail, TabRailItem, TabRailItemTrigger, TabRailLabel, TabRailPresentation,
            },
            text_input::{TextInput, TextInputSurface, TextInputType},
        },
    },
};

const PROJECT_ICON_PAGE_SIZE: NonZeroUsize = NonZeroUsize::new(30).unwrap();

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ProjectIconFilter {
    #[default]
    All,
    Gaming,
    Food,
    Animals,
    Build,
}

impl ProjectIconFilter {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Gaming,
        Self::Food,
        Self::Animals,
        Self::Build,
    ];
}

#[component]
pub(super) fn ProjectAppearanceDialog(
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
) -> impl IntoView {
    view! {
        <DialogRoot>
            <ProjectAppearanceDialogContent project_id=project_id.clone() appearance />
        </DialogRoot>
    }
}

#[component]
fn ProjectAppearanceDialogContent(
    project_id: ProjectId,
    appearance: Signal<Option<ProjectAppearance>>,
) -> impl IntoView {
    let draft = use_project_appearance_draft(appearance);
    let i18n = use_i18n();
    let project_label = project_id.to_string();

    view! {
        <DialogTrigger
            presentation=DialogTriggerPresentation::IconTile
            aria_label=td_string!(
                i18n.get_locale(),
                project_appearance.edit,
                project_id = project_label.as_str()
            )
        >
            <LucideIcon icon=icondata::LuPalette size=18 />
        </DialogTrigger>
        <DialogSheet
            title=t_string!(i18n, project_appearance.title)
            description=t_string!(i18n, project_appearance.description)
            presentation=DialogSheetPresentation::Floating
        >
            <ProjectAppearanceEditor project_id=project_id.clone() draft />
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
    project_id: ProjectId,
    draft: RwSignal<ProjectAppearance>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let custom_color_input_id = format!("project-custom-color-{}", project_id.as_ref());
    let custom_color_label_id = custom_color_input_id.clone();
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
    let set_project_appearance =
        use_set_project_appearance(move |result: Result<(), EndpointApiError>| match result {
            Ok(()) => {
                toasts.success(td_string!(
                    i18n.get_locale_untracked(),
                    project_appearance.updated,
                    project_id = saved_project_id.as_str()
                ));
                dialog.close();
            }
            Err(error) => {
                toasts.error(report_request_error(
                    "updating project appearance failed",
                    i18n.get_locale_untracked(),
                    &error,
                    set_project_appearance_error_message,
                ));
            }
        });
    let save_project_id = project_id.clone();

    view! {
        <>
            <div class="absolute right-4 top-4 flex min-w-0 items-center gap-2 rounded-xl border border-line bg-surface px-2.5 py-2">
                {move || {
                    let appearance = draft.get();
                    let icon_label = project_icon_label(appearance.icon())
                        .map_or_else(
                            || { t_string!(i18n, project_appearance.custom_icon).to_owned() },
                            str::to_owned,
                        );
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
                            <Overline>{move || t_string!(i18n, project_appearance.icon)}</Overline>
                        </p>
                        <p class="mt-1 text-xs text-dim">
                            {td_string!(
                                i18n.get_locale(),
                                project_appearance.icon_count,
                                count = PROJECT_ICON_OPTIONS.len()
                            )}
                        </p>
                    </div>
                    {move || {
                        let appearance = draft.get();
                        let icon_label = project_icon_label(appearance.icon())
                            .map_or_else(
                                || { t_string!(i18n, project_appearance.custom_icon).to_owned() },
                                str::to_owned,
                            );
                        view! { <Badge tone=BadgeTone::Muted>{icon_label}</Badge> }
                    }}
                </div>
                <label class="mt-3 block">
                    <span class="sr-only">
                        {move || t_string!(i18n, project_appearance.search)}
                    </span>
                    <TextInput
                        value=icon_query
                        test_id=test_ids::PROJECT_ICON_SEARCH.value()
                        input_type=TextInputType::Search
                        surface=TextInputSurface::Raised
                        placeholder=t_string!(i18n, project_appearance.search_placeholder)
                        aria_label=t_string!(i18n, project_appearance.search)
                        leading=Box::new(|| {
                            view! { <LucideIcon icon=icondata::LuSearch size=18 /> }.into_any()
                        })
                    />
                </label>
                <TabRail
                    presentation=TabRailPresentation::Embedded
                    aria_label=t_string!(i18n, project_appearance.categories)
                >
                    {ProjectIconFilter::ALL
                        .into_iter()
                        .map(|filter| {
                            let active = Signal::derive(move || icon_filter.get() == filter);
                            let available = Signal::derive(|| true);
                            let label = Signal::derive(move || {
                                project_icon_filter_label(i18n.get_locale(), filter)
                            });
                            view! {
                                <TabRailItem active available>
                                    <TabRailItemTrigger
                                        active
                                        available
                                        aria_label=label
                                        on_click=Callback::new(move |()| {
                                            icon_filter.set(filter);
                                        })
                                    >
                                        <TabRailLabel>{move || label.get()}</TabRailLabel>
                                    </TabRailItemTrigger>
                                </TabRailItem>
                            }
                        })
                        .collect_view()}
                </TabRail>

                <div class="mt-2 flex items-center justify-between text-xs text-faint">
                    <span>{move || t_string!(i18n, project_appearance.choose_one)}</span>
                    {move || {
                        td_string!(
                            i18n.get_locale(),
                            project_appearance.matches,
                            count = filtered_icons.get().len()
                        )
                    }}
                </div>
                <PaginatedGrid
                    pagination_data=pagination_data
                    aria_label=t_string!(i18n, project_appearance.choices)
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
                                        test_id=test_ids::project_icon_option(option.id)
                                        on_click=Callback::new(move |()| {
                                            let Ok(icon) = ProjectIcon::try_new(option.id) else {
                                                toasts
                                                    .error(
                                                        t_string!(
                                                            i18n,
                                                    project_appearance.invalid_icon
                                                        ),
                                                    );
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
                                <p class="mt-2 text-xs font-semibold text-text">
                                    {move || t_string!(i18n, project_appearance.no_icons)}
                                </p>
                                <p class="mt-1 text-xs text-faint">
                                    {move || t_string!(i18n, project_appearance.no_icons_detail)}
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
                    <Overline>{move || t_string!(i18n, project_appearance.color)}</Overline>
                </p>
                <p class="text-xs leading-relaxed text-faint">
                    {move || t_string!(i18n, project_appearance.color_description)}
                </p>
                <div role="group" aria-label=t_string!(i18n, project_appearance.color_group)>
                    <label
                        for=custom_color_label_id
                        class="mt-2 block rounded-xl border bg-surface p-2"
                        class:border-accent=move || custom_color_selected(&draft.get())
                        class:border-line=move || !custom_color_selected(&draft.get())
                        class=("bg-accent/10", move || custom_color_selected(&draft.get()))
                    >
                        <span class="mb-2 flex items-center justify-between gap-3 px-1">
                            <span class="text-xs font-semibold text-dim">
                                {move || t_string!(i18n, project_appearance.custom_color)}
                            </span>
                            <span class="font-mono text-xs text-faint">
                                {move || draft.get().color().to_string()}
                            </span>
                        </span>
                        <ColorInput
                            id=custom_color_input_id
                            value=Signal::derive(move || draft.get().color().to_string())
                            aria_label=t_string!(i18n, project_appearance.custom_color_input)
                            test_id=test_ids::PROJECT_CUSTOM_COLOR_INPUT.value()
                            on_input=Callback::new(move |value| {
                                let Ok(color) = ProjectColor::try_new(value) else {
                                    toasts.error(t_string!(i18n, project_appearance.invalid_color));
                                    return;
                                };
                                draft
                                    .update(|appearance| {
                                        *appearance = ProjectAppearance::with_color_override(
                                            appearance.icon().clone(),
                                            color,
                                        );
                                    });
                            })
                        />
                    </label>
                    <div class="mt-2 grid grid-cols-5 gap-2">
                        {PROJECT_COLOR_OPTIONS
                            .into_iter()
                            .map(|option| {
                                let color = option.color;
                                let label = project_color_name(i18n.get_locale(), option.name);
                                view! {
                                    <SelectableTile
                                        presentation=SelectableTilePresentation::Color
                                        aria_label=label.clone()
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
                                        <ProjectColorSample color label=label />
                                    </SelectableTile>
                                }
                            })
                            .collect_view()}
                    </div>
                </div>
            </div>

            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>{move || t_string!(i18n, common.cancel)}</DialogCloseButton>
                <Button
                    variant=ButtonVariant::Primary
                    loading=set_project_appearance.pending()
                    on_click=Callback::new(move |()| {
                        set_project_appearance
                            .dispatch_local(SetProjectAppearance {
                                project_id: save_project_id.clone(),
                                appearance: draft.get_untracked(),
                            });
                    })
                >
                    {move || t_string!(i18n, common.save)}
                </Button>
            </DialogActions>
        </>
    }
}

fn project_icon_matches(
    option: &crate::entities::project_icon_catalog::ProjectIconOption,
    query: &str,
    filter: ProjectIconFilter,
) -> bool {
    (query.is_empty() || option.id.contains(query))
        && match filter {
            ProjectIconFilter::All => true,
            ProjectIconFilter::Gaming => icon_id_contains_any(
                option.id,
                &[
                    "badge",
                    "chess",
                    "crosshair",
                    "dice",
                    "game",
                    "goal",
                    "joystick",
                    "medal",
                    "puzzle",
                    "shield",
                    "sword",
                    "target",
                    "trophy",
                ],
            ),
            ProjectIconFilter::Food => icon_id_contains_any(
                option.id,
                &[
                    "apple",
                    "banana",
                    "cake",
                    "candy",
                    "carrot",
                    "cherry",
                    "coffee",
                    "cookie",
                    "cooking",
                    "croissant",
                    "egg",
                    "fish",
                    "grape",
                    "ice-cream",
                    "lemon",
                    "milk",
                    "pizza",
                    "popcorn",
                    "salad",
                    "sandwich",
                    "soup",
                    "utensils",
                    "wine",
                ],
            ),
            ProjectIconFilter::Animals => icon_id_contains_any(
                option.id,
                &[
                    "bird", "bug", "cat", "chicken", "cow", "dog", "fish", "horse", "paw", "pig",
                    "rabbit", "rat", "snail", "squirrel", "turtle", "worm",
                ],
            ),
            ProjectIconFilter::Build => icon_id_contains_any(
                option.id,
                &[
                    "braces",
                    "code",
                    "component",
                    "container",
                    "database",
                    "git",
                    "layers",
                    "package",
                    "server",
                    "settings",
                    "terminal",
                    "wrench",
                ],
            ),
        }
}

fn icon_id_contains_any(icon_id: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| icon_id.contains(term))
}

fn project_icon_page(icon: &ProjectIcon) -> u32 {
    PROJECT_ICON_OPTIONS
        .iter()
        .position(|option| option.id == icon.as_str())
        .map(|position| position / PROJECT_ICON_PAGE_SIZE.get() + 1)
        .and_then(|page| u32::try_from(page).ok())
        .unwrap_or(1)
}

fn custom_color_selected(appearance: &ProjectAppearance) -> bool {
    appearance.color_override().is_none()
        || !PROJECT_COLOR_OPTIONS
            .iter()
            .any(|option| Some(option.color) == appearance.color_override())
}

fn project_icon_filter_label(locale: Locale, filter: ProjectIconFilter) -> String {
    let label = match filter {
        ProjectIconFilter::All => td_string!(locale, project_appearance.category_all),
        ProjectIconFilter::Gaming => td_string!(locale, project_appearance.category_gaming),
        ProjectIconFilter::Food => td_string!(locale, project_appearance.category_food),
        ProjectIconFilter::Animals => td_string!(locale, project_appearance.category_animals),
        ProjectIconFilter::Build => td_string!(locale, project_appearance.category_build),
    };
    label.to_owned()
}

fn project_color_name(locale: Locale, name: ProjectColorName) -> String {
    let label = match name {
        ProjectColorName::MimuxOrange => {
            td_string!(locale, project_appearance.color_mimux_orange)
        }
        ProjectColorName::Pink => td_string!(locale, project_appearance.color_pink),
        ProjectColorName::Red => td_string!(locale, project_appearance.color_red),
        ProjectColorName::Amber => td_string!(locale, project_appearance.color_amber),
        ProjectColorName::Lime => td_string!(locale, project_appearance.color_lime),
        ProjectColorName::Green => td_string!(locale, project_appearance.color_green),
        ProjectColorName::Teal => td_string!(locale, project_appearance.color_teal),
        ProjectColorName::Cyan => td_string!(locale, project_appearance.color_cyan),
        ProjectColorName::Blue => td_string!(locale, project_appearance.color_blue),
        ProjectColorName::Violet => td_string!(locale, project_appearance.color_violet),
    };
    label.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_color_covers_inherited_and_non_preset_colors() {
        let icon = ProjectIcon::default();
        let inherited = ProjectAppearance::with_inherited_color(
            icon.clone(),
            ProjectColor::try_new("#123abc").unwrap(),
        );
        let custom = ProjectAppearance::with_color_override(
            icon.clone(),
            ProjectColor::try_new("#123abc").unwrap(),
        );
        let preset =
            ProjectAppearance::with_color_override(icon, ProjectColor::try_new("#39a89f").unwrap());

        assert!(custom_color_selected(&inherited));
        assert!(custom_color_selected(&custom));
        assert!(!custom_color_selected(&preset));
    }
}
