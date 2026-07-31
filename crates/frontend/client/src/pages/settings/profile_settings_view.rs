use biji_ui::components::dialog;
use leptos::prelude::*;
use models::{ProfileName, Profiles, ProjectAppearance, ProjectColor, ProjectIcon, SessionName};

use super::{SettingsNavigation, add_project_dialog::AddProjectDialog};
use crate::{
    entities::profiles::{
        DeleteProfileProject, MoveProfileProject, MoveProfileProjectDirection,
        PROJECT_ICON_OPTIONS, ProjectAppearanceMark, ProjectIconOption, SetProfileFileAccess,
        SetProfileProjectAppearance, invalidate_profile_queries, project_color_css,
        project_color_label, project_icon_label, use_create_profile, use_delete_profile,
        use_delete_profile_project, use_get_profiles, use_get_projects, use_move_profile_project,
        use_set_active_profile, use_set_profile_file_access, use_set_profile_project_appearance,
    },
    shared::{
        http::ClientApiError,
        toast::ToastContext,
        ui::{
            AppBar, Card, DialogActionButton, DialogActions, DialogCard, DialogIntro, EmptyState,
            Eyebrow, FieldLabel, IconButton, LucideIcon, RadioIndicator, ScreenBody,
        },
    },
};

#[derive(Debug, PartialEq, Eq)]
enum ProfileNameError {
    Blank,
    Duplicate(String),
}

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

    const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Gaming => "Gaming",
            Self::Food => "Food",
            Self::Animals => "Animals",
            Self::Build => "Build",
        }
    }
}

fn project_icon_matches(
    option: &ProjectIconOption,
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

fn validate_profile_name(
    profiles: &Profiles,
    profile_name_input: &str,
) -> Result<ProfileName, ProfileNameError> {
    let profile_name = ProfileName::try_new(profile_name_input.to_string())
        .map_err(|_| ProfileNameError::Blank)?;
    if profiles.profile(profile_name.as_str()).is_some() {
        return Err(ProfileNameError::Duplicate(
            profile_name.as_str().to_string(),
        ));
    }
    Ok(profile_name)
}

fn move_command(
    profile_name: &str,
    project_session_names: &[SessionName],
    position: usize,
    direction: MoveProfileProjectDirection,
) -> Option<MoveProfileProject> {
    let project_session_name = project_session_names.get(position)?.clone();
    let adjacent_position = match direction {
        MoveProfileProjectDirection::Up => position.checked_sub(1)?,
        MoveProfileProjectDirection::Down => position.checked_add(1)?,
    };
    let adjacent_project_session_name = project_session_names.get(adjacent_position)?.clone();

    Some(MoveProfileProject {
        profile_name: ProfileName::try_new(profile_name).ok()?,
        project_session_name,
        position: position.try_into().ok()?,
        direction,
        adjacent_project_session_name,
    })
}

fn move_command_from_profiles(
    profiles: &Profiles,
    profile_name: &str,
    project_session_name: &str,
    direction: MoveProfileProjectDirection,
) -> Option<MoveProfileProject> {
    let project_session_names = profiles.profile(profile_name)?.projects();
    let position = project_session_names
        .iter()
        .position(|candidate| candidate.as_ref() == project_session_name)?;
    move_command(profile_name, project_session_names, position, direction)
}

/// Shows a compact profile overview before entering one profile's details.
#[component]
pub fn ProfileSettingsView() -> impl IntoView {
    let navigation = use_context::<SettingsNavigation>().expect("SettingsNavigation ctx");
    let selected_profile_name = RwSignal::new(None::<String>);

    view! {
        {move || {
            if let Some(profile_name) = selected_profile_name.get() {
                view! { <ProfileDetail profile_name selected_profile_name /> }.into_any()
            } else {
                view! {
                    <ProfileOverview
                        selected_profile_name
                        on_back=Callback::new(move |()| navigation.open_application())
                    />
                }
                    .into_any()
            }
        }}
    }
}

#[component]
fn ProfileOverview(
    selected_profile_name: RwSignal<Option<String>>,
    on_back: Callback<()>,
) -> impl IntoView {
    let profiles_resource = use_get_profiles();

    view! {
        <div class="screen">
            <AppBar title="Profiles" on_back=on_back />
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                <Eyebrow>"profiles"</Eyebrow>
                <Transition fallback=move || {
                    view! { <EmptyState>"loading…"</EmptyState> }
                }>
                    {move || match profiles_resource.get() {
                        None => ().into_any(),
                        Some(Err(error)) => {
                            view! {
                                <EmptyState>
                                    <span class="block">{error.to_string()}</span>
                                    <button
                                        type="button"
                                        class="mt-3 rounded-[9px] border border-line bg-surface px-4 py-[9px] text-xs font-semibold text-accent [font:inherit] cursor-pointer"
                                        on:click=move |_| {
                                            invalidate_profile_queries();
                                        }
                                    >
                                        "Retry"
                                    </button>
                                </EmptyState>
                            }
                                .into_any()
                        }
                        Some(Ok(profiles)) if profiles.profiles().is_empty() => {
                            view! { <EmptyState>"No profiles yet — add one below."</EmptyState> }
                                .into_any()
                        }
                        Some(Ok(profiles)) => {
                            let active_profile_name = profiles
                                .active_profile_name()
                                .map(|profile_name| profile_name.as_str().to_string());
                            let rows = profiles
                                .profiles()
                                .iter()
                                .enumerate()
                                .map(|(index, profile)| {
                                    (
                                        index,
                                        profile.name().as_str().to_string(),
                                        profile.projects().len(),
                                        active_profile_name.as_deref()
                                            == Some(profile.name().as_str()),
                                    )
                                })
                                .collect::<Vec<_>>();
                            view! {
                                <Card>
                                    <For
                                        each=move || rows.clone()
                                        key=|(_, profile_name, _, is_active)| {
                                            (profile_name.clone(), *is_active)
                                        }
                                        let:row
                                    >
                                        {
                                            let (index, profile_name, project_count, is_active) = row;
                                            let selected_profile_name_value = profile_name.clone();
                                            let project_label = if project_count == 1 {
                                                "1 project".to_string()
                                            } else {
                                                format!("{project_count} projects")
                                            };
                                            view! {
                                                <button
                                                    id=format!("profile-trigger-{index}")
                                                    data-testid=format!("profile-row-{index}")
                                                    type="button"
                                                    class="flex min-h-[60px] w-full items-center gap-3 border-0 border-b last:border-b-0 border-line bg-transparent px-3 py-2 text-left text-text [font:inherit] cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
                                                    on:click=move |_| {
                                                        selected_profile_name
                                                            .set(Some(selected_profile_name_value.clone()));
                                                    }
                                                >
                                                    <span class="grid h-10 w-10 shrink-0 place-items-center rounded-[11px] bg-surface2 text-accent">
                                                        <LucideIcon icon=icondata::LuUserRound size=21 />
                                                    </span>
                                                    <span class="min-w-0 flex-1">
                                                        <span class="block truncate text-[14px] font-semibold">
                                                            {profile_name}
                                                        </span>
                                                        <span class="mt-0.5 block text-[10.5px] text-faint">
                                                            {project_label}
                                                        </span>
                                                    </span>
                                                    {is_active
                                                        .then(|| {
                                                            view! {
                                                                <span class="rounded-full bg-accent/15 px-2 py-1 text-[9px] font-bold uppercase tracking-[0.08em] text-accent">
                                                                    "Active"
                                                                </span>
                                                            }
                                                        })}
                                                    <span class="text-faint">
                                                        <LucideIcon icon=icondata::LuChevronRight size=18 />
                                                    </span>
                                                </button>
                                            }
                                        }
                                    </For>
                                </Card>
                            }
                                .into_any()
                        }
                    }}
                </Transition>
                <Eyebrow>"new profile"</Eyebrow>
                <AddProfileDialog />
            </ScreenBody>
        </div>
    }
}

#[derive(Clone)]
struct ProfileProjectItem {
    project_session_name: String,
    path: Option<String>,
}

#[component]
fn ProfileDetail(
    profile_name: String,
    selected_profile_name: RwSignal<Option<String>>,
) -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let editing = RwSignal::new(false);
    let catalog = use_get_projects();
    let profile_name_for_projects = profile_name.clone();
    let project_session_names = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| profiles.profile(&profile_name_for_projects))
                .map(|profile| {
                    profile
                        .projects()
                        .iter()
                        .map(|project_session_name| project_session_name.as_ref().to_string())
                        .collect::<Vec<String>>()
                })
                .unwrap_or_default()
        })
    });
    let profile_name_for_active = profile_name.clone();
    let is_active = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| profiles.active_profile_name().map(ProfileName::as_str))
                == Some(profile_name_for_active.as_str())
        })
    });
    let profile_name_for_file_access = profile_name.clone();
    let all_files_enabled = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| profiles.profile(&profile_name_for_file_access))
                .is_some_and(models::Profile::all_files_enabled)
        })
    });
    let profile_name_value =
        ProfileName::try_new(profile_name.clone()).expect("profile data contains a valid name");
    let toasts = expect_context::<ToastContext>();
    let active_profile_name_success = profile_name.clone();
    let set_active_profile =
        use_set_active_profile(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => toasts.success(format!("Switched to \"{active_profile_name_success}\"")),
            Err(error) => toasts.error(error.to_string()),
        });
    let file_access_profile_name_success = profile_name.clone();
    let set_profile_file_access =
        use_set_profile_file_access(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => toasts.success(format!(
                "Updated file access for \"{file_access_profile_name_success}\""
            )),
            Err(error) => toasts.error(error.to_string()),
        });
    let update_pending = set_profile_file_access.pending();
    let active_profile_name = profile_name_value.clone();
    let file_access_profile_name = profile_name_value;
    let row_profile_name = profile_name.clone();
    let file_access_label = format!("Allow all files for {profile_name}");
    let active_profile_label = format!("Set {profile_name} active");
    let edit_profile_name = profile_name.clone();

    view! {
        <div class="screen">
            <AppBar
                title=profile_name.clone()
                on_back=Callback::new(move |()| selected_profile_name.set(None))
                back_label="Back to profiles"
            >
                <button
                    type="button"
                    class="ml-auto min-h-11 rounded-[11px] border-0 bg-transparent px-3 text-[12px] font-bold text-accent cursor-pointer hover:bg-surface focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                    aria-pressed=move || editing.get().to_string()
                    on:click=move |_| editing.update(|value| *value = !*value)
                >
                    {move || if editing.get() { "Done" } else { "Edit" }}
                </button>
            </AppBar>
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                <Eyebrow>"profile"</Eyebrow>
                <Card>
                    <button
                        type="button"
                        class="settings-trow flex min-h-[52px] w-full items-center gap-3 border-0 border-b border-line bg-transparent px-3.5 py-2.5 text-left text-text [font:inherit] cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-default"
                        aria-label=active_profile_label
                        aria-pressed=move || is_active.get().to_string()
                        aria-busy=move || set_active_profile.pending().get().to_string()
                        disabled=move || is_active.get() || set_active_profile.pending().get()
                        on:click=move |_| {
                            set_active_profile.dispatch_local(active_profile_name.clone());
                        }
                    >
                        <span class="grid h-9 w-9 place-items-center rounded-[10px] bg-surface2 text-accent">
                            <LucideIcon icon=icondata::LuUserRound size=19 />
                        </span>
                        <span class="flex flex-1 flex-col gap-0.5 text-[14.5px] font-semibold">
                            "Active profile"
                            <span class="text-[11px] font-normal text-faint">
                                {move || {
                                    if is_active.get() {
                                        "Used by Terminal and Files"
                                    } else {
                                        "Tap to use this profile"
                                    }
                                }}
                            </span>
                        </span>
                        <RadioIndicator active=is_active />
                    </button>
                    <button
                        type="button"
                        class="settings-trow flex min-h-[52px] w-full items-center gap-3 border-0 bg-transparent px-3.5 py-2.5 text-left text-text [font:inherit] cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-50"
                        aria-label=file_access_label
                        aria-pressed=move || all_files_enabled.get().to_string()
                        aria-busy=move || update_pending.get().to_string()
                        disabled=move || update_pending.get()
                        on:click=move |_| {
                            set_profile_file_access
                                .dispatch_local(SetProfileFileAccess {
                                    profile_name: file_access_profile_name.clone(),
                                    all_files_enabled: !all_files_enabled.get_untracked(),
                                });
                        }
                    >
                        <span class="grid h-9 w-9 place-items-center rounded-[10px] bg-surface2 text-accent">
                            <LucideIcon icon=icondata::LuFolderOpen size=19 />
                        </span>
                        <FieldLabel
                            label="All files"
                            hint="Allow files outside this profile's project folders"
                        />
                        <RadioIndicator active=all_files_enabled />
                    </button>
                </Card>

                <Eyebrow>"projects"</Eyebrow>
                {move || {
                    let catalog = catalog.get().and_then(Result::ok).unwrap_or_default();
                    let items = project_session_names
                        .get()
                        .into_iter()
                        .map(|project_session_name| {
                            let path = catalog
                                .iter()
                                .find(|project| {
                                    project.session_name().as_ref() == project_session_name.as_str()
                                })
                                .map(|project| project.path().display().to_string());
                            ProfileProjectItem {
                                project_session_name,
                                path,
                            }
                        })
                        .collect::<Vec<_>>();
                    if items.is_empty() {
                        view! { <EmptyState>"No projects yet."</EmptyState> }.into_any()
                    } else {
                        let row_profile_name = row_profile_name.clone();
                        view! {
                            <div class="overflow-hidden rounded-lg border border-line bg-surface">
                                <For
                                    each=move || items.clone()
                                    key=|item| item.project_session_name.clone()
                                    let:item
                                >
                                    <ProfileProjectRow
                                        profile_name=row_profile_name.clone()
                                        item=item
                                        editing=editing.into()
                                    />
                                </For>
                            </div>
                        }
                            .into_any()
                    }
                }}
                {move || {
                    editing
                        .get()
                        .then(|| {
                            view! {
                                <div class="mt-2 flex gap-2">
                                    <AddProjectDialog
                                        profile_name=edit_profile_name.clone()
                                        profile_project_session_names=project_session_names
                                    />
                                    <DeleteProfileDialog
                                        profile_name=edit_profile_name.clone()
                                        selected_profile_name
                                    />
                                </div>
                            }
                        })
                }}
            </ScreenBody>
        </div>
    }
}

#[component]
fn ProfileProjectRow(
    profile_name: String,
    item: ProfileProjectItem,
    editing: Signal<bool>,
) -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let toasts = expect_context::<ToastContext>();
    let appearance_profile_name = profile_name.clone();
    let appearance_project_session_name = item.project_session_name.clone();
    let appearance = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            let profiles = profiles_result.as_ref()?.as_ref().ok()?;
            let profile = profiles.profile(&appearance_profile_name)?;
            let project_session_name = profile.projects().iter().find(|project_session_name| {
                project_session_name.as_ref() == appearance_project_session_name.as_str()
            })?;
            profile.project_appearance(project_session_name)
        })
    });
    let remove_profile_name = profile_name.clone();
    let remove_project_session_name = item.project_session_name.clone();
    let removed_project_session_name = item.project_session_name.clone();
    let delete_profile_project =
        use_delete_profile_project(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                toasts.success(format!("Removed \"{removed_project_session_name}\""));
            }
            Err(error) => toasts.error(error.to_string()),
        });
    let on_remove = Callback::new(move |()| {
        delete_profile_project.dispatch_local(DeleteProfileProject {
            profile_name: ProfileName::try_new(remove_profile_name.clone())
                .expect("profile data contains a valid name"),
            project_session_name: SessionName::try_new(remove_project_session_name.clone())
                .expect("profile data contains a valid project"),
        });
    });
    let project_session_name = item.project_session_name.clone();
    let moved_project_session_name = project_session_name.clone();
    let move_profile_project =
        use_move_profile_project(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => toasts.success(format!("Moved \"{moved_project_session_name}\"")),
            Err(error) => toasts.error(error.to_string()),
        });
    let can_move_up = can_move_signal(
        profiles_resource,
        profile_name.clone(),
        project_session_name.clone(),
        MoveProfileProjectDirection::Up,
    );
    let can_move_down = can_move_signal(
        profiles_resource,
        profile_name.clone(),
        project_session_name.clone(),
        MoveProfileProjectDirection::Down,
    );
    let move_up = move_callback(
        profiles_resource,
        move_profile_project,
        profile_name.clone(),
        project_session_name.clone(),
        MoveProfileProjectDirection::Up,
    );
    let move_down = move_callback(
        profiles_resource,
        move_profile_project,
        profile_name.clone(),
        project_session_name.clone(),
        MoveProfileProjectDirection::Down,
    );

    view! {
        <div class="flex min-h-[58px] items-center gap-3 border-b last:border-b-0 border-line px-2.5 py-2">
            {move || {
                appearance
                    .get()
                    .map(|appearance| {
                        view! { <ProjectAppearanceMark appearance=appearance size=20 /> }.into_any()
                    })
            }} <span class="min-w-0 flex-1">
                <span class="block truncate text-[13.5px] font-semibold">
                    {item.project_session_name}
                </span>
                <span class="mt-0.5 block truncate font-mono text-[10.5px] text-faint">
                    {item.path.unwrap_or_else(|| "Project tab".to_string())}
                </span>
            </span>
            {move || {
                editing
                    .get()
                    .then(|| {
                        view! {
                            <div class="flex items-center gap-1">
                                <ProjectAppearanceDialog
                                    profile_name=profile_name.clone()
                                    project_session_name=project_session_name.clone()
                                    appearance=appearance
                                />
                                <IconButton
                                    compact=true
                                    aria_label=format!("Move {project_session_name} up")
                                    aria_busy=move_profile_project.pending()
                                    disabled=Signal::derive(move || {
                                        !can_move_up.get() || move_profile_project.pending().get()
                                    })
                                    on_click=move_up
                                >
                                    <LucideIcon icon=icondata::LuChevronUp size=17 />
                                </IconButton>
                                <IconButton
                                    compact=true
                                    aria_label=format!("Move {project_session_name} down")
                                    aria_busy=move_profile_project.pending()
                                    disabled=Signal::derive(move || {
                                        !can_move_down.get() || move_profile_project.pending().get()
                                    })
                                    on_click=move_down
                                >
                                    <LucideIcon icon=icondata::LuChevronDown size=17 />
                                </IconButton>
                                <IconButton
                                    compact=true
                                    danger=true
                                    aria_label=format!(
                                        "Remove {project_session_name} from {profile_name}",
                                    )
                                    aria_busy=delete_profile_project.pending()
                                    disabled=delete_profile_project.pending()
                                    on_click=on_remove
                                >
                                    <LucideIcon icon=icondata::LuTrash2 size=17 />
                                </IconButton>
                            </div>
                        }
                    })
            }}
        </div>
    }
}

#[component]
fn ProjectAppearanceDialog(
    profile_name: String,
    project_session_name: String,
    appearance: Signal<Option<ProjectAppearance>>,
) -> impl IntoView {
    let draft = RwSignal::new(appearance.get_untracked().unwrap_or_default());
    Effect::new(move |_| {
        if let Some(appearance) = appearance.get() {
            draft.set(appearance);
        }
    });

    view! {
        <dialog::RootWith let:dialog_state>
            {
                Effect::new(move |_| {
                    if dialog_state.open.get() {
                        draft.set(appearance.get_untracked().unwrap_or_default());
                    }
                });
                let profile_name = profile_name.clone();
                let project_session_name = project_session_name.clone();
                let project_label = project_session_name.clone();
                view! {
                    <dialog::Trigger class="grid h-8 w-8 place-items-center rounded-md border border-line bg-surface text-text cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent">
                        <span class="sr-only">
                            {format!("Edit {project_label} icon and color")}
                        </span>
                        <LucideIcon icon=icondata::LuPalette size=17 />
                    </dialog::Trigger>
                    <dialog::Overlay class="fixed inset-0 z-20 bg-[rgba(4,8,20,0.68)]" />
                    <dialog::Content class="fixed inset-x-0 bottom-0 z-[21] px-3 pb-[calc(12px+env(safe-area-inset-bottom,0px))]">
                        <ProjectAppearanceEditor
                            profile_name=profile_name.clone()
                            project_session_name=project_session_name.clone()
                            draft=draft
                        />
                    </dialog::Content>
                }
            }
        </dialog::RootWith>
    }
}

#[component]
fn ProjectAppearanceEditor(
    profile_name: String,
    project_session_name: String,
    draft: RwSignal<ProjectAppearance>,
) -> impl IntoView {
    let dialog = dialog::use_dialog();
    let toasts = expect_context::<ToastContext>();
    let icon_query = RwSignal::new(String::new());
    let icon_filter = RwSignal::new(ProjectIconFilter::default());
    let filtered_icons = Signal::derive(move || {
        let query = icon_query.get().trim().to_ascii_lowercase();
        let filter = icon_filter.get();
        PROJECT_ICON_OPTIONS
            .iter()
            .filter(|option| project_icon_matches(option, &query, filter))
            .copied()
            .collect::<Vec<_>>()
    });
    let saved_project_session_name = project_session_name.clone();
    let set_profile_project_appearance = use_set_profile_project_appearance(
        move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                toasts.success(format!(
                    "Updated appearance for \"{saved_project_session_name}\""
                ));
                let _ = dialog.open.try_set(false);
            }
            Err(error) => toasts.error(error.to_string()),
        },
    );
    let save_profile_name =
        ProfileName::try_new(profile_name).expect("profile data contains a valid name");
    let save_project_session_name = SessionName::try_new(project_session_name.clone())
        .expect("profile data contains a valid project");

    view! {
        <div class="bubbly-sheet mx-auto w-full max-w-md origin-bottom overflow-hidden rounded-[22px] border border-line bg-bg shadow-[0_-18px_52px_rgba(0,0,0,0.42)]">
            <div class="flex items-start gap-3 border-b border-line px-4 pb-3 pt-4">
                <div class="min-w-0 flex-1">
                    <h2 class="text-[17px] font-bold tracking-[-0.02em]">"Project appearance"</h2>
                    <p class="mt-1 text-[11px] leading-relaxed text-faint">
                        "Pick an icon that makes this project feel like yours."
                    </p>
                </div>
                <div class="flex min-w-0 items-center gap-2 rounded-[12px] border border-line bg-surface px-2.5 py-2">
                    {move || {
                        let appearance = draft.get();
                        let icon_label = project_icon_label(&appearance.icon());
                        view! {
                            <ProjectAppearanceMark appearance=appearance size=20 />
                            <span class="sr-only">{icon_label}</span>
                        }
                    }}
                    <span class="max-w-24 truncate text-[12px] font-semibold">
                        {project_session_name.clone()}
                    </span>
                </div>
            </div>

            <div class="max-h-[64dvh] overflow-y-auto px-4 py-3">
                <div class="flex items-center justify-between gap-3">
                    <div>
                        <p class="text-[10px] font-bold uppercase tracking-[0.12em] text-faint">
                            "Icon"
                        </p>
                        <p class="mt-1 text-[11px] text-dim">"1600+ Lucide icons"</p>
                    </div>
                    {move || {
                        let appearance = draft.get();
                        view! {
                            <span class="rounded-full bg-surface2 px-2 py-1 text-[10px] font-semibold text-dim">
                                {project_icon_label(&appearance.icon())}
                            </span>
                        }
                    }}
                </div>
                <label class="mt-3 block">
                    <span class="sr-only">"Search Lucide icons"</span>
                    <span class="relative block">
                        <span class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-faint">
                            <LucideIcon icon=icondata::LuSearch size=17 />
                        </span>
                        <input
                            type="search"
                            class="h-11 w-full rounded-[11px] border border-line bg-surface pl-10 pr-3 text-[13px] text-text outline-none placeholder:text-faint focus:border-accent focus:ring-2 focus:ring-accent/25"
                            placeholder="Search icons: game, pizza, cat..."
                            aria-label="Search Lucide icons"
                            prop:value=icon_query
                            on:input=move |event| icon_query.set(event_target_value(&event))
                        />
                    </span>
                </label>
                <div
                    class="mt-3 flex gap-1.5 overflow-x-auto pb-1"
                    role="group"
                    aria-label="Icon categories"
                >
                    {ProjectIconFilter::ALL
                        .into_iter()
                        .map(|filter| {
                            view! {
                                <button
                                    type="button"
                                    class="min-h-9 shrink-0 rounded-full border border-line bg-surface px-3 text-[11px] font-semibold text-dim cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                    class=(
                                        "border-accent bg-accent/15 text-accent",
                                        move || icon_filter.get() == filter,
                                    )
                                    aria-pressed=move || (icon_filter.get() == filter).to_string()
                                    on:click=move |_| {
                                        icon_filter.set(filter);
                                    }
                                >
                                    {filter.label()}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>

                <div class="mt-2 flex items-center justify-between text-[10px] text-faint">
                    <span>"Choose one"</span>
                    {move || format!("{} matches", filtered_icons.get().len())}
                </div>
                <div
                    class="mt-2 grid grid-cols-6 gap-1.5 sm:grid-cols-8"
                    role="group"
                    aria-label="Lucide icon choices"
                >
                    {move || {
                        let icons = filtered_icons.get();
                        if icons.is_empty() {
                            return view! {
                                <div class="col-span-6 rounded-[12px] border border-dashed border-line bg-surface px-3 py-6 text-center sm:col-span-8">
                                    <LucideIcon icon=icondata::LuSearchX size=22 />
                                    <p class="mt-2 text-[12px] font-semibold text-text">
                                        "No icons found"
                                    </p>
                                    <p class="mt-1 text-[10px] text-faint">
                                        "Try a broader search or another category."
                                    </p>
                                </div>
                            }
                                .into_any();
                        }
                        icons
                            .into_iter()
                            .map(|option| {

                                view! {
                                    <button
                                        type="button"
                                        class="group grid aspect-square min-h-11 place-items-center rounded-[10px] border border-line bg-surface text-dim cursor-pointer transition-transform hover:-translate-y-0.5 hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                        class=(
                                            "border-accent bg-accent/15 text-accent",
                                            move || draft.get().icon().as_str() == option.id,
                                        )
                                        aria-label=option.label
                                        aria-pressed=move || {
                                            (draft.get().icon().as_str() == option.id).to_string()
                                        }
                                        title=option.label
                                        data-icon-id=option.id
                                        on:click=move |_| {
                                            let icon = ProjectIcon::try_new(option.id)
                                                .expect("icon catalog contains valid Lucide IDs");
                                            draft
                                                .update(|appearance| {
                                                    *appearance = ProjectAppearance::new(
                                                        icon,
                                                        appearance.color(),
                                                    );
                                                });
                                        }
                                    >
                                        <LucideIcon icon=option.data size=20 />
                                        <span class="sr-only">{option.label}</span>
                                    </button>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }}
                </div>

                <p class="mb-2 mt-4 text-[10px] font-bold uppercase tracking-[0.12em] text-faint">
                    "Color"
                </p>
                <div class="grid grid-cols-5 gap-2" role="group" aria-label="Project color">
                    {ProjectColor::ALL
                        .into_iter()
                        .map(|color| {
                            let css = project_color_css(color);
                            view! {
                                <button
                                    type="button"
                                    class="flex min-h-12 flex-col items-center justify-center gap-1 rounded-[10px] border border-line bg-surface cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                    class=(
                                        "border-accent bg-accent/10",
                                        move || { draft.get().color() == color },
                                    )
                                    aria-label=project_color_label(color)
                                    aria-pressed=move || (draft.get().color() == color).to_string()
                                    on:click=move |_| {
                                        draft
                                            .update(|appearance| {
                                                *appearance = ProjectAppearance::new(
                                                    appearance.icon(),
                                                    color,
                                                );
                                            });
                                    }
                                >
                                    <span
                                        class="h-5 w-5 rounded-full border-2 border-white/30"
                                        style=format!("background:{css}")
                                        aria-hidden="true"
                                    ></span>
                                    <span class="max-w-full truncate px-1 text-[8.5px] font-semibold text-dim">
                                        {project_color_label(color)}
                                    </span>
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </div>

            <DialogActions>
                <dialog::Close class="min-h-11 rounded-[11px] border border-line bg-surface px-4 text-[13px] font-semibold text-text cursor-pointer">
                    "Cancel"
                </dialog::Close>
                <DialogActionButton
                    loading=set_profile_project_appearance.pending()
                    on_click=Callback::new(move |()| {
                        set_profile_project_appearance
                            .dispatch_local(SetProfileProjectAppearance {
                                profile_name: save_profile_name.clone(),
                                project_session_name: save_project_session_name.clone(),
                                appearance: draft.get_untracked(),
                            });
                    })
                >
                    "Save"
                </DialogActionButton>
            </DialogActions>
        </div>
    }
}

/// Tracks whether the project currently has a neighbor in the given direction.
fn can_move_signal(
    profiles_resource: LocalResource<Result<Profiles, ClientApiError>>,
    profile_name: String,
    project_session_name: String,
    direction: MoveProfileProjectDirection,
) -> Signal<bool> {
    Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| {
                    move_command_from_profiles(
                        profiles,
                        &profile_name,
                        &project_session_name,
                        direction,
                    )
                })
                .is_some()
        })
    })
}

/// Issues the move built from the profiles current at click time.
fn move_callback(
    profiles_resource: LocalResource<Result<Profiles, ClientApiError>>,
    move_profile_project: Action<MoveProfileProject, ()>,
    profile_name: String,
    project_session_name: String,
    direction: MoveProfileProjectDirection,
) -> Callback<()> {
    Callback::new(move |()| {
        let command = profiles_resource.with_untracked(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| {
                    move_command_from_profiles(
                        profiles,
                        &profile_name,
                        &project_session_name,
                        direction,
                    )
                })
        });
        if let Some(command) = command {
            move_profile_project.dispatch_local(command);
        }
    })
}

/// Confirms removal of a profile and all of its saved projects.
#[component]
fn DeleteProfileDialog(
    profile_name: String,
    selected_profile_name: RwSignal<Option<String>>,
) -> impl IntoView {
    let toasts = expect_context::<ToastContext>();
    let deleted_profile_name = profile_name.clone();
    let delete_profile =
        use_delete_profile(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                toasts.success(format!("Deleted \"{deleted_profile_name}\""));
                if selected_profile_name.get_untracked().as_deref()
                    == Some(deleted_profile_name.as_str())
                {
                    selected_profile_name.set(None);
                }
            }
            Err(error) => toasts.error(error.to_string()),
        });
    let profile_name_value = RwSignal::new(
        ProfileName::try_new(profile_name.clone()).expect("profile data contains a valid name"),
    );

    view! {
        <dialog::Root>
            {
                let profile_name = profile_name.clone();
                // Each `ChildrenFn` boundary needs its own owned values.
                view! {
                    <dialog::Trigger class="bg-transparent border border-line rounded-[7px] text-danger cursor-pointer text-[11px] font-semibold py-1.5 px-2.5 hover:border-danger">
                        "Delete profile"
                    </dialog::Trigger>
                    <dialog::Overlay class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20" />
                    <dialog::Content class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                        {
                            let profile_name = profile_name.clone();
                            view! {
                                <DialogCard>
                                    <DialogIntro
                                        title=format!("Delete \"{profile_name}\"?")
                                        description="Already-open terminal tabs stay open; the profile and its project list are removed."
                                    />
                                    <DialogActions>
                                        <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                                            "Cancel"
                                        </dialog::Close>
                                        <DialogActionButton
                                            danger=true
                                            loading=delete_profile.pending()
                                            on_click=Callback::new(move |()| {
                                                delete_profile
                                                    .dispatch_local(profile_name_value.get_untracked());
                                            })
                                        >
                                            "Delete"
                                        </DialogActionButton>
                                    </DialogActions>
                                </DialogCard>
                            }
                        }
                    </dialog::Content>
                }
            }
        </dialog::Root>
    }
}

/// Adds a profile from a dialog.
#[component]
fn AddProfileDialog() -> impl IntoView {
    view! {
        <dialog::Root>
            <dialog::Trigger class="w-full bg-surface border border-dashed border-line rounded-xl text-dim cursor-pointer text-[13px] font-semibold py-[13px] px-3.5 text-center hover:text-text hover:border-accent">
                "+ New profile"
            </dialog::Trigger>
            <dialog::Overlay class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20" />
            <dialog::Content class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                <DialogCard>
                    <AddProfileForm />
                </DialogCard>
            </dialog::Content>
        </dialog::Root>
    }
}

#[component]
fn AddProfileForm() -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let toasts = use_context::<ToastContext>().expect("ToastContext");
    let dialog = dialog::use_dialog();
    let profile_name_input = RwSignal::new(String::new());
    let submitted_profile_name = RwSignal::new(None::<ProfileName>);
    let create_profile =
        use_create_profile(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                if let Some(submitted_profile_name_value) = submitted_profile_name.get_untracked() {
                    toasts.success(format!(
                        "Added \"{}\"",
                        submitted_profile_name_value.as_str()
                    ));
                }
                submitted_profile_name.set(None);
                profile_name_input.set(String::new());
                dialog.close();
            }
            Err(error) => {
                submitted_profile_name.set(None);
                toasts.error(error.to_string());
            }
        });

    let submit = move || {
        let profiles = profiles_resource
            .get_untracked()
            .and_then(Result::ok)
            .unwrap_or_default();
        match validate_profile_name(&profiles, &profile_name_input.get_untracked()) {
            Ok(profile_name) => {
                submitted_profile_name.set(Some(profile_name.clone()));
                create_profile.dispatch_local(profile_name);
            }
            Err(ProfileNameError::Blank) => toasts.warning("Enter a profile name"),
            Err(ProfileNameError::Duplicate(existing)) => {
                toasts.warning(format!("A profile named \"{existing}\" already exists"));
            }
        }
    };

    view! {
        <DialogIntro title="New profile" description="Add projects to it from the profile list." />
        <label class="block mb-4">
            <span class="block text-[10.5px] font-bold tracking-[0.06em] uppercase text-faint mb-1.5">
                "Name"
            </span>
            <input
                class="w-full bg-bg border border-line rounded-[9px] text-text text-[15px] py-[11px] px-3 focus:outline-none focus:border-accent"
                placeholder="e.g. work"
                autofocus
                disabled=move || create_profile.pending().get()
                prop:value=move || profile_name_input.get()
                on:input=move |event| profile_name_input.set(event_target_value(&event))
                on:keydown=move |ev| {
                    if ev.key() == "Enter" {
                        submit();
                    }
                }
            />
        </label>
        <DialogActions>
            <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                "Cancel"
            </dialog::Close>
            <DialogActionButton
                loading=create_profile.pending()
                on_click=Callback::new(move |()| submit())
            >
                "Add"
            </DialogActionButton>
        </DialogActions>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_session_names() -> Vec<SessionName> {
        ["proj-a", "proj-b", "proj-c"]
            .into_iter()
            .map(|project_session_name| {
                SessionName::try_new(project_session_name.to_string()).unwrap()
            })
            .collect()
    }

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value).unwrap()
    }

    fn profiles(active_profile_name: Option<&str>, project_session_names: Vec<&str>) -> Profiles {
        Profiles::try_new(
            active_profile_name.map(str::to_string),
            vec![
                models::Profile::try_new(
                    "work",
                    project_session_names.into_iter().map(str::to_string),
                    false,
                )
                .unwrap(),
            ],
        )
        .unwrap()
    }

    #[test]
    fn profile_name_validation_trims_valid_names() {
        assert_eq!(
            validate_profile_name(&Profiles::default(), "  work  "),
            Ok(profile_name("work"))
        );
    }

    #[test]
    fn profile_name_validation_rejects_blank_and_duplicate_names() {
        let profiles = profiles(None, Vec::new());

        assert_eq!(
            validate_profile_name(&profiles, "   "),
            Err(ProfileNameError::Blank)
        );
        assert_eq!(
            validate_profile_name(&profiles, " work "),
            Err(ProfileNameError::Duplicate("work".into()))
        );
    }

    #[test]
    fn move_command_carries_the_upward_neighbor_and_observed_position() {
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                1,
                MoveProfileProjectDirection::Up,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_session_name: SessionName::try_new("proj-b".to_string()).unwrap(),
                position: 1,
                direction: MoveProfileProjectDirection::Up,
                adjacent_project_session_name: SessionName::try_new("proj-a".to_string()).unwrap(),
            })
        );
    }

    #[test]
    fn move_command_carries_the_downward_neighbor_and_observed_position() {
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                1,
                MoveProfileProjectDirection::Down,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_session_name: SessionName::try_new("proj-b".to_string()).unwrap(),
                position: 1,
                direction: MoveProfileProjectDirection::Down,
                adjacent_project_session_name: SessionName::try_new("proj-c".to_string()).unwrap(),
            })
        );
    }

    #[test]
    fn move_command_rejects_collection_boundaries() {
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                0,
                MoveProfileProjectDirection::Up,
            ),
            None
        );
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                2,
                MoveProfileProjectDirection::Down,
            ),
            None
        );
    }

    #[test]
    fn refreshed_move_command_uses_the_current_project_order() {
        let profiles = profiles(Some("work"), vec!["proj-b", "proj-c"]);

        assert_eq!(
            move_command_from_profiles(
                &profiles,
                "work",
                "proj-c",
                MoveProfileProjectDirection::Up,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_session_name: SessionName::try_new("proj-c".to_string()).unwrap(),
                position: 1,
                direction: MoveProfileProjectDirection::Up,
                adjacent_project_session_name: SessionName::try_new("proj-b".to_string()).unwrap(),
            })
        );
    }
}
