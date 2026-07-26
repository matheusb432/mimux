mod add_tab_dialog;

use add_tab_dialog::AddTabDialog;
use biji_ui::components::dialog;
use leptos::prelude::*;
use models::{SessionName, TabProfileName, TabProfiles};
use wire::{MoveTabProfileTabRequest, TabMoveDirection};

use crate::{
    app::{Nav, Route},
    shared::ui::{
        AppBar, Card, DialogActionButton, DialogActions, DialogCard, DialogIntro, DisclosureHeader,
        EmptyState, Eyebrow, FieldLabel, RadioIndicator, ReorderableItem, ScreenBody,
        SelectionIndicator,
    },
    tab_profiles::TabProfilesCtx,
    toasts::ToastsCtx,
};

#[derive(Debug, PartialEq, Eq)]
enum ProfileNameError {
    Blank,
    Duplicate(String),
}

fn validate_profile_name(config: &TabProfiles, name: &str) -> Result<String, ProfileNameError> {
    let name = TabProfileName::try_new(name.to_string()).map_err(|_| ProfileNameError::Blank)?;
    if config.profile(name.as_str()).is_some() {
        return Err(ProfileNameError::Duplicate(name.as_str().to_string()));
    }
    Ok(name.as_str().to_string())
}

fn move_command(
    profile: &str,
    tabs: &[SessionName],
    position: usize,
    direction: TabMoveDirection,
) -> Option<MoveTabProfileTabRequest> {
    let tab = tabs.get(position)?.as_ref().to_string();
    let adjacent_position = match direction {
        TabMoveDirection::Up => position.checked_sub(1)?,
        TabMoveDirection::Down => position.checked_add(1)?,
    };
    let adjacent_tab = tabs.get(adjacent_position)?.as_ref().to_string();

    Some(MoveTabProfileTabRequest {
        profile: profile.to_string(),
        tab,
        position: position.try_into().ok()?,
        direction,
        adjacent_tab,
    })
}

fn move_command_from_config(
    config: &TabProfiles,
    profile: &str,
    tab: &str,
    direction: TabMoveDirection,
) -> Option<MoveTabProfileTabRequest> {
    let tabs = config.profile(profile)?.tabs();
    let position = tabs
        .iter()
        .position(|candidate| candidate.as_ref() == tab)?;
    move_command(profile, tabs, position, direction)
}

/// Edits terminal profiles and selects the active profile.
///
/// The expanded profile survives configuration refreshes; profile names are not editable here.
#[component]
pub fn TabProfileSettings() -> impl IntoView {
    let nav = use_context::<Nav>().expect("Nav ctx").0;
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let expanded_profile = RwSignal::new(None::<String>);

    view! {
        <div class="screen">
            <AppBar
                title="Tab profiles"
                on_back=Callback::new(move |()| nav.set(Route::Settings))
            />
            <ScreenBody class="flex-1 min-h-0 overflow-auto flex flex-col pt-1.5 px-3.5 pb-[18px] [&>*]:shrink-0">
                {move || match profiles.config.get() {
                    None => view! { <EmptyState>"loading…"</EmptyState> }.into_any(),
                    Some(cfg) => {
                        let profiles_list = cfg.profiles().to_vec();
                        view! {
                            <Eyebrow>"profiles"</Eyebrow>
                            {if profiles_list.is_empty() {
                                view! {
                                    <EmptyState>"No profiles yet — add one below."</EmptyState>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <Card>
                                        {
                                            let profiles_list = profiles_list.clone();
                                            let profile_rows = profiles_list
                                                .into_iter()
                                                .enumerate()
                                                .collect::<Vec<_>>();
                                            view! {
                                                <For
                                                    each=move || profile_rows.clone()
                                                    key=|(_, profile)| profile.name().as_str().to_string()
                                                    let:row
                                                >
                                                    {
                                                        let (content_index, profile) = row;
                                                        view! {
                                                            <ProfileRow
                                                                name=profile.name().as_str().to_string()
                                                                expanded_profile=expanded_profile
                                                                content_index_initial=content_index
                                                            />
                                                        }
                                                    }
                                                </For>
                                            }
                                        }
                                    </Card>
                                }
                                    .into_any()
                            }}
                            <Eyebrow>"new profile"</Eyebrow>
                            <AddProfileDialog />
                        }
                            .into_any()
                    }
                }}
            </ScreenBody>
        </div>
    }
}

/// Renders one profile and its tab-editing controls.
#[component]
fn ProfileRow(
    name: String,
    expanded_profile: RwSignal<Option<String>>,
    content_index_initial: usize,
) -> impl IntoView {
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let name_for_active = name.clone();
    let is_active = Signal::derive(move || {
        profiles.config.with(|config| {
            config
                .as_ref()
                .and_then(|config| config.active().map(TabProfileName::as_str))
                == Some(name_for_active.as_str())
        })
    });
    let name_for_tabs = name.clone();
    let tabs = Signal::derive(move || {
        profiles.config.with(|config| {
            config
                .as_ref()
                .and_then(|config| config.profile(&name_for_tabs))
                .map(|profile| {
                    profile
                        .tabs()
                        .iter()
                        .map(|tab| tab.as_ref().to_string())
                        .collect()
                })
                .unwrap_or_default()
        })
    });
    let name_for_file_access = name.clone();
    let all_files_enabled = Signal::derive(move || {
        profiles.config.with(|config| {
            config
                .as_ref()
                .and_then(|config| config.profile(&name_for_file_access))
                .is_some_and(models::TabProfile::all_files_enabled)
        })
    });
    let name_for_pending = name.clone();
    let update_pending = Signal::derive(move || {
        profiles
            .file_access_update_profile
            .with(|pending| pending.as_deref() == Some(name_for_pending.as_str()))
    });
    let file_access_update_pending =
        Signal::derive(move || profiles.file_access_update_profile.with(Option::is_some));
    let badge = Signal::derive(move || {
        let tab_count = tabs.with(Vec::len);
        if tab_count == 1 {
            "1 tab".to_string()
        } else {
            format!("{tab_count} tabs")
        }
    });
    let name_for_index = name.clone();
    let content_index = Signal::derive(move || {
        profiles.config.with(|config| {
            config
                .as_ref()
                .and_then(|config| {
                    config
                        .profiles()
                        .iter()
                        .position(|profile| profile.name().as_str() == name_for_index)
                })
                .unwrap_or(content_index_initial)
        })
    });
    let trigger_id = Signal::derive(move || format!("tab-profile-trigger-{}", content_index.get()));
    let content_id = Signal::derive(move || format!("tab-profile-content-{}", content_index.get()));

    let name_for_activate = name.clone();
    let name_for_label = name.clone();
    let name_for_toggle = name.clone();
    let expanded = Signal::derive(move || {
        expanded_profile.with(|expanded| expanded.as_deref() == Some(name_for_toggle.as_str()))
    });
    let name_for_toggle = name.clone();

    view! {
        <div class="border-b border-line last:border-b-0">
            <div class="flex items-stretch">
                <SelectionIndicator
                    active=is_active
                    aria_label=format!("Set {name_for_label} active")
                    on_click=Callback::new(move |()| {
                        profiles.set_active_profile.run(name_for_activate.clone());
                    })
                />
                <DisclosureHeader
                    label=name.clone()
                    badge=badge
                    trigger_id=trigger_id
                    content_id=content_id
                    expanded=expanded
                    on_toggle=Callback::new(move |()| {
                        let current = expanded_profile.get_untracked();
                        let expanded_profile_next = (current.as_deref()
                            != Some(name_for_toggle.as_str()))
                            .then(|| name_for_toggle.clone());
                        expanded_profile.set(expanded_profile_next);
                    })
                />
            </div>
            <div
                id=move || content_id.get()
                role="region"
                aria-labelledby=move || trigger_id.get()
                class="pt-0.5 pr-3.5 pb-3.5 pl-11"
                class:hidden=move || !expanded.get()
            >
                {
                    let name_for_tabs = name.clone();
                    view! {
                        {move || {
                            if tabs.with(Vec::is_empty) {
                                view! {
                                    <p class="text-faint text-[11.5px] mb-2">"No tabs yet."</p>
                                }
                                    .into_any()
                            } else {
                                let name_for_chips = name_for_tabs.clone();
                                view! {
                                    <div class="flex flex-col gap-1.5 mb-2">
                                        <For each=move || tabs.get() key=|tab| tab.clone() let:tab>
                                            <ProfileTabRow profile=name_for_chips.clone() tab=tab />
                                        </For>
                                    </div>
                                }
                                    .into_any()
                            }
                        }}
                        {
                            let name_for_file_access = name.clone();
                            view! {
                                <button
                                    type="button"
                                    class="settings-trow flex items-center gap-3 w-full text-left cursor-pointer text-inherit [font:inherit] bg-transparent border-0 border-b border-line last:border-b-0 py-2.5 px-3.5 min-h-11 [touch-action:manipulation] ring-inset focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-50"
                                    aria-label=format!("Allow all files for {name}")
                                    aria-pressed=move || all_files_enabled.get().to_string()
                                    aria-busy=move || update_pending.get().to_string()
                                    disabled=move || file_access_update_pending.get()
                                    class:ring-2=update_pending
                                    class:ring-accent=update_pending
                                    on:click=move |_| {
                                        profiles
                                            .set_file_access
                                            .run((
                                                name_for_file_access.clone(),
                                                !all_files_enabled.get_untracked(),
                                            ));
                                    }
                                >
                                    <FieldLabel
                                        label="All files"
                                        hint="Allow files outside this profile's project folders"
                                    />
                                    <RadioIndicator active=all_files_enabled />
                                </button>
                            }
                        }
                        <div class="flex gap-2 mt-2.5">
                            <AddTabDialog profile=name.clone() profile_tabs=tabs />
                            <DeleteProfileDialog
                                name=name.clone()
                                expanded_profile=expanded_profile
                            />
                        </div>
                    }
                }
            </div>
        </div>
    }
}

/// Renders one saved tab with reorder and remove controls.
#[component]
fn ProfileTabRow(profile: String, tab: String) -> impl IntoView {
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let profile_for_remove = profile.clone();
    let tab_for_remove = tab.clone();
    let on_remove = Callback::new(move |()| {
        profiles
            .delete_tab
            .run((profile_for_remove.clone(), tab_for_remove.clone()));
    });

    view! {
        <ReorderableItem
            label=tab.clone()
            can_move_up=can_move_signal(
                profiles,
                profile.clone(),
                tab.clone(),
                TabMoveDirection::Up,
            )
            can_move_down=can_move_signal(
                profiles,
                profile.clone(),
                tab.clone(),
                TabMoveDirection::Down,
            )
            move_up_aria_label=format!("Move {tab} up")
            move_down_aria_label=format!("Move {tab} down")
            remove_aria_label=format!("Remove {tab} from {profile}")
            on_move_up=move_callback(profiles, profile.clone(), tab.clone(), TabMoveDirection::Up)
            on_move_down=move_callback(profiles, profile, tab, TabMoveDirection::Down)
            on_remove=on_remove
        />
    }
}

/// Tracks whether the tab currently has a neighbor in the given direction.
fn can_move_signal(
    profiles: TabProfilesCtx,
    profile: String,
    tab: String,
    direction: TabMoveDirection,
) -> Signal<bool> {
    Signal::derive(move || {
        profiles.config.with(|config| {
            config
                .as_ref()
                .and_then(|config| move_command_from_config(config, &profile, &tab, direction))
                .is_some()
        })
    })
}

/// Issues the move built from the configuration current at click time.
fn move_callback(
    profiles: TabProfilesCtx,
    profile: String,
    tab: String,
    direction: TabMoveDirection,
) -> Callback<()> {
    Callback::new(move |()| {
        let command = profiles.config.with_untracked(|config| {
            config
                .as_ref()
                .and_then(|config| move_command_from_config(config, &profile, &tab, direction))
        });
        if let Some(command) = command {
            profiles.move_tab.run(command);
        }
    })
}

/// Confirms removal of a profile and all of its saved tabs.
#[component]
fn DeleteProfileDialog(name: String, expanded_profile: RwSignal<Option<String>>) -> impl IntoView {
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");

    view! {
        <dialog::Root>
            {
                let name = name.clone();
                // Each `ChildrenFn` boundary needs its own owned values.
                view! {
                    <dialog::Trigger class="bg-transparent border border-line rounded-[7px] text-danger cursor-pointer text-[11px] font-semibold py-1.5 px-2.5 hover:border-danger">
                        "Delete profile"
                    </dialog::Trigger>
                    <dialog::Overlay class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20" />
                    <dialog::Content class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                        {
                            let name = name.clone();
                            view! {
                                <DialogCard>
                                    <DialogIntro
                                        title=format!("Delete \"{name}\"?")
                                        description="Already-open tabs stay open; the pin and its tab list are gone."
                                    />
                                    <DialogActions>
                                        <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                                            "Cancel"
                                        </dialog::Close>
                                        <DialogActionButton
                                            danger=true
                                            on_click=Callback::new(move |()| {
                                                if expanded_profile.get_untracked().as_deref()
                                                    == Some(name.as_str())
                                                {
                                                    expanded_profile.set(None);
                                                }
                                                profiles.delete_profile.run(name.clone());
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

/// Adds a profile from a dialog and closes it before the server refresh completes.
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
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let toasts = use_context::<ToastsCtx>().expect("ToastsCtx");
    let dialog = dialog::use_dialog();
    let name = RwSignal::new(String::new());

    let submit = move || {
        let config = profiles.config.get_untracked().unwrap_or_default();
        match validate_profile_name(&config, &name.get_untracked()) {
            Ok(name_validated) => {
                profiles.create_profile.run(name_validated);
                name.set(String::new());
                dialog.close();
            }
            Err(ProfileNameError::Blank) => toasts.warning("Enter a profile name"),
            Err(ProfileNameError::Duplicate(existing)) => {
                toasts.warning(format!("A profile named \"{existing}\" already exists"));
            }
        }
    };

    view! {
        <DialogIntro title="New profile" description="Add tabs to it from the profile list." />
        <label class="block mb-4">
            <span class="block text-[10.5px] font-bold tracking-[0.06em] uppercase text-faint mb-1.5">
                "Name"
            </span>
            <input
                class="w-full bg-bg border border-line rounded-[9px] text-text text-[15px] py-[11px] px-3 focus:outline-none focus:border-accent"
                placeholder="e.g. work"
                autofocus
                prop:value=move || name.get()
                on:input=move |ev| name.set(event_target_value(&ev))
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
            <DialogActionButton on_click=Callback::new(move |()| submit())>
                "Add"
            </DialogActionButton>
        </DialogActions>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs() -> Vec<SessionName> {
        ["proj-a", "proj-b", "proj-c"]
            .into_iter()
            .map(|tab| SessionName::try_new(tab.to_string()).unwrap())
            .collect()
    }

    fn profiles(active: Option<&str>, tabs: Vec<&str>) -> TabProfiles {
        TabProfiles::try_new(
            active.map(str::to_string),
            vec![
                models::TabProfile::try_new("work", tabs.into_iter().map(str::to_string), false)
                    .unwrap(),
            ],
        )
        .unwrap()
    }

    #[test]
    fn profile_name_validation_trims_valid_names() {
        assert_eq!(
            validate_profile_name(&TabProfiles::default(), "  work  "),
            Ok("work".into())
        );
    }

    #[test]
    fn profile_name_validation_rejects_blank_and_duplicate_names() {
        let config = profiles(None, Vec::new());

        assert_eq!(
            validate_profile_name(&config, "   "),
            Err(ProfileNameError::Blank)
        );
        assert_eq!(
            validate_profile_name(&config, " work "),
            Err(ProfileNameError::Duplicate("work".into()))
        );
    }

    #[test]
    fn move_command_carries_the_upward_neighbor_and_observed_position() {
        assert_eq!(
            move_command("work", &tabs(), 1, TabMoveDirection::Up),
            Some(MoveTabProfileTabRequest {
                profile: "work".into(),
                tab: "proj-b".into(),
                position: 1,
                direction: TabMoveDirection::Up,
                adjacent_tab: "proj-a".into(),
            })
        );
    }

    #[test]
    fn move_command_carries_the_downward_neighbor_and_observed_position() {
        assert_eq!(
            move_command("work", &tabs(), 1, TabMoveDirection::Down),
            Some(MoveTabProfileTabRequest {
                profile: "work".into(),
                tab: "proj-b".into(),
                position: 1,
                direction: TabMoveDirection::Down,
                adjacent_tab: "proj-c".into(),
            })
        );
    }

    #[test]
    fn move_command_rejects_collection_boundaries() {
        assert_eq!(move_command("work", &tabs(), 0, TabMoveDirection::Up), None);
        assert_eq!(
            move_command("work", &tabs(), 2, TabMoveDirection::Down),
            None
        );
    }

    #[test]
    fn refreshed_move_command_uses_the_current_tab_order() {
        let config = profiles(Some("work"), vec!["proj-b", "proj-c"]);

        assert_eq!(
            move_command_from_config(&config, "work", "proj-c", TabMoveDirection::Up,),
            Some(MoveTabProfileTabRequest {
                profile: "work".into(),
                tab: "proj-c".into(),
                position: 1,
                direction: TabMoveDirection::Up,
                adjacent_tab: "proj-b".into(),
            })
        );
    }
}
