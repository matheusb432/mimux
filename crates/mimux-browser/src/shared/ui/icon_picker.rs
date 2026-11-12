use std::num::NonZeroUsize;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::rgb_color::RgbColor;

use super::{
    badge::{Badge, BadgeTone},
    button::{Button, ButtonVariant},
    dialog::{DialogModal, DialogModalSize, DialogRoot},
    eyebrow::Overline,
    lucide_icon::LucideIcon,
    notice_panel::{NoticePanel, NoticePanelPresentation},
    paginated_grid::{PaginatedGrid, PaginationData, use_pagination},
    selectable_tile::SelectableTile,
    tab_rail::{TabRail, TabRailItem, TabRailItemTrigger, TabRailLabel, TabRailPresentation},
    text_input::{TextInput, TextInputSurface, TextInputType},
};

const ICON_PICKER_PAGE_SIZE: NonZeroUsize = NonZeroUsize::new(30).unwrap();

/// Describes one selectable icon without assigning product meaning to its identifier.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct IconPickerOption {
    id: &'static str,
    label: &'static str,
    icon: icondata::Icon,
}

impl IconPickerOption {
    /// Constructs an icon option from stable catalogue data.
    #[must_use]
    pub const fn new(id: &'static str, label: &'static str, icon: icondata::Icon) -> Self {
        Self { id, label, icon }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum IconPickerCategory {
    #[default]
    All,
    Gaming,
    Food,
    Animals,
    Build,
}

impl IconPickerCategory {
    const ALL: [Self; 5] = [
        Self::All,
        Self::Gaming,
        Self::Food,
        Self::Animals,
        Self::Build,
    ];
}

/// Renders a searchable, categorized, and paginated icon catalogue.
#[component]
pub fn IconPicker(
    options: Vec<IconPickerOption>,
    #[prop(into)] selected_id: Signal<String>,
    on_change: Callback<String>,
    #[prop(optional, into)] selected_color: Signal<Option<RgbColor>>,
    #[prop(into)] search_test_id: String,
    option_test_id: Callback<String, String>,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let i18n = use_i18n();
    let options = StoredValue::new(options);
    let selected_id: Signal<String> = Memo::new(move |_| selected_id.get()).into();
    let trigger_test_id = format!("{search_test_id}-trigger");
    let search_test_id = StoredValue::new(search_test_id);
    let option_test_id = StoredValue::new(option_test_id);
    let query = RwSignal::new(String::new());
    let category = RwSignal::new(IconPickerCategory::default());
    let filtered_options = Memo::new(move |_| {
        let query = query.get().trim().to_ascii_lowercase();
        let category = category.get();
        options.with_value(|options| {
            options
                .iter()
                .filter(|option| icon_matches(option, &query, category))
                .copied()
                .collect::<Vec<_>>()
        })
    });
    let filtered_option_count = Signal::derive(move || filtered_options.with(Vec::len));
    let page_initial = options.with_value(|options| {
        icon_page(options, &selected_id.get_untracked(), ICON_PICKER_PAGE_SIZE)
    });
    let pagination_data =
        use_pagination(filtered_option_count, ICON_PICKER_PAGE_SIZE, page_initial);
    Effect::new(
        move |filter_previous: Option<(String, IconPickerCategory)>| {
            let filter = (query.get(), category.get());
            if filter_previous.is_some_and(|previous| previous != filter) {
                pagination_data.first();
            }
            filter
        },
    );

    view! {
        <DialogRoot open trigger_test_id=trigger_test_id.clone()>
            <IconPickerSelection
                options
                selected_id
                selected_color
                trigger_test_id=trigger_test_id.clone()
                on_open=Callback::new(move |()| open.set(true))
            />
            <DialogModal
                description=""
                title=t_string!(i18n, icon_picker.change).to_owned()
                close_label=t_string!(i18n, common.close).to_owned()
                size=DialogModalSize::Expanded
            >
                <IconPickerHeader options selected_id />
                <IconPickerFilters
                    query
                    category
                    match_count=filtered_option_count
                    search_test_id=search_test_id.get_value()
                />
                <IconPickerChoices
                    filtered_options=Signal::from(filtered_options)
                    pagination_data
                    selected_id
                    selected_color
                    on_change=Callback::new(move |id| {
                        on_change.run(id);
                        open.set(false);
                    })
                    option_test_id
                />
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn IconPickerSelection(
    options: StoredValue<Vec<IconPickerOption>>,
    selected_id: Signal<String>,
    selected_color: Signal<Option<RgbColor>>,
    trigger_test_id: String,
    on_open: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="ui-icon-picker-value">
            <span
                class="profile-appearance-mark ui-icon-picker-mark"
                style:color=move || selected_color.get().map(|color| color.to_string())
            >
                {move || {
                    options
                        .with_value(|options| {
                            options
                                .iter()
                                .find(|option| selected_id.with(|id| id == option.id))
                                .map(|option| {
                                    view! { <LucideIcon icon=option.icon size=24 /> }
                                })
                        })
                }}
            </span>
            <span class="ui-icon-picker-value-label">
                {move || {
                    options
                        .with_value(|options| {
                            options
                                .iter()
                                .find(|option| selected_id.with(|id| id == option.id))
                                .map(|option| option.label)
                        })
                        .unwrap_or("Icon")
                }}
            </span>
            <Button variant=ButtonVariant::Secondary test_id=trigger_test_id on_click=on_open>
                {move || t_string!(i18n, icon_picker.change)}
            </Button>
        </div>
    }
}

#[component]
fn IconPickerHeader(
    options: StoredValue<Vec<IconPickerOption>>,
    selected_id: Signal<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let option_count = options.with_value(Vec::len);

    view! {
        <div class="ui-icon-picker-header">
            <div>
                <p>
                    <Overline>{move || t_string!(i18n, icon_picker.title)}</Overline>
                </p>
                <p class="ui-icon-picker-description">
                    {move || {
                        td_string!(i18n.get_locale(), icon_picker.count, count = option_count)
                    }}
                </p>
            </div>
            <Badge tone=BadgeTone::Muted>
                {move || {
                    let selected_id = selected_id.get();
                    options
                        .with_value(|options| {
                            options
                                .iter()
                                .find(|option| option.id == selected_id)
                                .map(|option| option.label.to_owned())
                        })
                        .unwrap_or_else(|| t_string!(i18n, icon_picker.custom).to_owned())
                }}
            </Badge>
        </div>
    }
}

#[component]
fn IconPickerFilters(
    query: RwSignal<String>,
    category: RwSignal<IconPickerCategory>,
    match_count: Signal<usize>,
    search_test_id: String,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <label class="ui-icon-picker-search">
            <span class="ui-accessible-label">{move || t_string!(i18n, icon_picker.search)}</span>
            <TextInput
                value=query
                on_input=Callback::new(move |value| query.set(value))
                test_id=search_test_id
                input_type=TextInputType::Search
                surface=TextInputSurface::Raised
                placeholder=t_string!(i18n, icon_picker.search_placeholder).to_owned()
                aria_label=t_string!(i18n, icon_picker.search).to_owned()
                leading=Box::new(|| {
                    view! { <LucideIcon icon=icondata::LuSearch size=18 /> }.into_any()
                })
            />
        </label>
        <TabRail
            presentation=TabRailPresentation::Embedded
            aria_label=t_string!(i18n, icon_picker.categories).to_owned()
        >
            {IconPickerCategory::ALL
                .into_iter()
                .map(|candidate| {
                    let active = Signal::derive(move || category.get() == candidate);
                    let available = Signal::derive(|| true);
                    let label = icon_category_label(i18n.get_locale(), candidate);
                    let aria_label = Signal::derive({
                        let label = label.clone();
                        move || label.clone()
                    });
                    view! {
                        <TabRailItem active available>
                            <TabRailItemTrigger
                                active
                                available
                                aria_label
                                on_click=Callback::new(move |()| category.set(candidate))
                            >
                                <TabRailLabel>{label}</TabRailLabel>
                            </TabRailItemTrigger>
                        </TabRailItem>
                    }
                })
                .collect_view()}
        </TabRail>

        <div class="ui-icon-picker-summary">
            <span>{move || t_string!(i18n, icon_picker.choose_one)}</span>
            <span>
                {move || {
                    td_string!(
                        i18n.get_locale(),
                        icon_picker.matches,
                        count = match_count.get()
                    )
                }}
            </span>
        </div>
    }
}

#[component]
fn IconPickerChoices(
    filtered_options: Signal<Vec<IconPickerOption>>,
    pagination_data: PaginationData,
    selected_id: Signal<String>,
    selected_color: Signal<Option<RgbColor>>,
    on_change: Callback<String>,
    option_test_id: StoredValue<Callback<String, String>>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <PaginatedGrid
            pagination_data
            aria_label=t_string!(i18n, icon_picker.choices).to_owned()
            reserve_pagination_space=true
        >
            {move || {
                let filtered_options = filtered_options.get();
                let visible_range = pagination_data.visible_range();
                let visible_options = filtered_options[visible_range.clone()]
                    .iter()
                    .copied()
                    .map(|option| {
                        let option_id = option.id.to_owned();
                        let selected_option_id = option_id.clone();
                        let changed_option_id = option_id.clone();
                        let test_id = option_test_id.get_value().run(option_id);
                        view! {
                            <SelectableTile
                                aria_label=option.label
                                selected=Signal::derive(move || {
                                    selected_id.get() == selected_option_id
                                })
                                title=option.label
                                test_id
                                on_click=Callback::new(move |()| {
                                    on_change.run(changed_option_id.clone());
                                })
                            >
                                <span
                                    class="ui-icon-picker-page"
                                    style:color=move || {
                                        selected_id
                                            .with(|id| id == option.id)
                                            .then(|| selected_color.get())
                                            .flatten()
                                            .map(|color| color.to_string())
                                    }
                                >
                                    <LucideIcon icon=option.icon size=20 />
                                </span>
                                <span class="ui-accessible-label">{option.label}</span>
                            </SelectableTile>
                        }
                    })
                    .collect_view();
                let placeholder_count = ICON_PICKER_PAGE_SIZE
                    .get()
                    .saturating_sub(filtered_options[visible_range].len());
                let has_options = !filtered_options.is_empty();

                view! {
                    <NoticePanel
                        presentation=NoticePanelPresentation::Overlay
                        hidden=Signal::derive(move || has_options)
                    >
                        <LucideIcon icon=icondata::LuSearchX size=22 />
                        <p class="ui-icon-picker-section-title">
                            {move || t_string!(i18n, icon_picker.no_icons)}
                        </p>
                        <p class="ui-icon-picker-section-description">
                            {move || t_string!(i18n, icon_picker.no_icons_detail)}
                        </p>
                    </NoticePanel>
                    {visible_options}
                    {(0..placeholder_count)
                        .map(|_| {
                            view! {
                                <div class="ui-icon-picker-placeholder" aria-hidden="true"></div>
                            }
                        })
                        .collect_view()}
                }
            }}
        </PaginatedGrid>
    }
}

fn icon_category_label(locale: Locale, category: IconPickerCategory) -> String {
    match category {
        IconPickerCategory::All => td_string!(locale, icon_picker.category_all).to_owned(),
        IconPickerCategory::Gaming => td_string!(locale, icon_picker.category_gaming).to_owned(),
        IconPickerCategory::Food => td_string!(locale, icon_picker.category_food).to_owned(),
        IconPickerCategory::Animals => td_string!(locale, icon_picker.category_animals).to_owned(),
        IconPickerCategory::Build => td_string!(locale, icon_picker.category_build).to_owned(),
    }
}

fn icon_matches(option: &IconPickerOption, query: &str, category: IconPickerCategory) -> bool {
    (query.is_empty()
        || option.id.contains(query)
        || option.label.to_ascii_lowercase().contains(query))
        && match category {
            IconPickerCategory::All => true,
            IconPickerCategory::Gaming => icon_id_contains_any(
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
            IconPickerCategory::Food => icon_id_contains_any(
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
            IconPickerCategory::Animals => icon_id_contains_any(
                option.id,
                &[
                    "bird", "bug", "cat", "chicken", "cow", "dog", "fish", "horse", "paw", "pig",
                    "rabbit", "rat", "snail", "squirrel", "turtle", "worm",
                ],
            ),
            IconPickerCategory::Build => icon_id_contains_any(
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

fn icon_page(options: &[IconPickerOption], selected_id: &str, page_size: NonZeroUsize) -> u32 {
    options
        .iter()
        .position(|option| option.id == selected_id)
        .map(|position| position / page_size.get() + 1)
        .and_then(|page| u32::try_from(page).ok())
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTIONS: [IconPickerOption; 4] = [
        IconPickerOption::new("gamepad-2", "Gamepad 2", icondata::LuGamepad2),
        IconPickerOption::new("git-branch", "Git branch", icondata::LuGitBranch),
        IconPickerOption::new("pizza", "Pizza", icondata::LuPizza),
        IconPickerOption::new("terminal", "Terminal", icondata::LuSquareTerminal),
    ];

    #[test]
    fn filtering_combines_text_and_category_matches() {
        assert!(icon_matches(
            &OPTIONS[0],
            "gamepad",
            IconPickerCategory::Gaming,
        ));
        assert!(!icon_matches(
            &OPTIONS[0],
            "gamepad",
            IconPickerCategory::Food,
        ));
        assert!(icon_matches(
            &OPTIONS[3],
            "terminal",
            IconPickerCategory::Build,
        ));
        assert!(icon_matches(
            &OPTIONS[1],
            "git branch",
            IconPickerCategory::All,
        ));
    }

    #[test]
    fn selected_icon_page_uses_the_catalog_position() {
        let page_size = NonZeroUsize::new(2).unwrap();

        assert_eq!(icon_page(&OPTIONS, "terminal", page_size), 2);
        assert_eq!(icon_page(&OPTIONS, "missing", page_size), 1);
    }
}
