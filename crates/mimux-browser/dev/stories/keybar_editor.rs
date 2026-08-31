use std::collections::HashSet;

use holt_book::{story, variant};
use leptos::prelude::*;

use super::{
    shared_action_form::PreviewSharedActionForm,
    terminal_actions::{
        PreviewBuiltInAction, PreviewSharedAction, PreviewTerminalActionTarget,
        initial_shared_actions,
    },
};
use crate::{
    badge::{Badge, BadgeTone},
    button::{Button, ButtonSize},
    card::{Card, CardPresentation},
    chevron::Chevron,
    dialog::{
        DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot, DialogSheet,
        DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation, use_dialog_control,
    },
    icon_button::IconButton,
    icon_tile::{IconTile, IconTileSize},
    key_combination_picker::KeyCombination,
    keycap::{KeyTray, Keycap, KeycapVariant},
    list_item_text::ListItemText,
    lucide_icon::LucideIcon,
    preview::ComponentPreview,
    project_icon_catalog::PROJECT_ICON_OPTIONS,
    reorderable_list_item::{
        ReorderableListItem, ReorderableListItemContent, ReorderableListItemControls,
        ReorderableListPlacement,
    },
    settings_row::SettingsRow,
};

const KEYBAR_ACTION_COUNT_MAX: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PreviewMoveDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PreviewKeybarDraftError {
    Full,
    Duplicate(PreviewTerminalActionTarget),
    Missing(PreviewTerminalActionTarget),
    MoveUnavailable {
        target: PreviewTerminalActionTarget,
        direction: PreviewMoveDirection,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PreviewKeybarDraft {
    targets: Vec<PreviewTerminalActionTarget>,
}

impl PreviewKeybarDraft {
    fn default_profile() -> Self {
        Self {
            targets: default_keybar_targets(),
        }
    }

    fn try_new(targets: Vec<PreviewTerminalActionTarget>) -> Result<Self, PreviewKeybarDraftError> {
        if targets.len() > KEYBAR_ACTION_COUNT_MAX {
            return Err(PreviewKeybarDraftError::Full);
        }

        let mut unique_targets = HashSet::with_capacity(targets.len());
        if let Some(target) = targets
            .iter()
            .copied()
            .find(|target| !unique_targets.insert(*target))
        {
            return Err(PreviewKeybarDraftError::Duplicate(target));
        }

        Ok(Self { targets })
    }

    fn targets(&self) -> &[PreviewTerminalActionTarget] {
        &self.targets
    }

    fn contains(&self, target: PreviewTerminalActionTarget) -> bool {
        self.targets.contains(&target)
    }

    fn is_full(&self) -> bool {
        self.targets.len() >= KEYBAR_ACTION_COUNT_MAX
    }

    fn add(&mut self, target: PreviewTerminalActionTarget) -> Result<(), PreviewKeybarDraftError> {
        if self.contains(target) {
            return Err(PreviewKeybarDraftError::Duplicate(target));
        }
        if self.is_full() {
            return Err(PreviewKeybarDraftError::Full);
        }

        self.targets.push(target);
        Ok(())
    }

    fn remove(
        &mut self,
        target: PreviewTerminalActionTarget,
    ) -> Result<(), PreviewKeybarDraftError> {
        let Some(index) = self.targets.iter().position(|current| *current == target) else {
            return Err(PreviewKeybarDraftError::Missing(target));
        };
        self.targets.remove(index);
        Ok(())
    }

    fn move_target(
        &mut self,
        target: PreviewTerminalActionTarget,
        direction: PreviewMoveDirection,
    ) -> Result<(), PreviewKeybarDraftError> {
        let Some(index) = self.targets.iter().position(|current| *current == target) else {
            return Err(PreviewKeybarDraftError::Missing(target));
        };
        let target_index = match direction {
            PreviewMoveDirection::Up if index > 0 => index - 1,
            PreviewMoveDirection::Down if index + 1 < self.targets.len() => index + 1,
            PreviewMoveDirection::Up | PreviewMoveDirection::Down => {
                return Err(PreviewKeybarDraftError::MoveUnavailable { target, direction });
            }
        };
        self.targets.swap(index, target_index);
        Ok(())
    }
}

fn default_keybar_targets() -> Vec<PreviewTerminalActionTarget> {
    PreviewBuiltInAction::KEYBAR_DEFAULTS
        .into_iter()
        .map(PreviewTerminalActionTarget::BuiltIn)
        .collect()
}

fn customized_keybar_targets() -> Vec<PreviewTerminalActionTarget> {
    let mut targets = default_keybar_targets();
    targets.extend([
        PreviewTerminalActionTarget::BuiltIn(PreviewBuiltInAction::PasteClipboard),
        PreviewTerminalActionTarget::Shared(1),
        PreviewTerminalActionTarget::BuiltIn(PreviewBuiltInAction::BeginSelection),
    ]);
    targets
}

#[derive(Clone, Copy)]
struct PreviewKeybarEditorState {
    draft: RwSignal<PreviewKeybarDraft>,
    saved: RwSignal<PreviewKeybarDraft>,
    shared_actions: RwSignal<Vec<PreviewSharedAction>>,
    creating_action: RwSignal<bool>,
    status: RwSignal<String>,
    next_action_id: RwSignal<u32>,
    action_label: RwSignal<String>,
    action_icon_id: RwSignal<String>,
    action_combination: RwSignal<Option<KeyCombination>>,
}

impl PreviewKeybarEditorState {
    fn new(initial_targets: Vec<PreviewTerminalActionTarget>) -> Self {
        let draft = PreviewKeybarDraft::try_new(initial_targets)
            .unwrap_or_else(|_| PreviewKeybarDraft::default_profile());
        Self {
            draft: RwSignal::new(draft.clone()),
            saved: RwSignal::new(draft),
            shared_actions: RwSignal::new(initial_shared_actions()),
            creating_action: RwSignal::new(false),
            status: RwSignal::new(
                "Add, remove, or reorder actions, then save the profile keybar.".to_owned(),
            ),
            next_action_id: RwSignal::new(3),
            action_label: RwSignal::new(String::new()),
            action_icon_id: RwSignal::new("terminal".to_owned()),
            action_combination: RwSignal::new(None),
        }
    }

    fn begin_create(self) {
        if self.draft.get_untracked().is_full() {
            return;
        }
        self.action_label.set(String::new());
        self.action_icon_id.set("terminal".to_owned());
        self.action_combination.set(None);
        self.creating_action.set(true);
        self.status
            .set("Define a shared action, then place it in this keybar draft.".to_owned());
    }

    fn cancel_create(self) {
        self.creating_action.set(false);
        self.status.set("Shared action form discarded.".to_owned());
    }

    fn finish_create(self) {
        let label = self.action_label.get_untracked().trim().to_owned();
        let Some(combination) = self.action_combination.get_untracked() else {
            return;
        };
        if label.is_empty() || label.len() > 64 {
            return;
        }

        let action_id = self.next_action_id.get_untracked();
        let action = PreviewSharedAction {
            id: action_id,
            label,
            icon_id: self.action_icon_id.get_untracked(),
            combination,
        };
        let mut draft = self.draft.get_untracked();
        if draft.add(action.target()).is_err() {
            return;
        }

        self.next_action_id
            .set(self.next_action_id.get_untracked().saturating_add(1));
        self.shared_actions
            .update(|actions| actions.push(action.clone()));
        self.draft.set(draft);
        self.creating_action.set(false);
        self.status.set(format!(
            "Created {}. Its keybar placement is waiting for Save keybar.",
            action.label
        ));
    }

    fn add_target(self, target: PreviewTerminalActionTarget, label: &str) {
        let mut draft = self.draft.get_untracked();
        if draft.add(target).is_ok() {
            self.draft.set(draft);
            self.status.set(format!(
                "Placed {label}. Save the keybar to commit this profile draft."
            ));
        }
    }

    fn remove_target(self, target: PreviewTerminalActionTarget, label: &str) {
        let mut draft = self.draft.get_untracked();
        if draft.remove(target).is_ok() {
            self.draft.set(draft);
            self.status
                .set(format!("Removed {label} from this keybar."));
        }
    }

    fn move_target(
        self,
        target: PreviewTerminalActionTarget,
        direction: PreviewMoveDirection,
        label: &str,
    ) {
        let mut draft = self.draft.get_untracked();
        if draft.move_target(target, direction).is_ok() {
            self.draft.set(draft);
            let direction_label = match direction {
                PreviewMoveDirection::Up => "up",
                PreviewMoveDirection::Down => "down",
            };
            self.status.set(format!("Moved {label} {direction_label}."));
        }
    }

    fn save(self) {
        self.saved.set(self.draft.get_untracked());
        self.status
            .set("Keybar saved for the Work profile.".to_owned());
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PreviewActionPresentation {
    label: String,
    detail: String,
    icon_id: String,
    keybar_label: Option<&'static str>,
}

fn action_presentation(
    target: PreviewTerminalActionTarget,
    shared_actions: &[PreviewSharedAction],
) -> Option<PreviewActionPresentation> {
    match target {
        PreviewTerminalActionTarget::BuiltIn(action) => Some(PreviewActionPresentation {
            label: action.label().to_owned(),
            detail: action.detail().to_owned(),
            icon_id: action.icon_id().to_owned(),
            keybar_label: action.keybar_label(),
        }),
        PreviewTerminalActionTarget::Shared(action_id) => shared_actions
            .iter()
            .find(|action| action.id == action_id)
            .map(|action| PreviewActionPresentation {
                label: action.label.clone(),
                detail: action.detail(),
                icon_id: action.icon_id.clone(),
                keybar_label: None,
            }),
    }
}

fn preview_icon_data(icon_id: &str) -> icondata::Icon {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == icon_id)
        .map_or(icondata::LuCircleHelp, |option| option.data)
}

const fn preview_action_available(target: PreviewTerminalActionTarget) -> bool {
    !matches!(
        target,
        PreviewTerminalActionTarget::BuiltIn(PreviewBuiltInAction::BeginSelection)
    )
}

#[component]
fn KeybarEditorPreview(initial_targets: Vec<PreviewTerminalActionTarget>) -> impl IntoView {
    let state = PreviewKeybarEditorState::new(initial_targets);

    view! {
        <ComponentPreview>
            <div data-component-preview-fill class="flex h-112 flex-col overflow-hidden bg-bg2">
                <PreviewKeybarEditorHeader state />
                {move || {
                    if state.creating_action.get() {
                        view! {
                            <PreviewSharedActionForm
                                action_label=state.action_label
                                action_icon_id=state.action_icon_id
                                action_combination=state.action_combination
                                on_cancel=Callback::new(move |()| state.cancel_create())
                                on_create=Callback::new(move |()| state.finish_create())
                                test_id_prefix="keybar"
                            />
                        }
                            .into_any()
                    } else {
                        view! { <PreviewKeybarEditorBody state /> }.into_any()
                    }
                }}
                <p
                    class="min-h-11 shrink-0 border-t border-line bg-surface px-3 py-2 text-xs leading-relaxed text-dim"
                    aria-live="polite"
                >
                    {move || state.status.get()}
                </p>
            </div>
        </ComponentPreview>
    }
}

#[component]
fn PreviewKeybarEditorHeader(state: PreviewKeybarEditorState) -> impl IntoView {
    let dirty = Signal::derive(move || state.draft.get() != state.saved.get());
    let save_disabled = Signal::derive(move || !dirty.get());

    view! {
        <header class="flex min-h-16 items-center gap-2 border-b border-line bg-surface px-3 py-2">
            <Show when=move || state.creating_action.get()>
                <IconButton
                    aria_label="Back"
                    on_click=Callback::new(move |()| state.cancel_create())
                >
                    <LucideIcon icon=icondata::LuArrowLeft size=18 />
                </IconButton>
            </Show>
            <div class="min-w-0 flex-1">
                <div class="flex min-w-0 items-center gap-2">
                    <h2 class="truncate text-base font-bold tracking-tight">
                        {move || {
                            if state.creating_action.get() { "New shared action" } else { "Keybar" }
                        }}
                    </h2>
                    <Show when=move || dirty.get() && !state.creating_action.get()>
                        <Badge tone=BadgeTone::Accent>"Unsaved"</Badge>
                    </Show>
                </div>
                <p class="truncate text-xs text-faint">
                    {move || {
                        if state.creating_action.get() {
                            "Reusable across profiles".to_owned()
                        } else {
                            format!(
                                "Work profile / {} of {KEYBAR_ACTION_COUNT_MAX} actions",
                                state.draft.with(|draft| draft.targets().len()),
                            )
                        }
                    }}
                </p>
            </div>
            <Show when=move || !state.creating_action.get()>
                <Button
                    size=ButtonSize::Compact
                    disabled=save_disabled
                    on_click=Callback::new(move |()| state.save())
                >
                    "Save keybar"
                </Button>
            </Show>
        </header>
    }
}

#[component]
fn PreviewKeybarEditorBody(state: PreviewKeybarEditorState) -> impl IntoView {
    let full = Signal::derive(move || state.draft.with(PreviewKeybarDraft::is_full));

    view! {
        <div class="flex min-h-0 flex-1 flex-col">
            <section class="shrink-0 border-b border-line bg-bg">
                <div class="flex items-center justify-between gap-3 px-3 py-2">
                    <div>
                        <p class="text-xs font-bold uppercase tracking-overline text-faint">
                            "Live keybar"
                        </p>
                        <p class="mt-0.5 text-xs text-dim">
                            "Unavailable actions stay visible without shifting the layout."
                        </p>
                    </div>
                    <Badge>"Work"</Badge>
                </div>
                <PreviewKeybarTray state />
            </section>

            <div class="min-h-0 flex-1 overflow-y-auto px-3 py-3">
                <div class="mb-2 flex items-end justify-between gap-3 px-1">
                    <div>
                        <p class="text-xs font-bold uppercase tracking-overline text-faint">
                            "Ordered actions"
                        </p>
                        <p class="mt-1 text-xs text-dim">
                            "Remove or reorder placements in this profile draft."
                        </p>
                    </div>
                    <span class="font-mono text-xs text-faint">
                        {move || {
                            format!(
                                "{}/{}",
                                state.draft.with(|draft| draft.targets().len()),
                                KEYBAR_ACTION_COUNT_MAX,
                            )
                        }}
                    </span>
                </div>

                <Card
                    presentation=CardPresentation::List
                    role="list"
                    aria_label="Profile keybar actions"
                >
                    <For
                        each=move || state.draft.with(|draft| draft.targets().to_vec())
                        key=|target| target.key()
                        children=move |target| {
                            view! { <PreviewKeybarActionRow state target /> }
                        }
                    />
                </Card>

                <Show
                    when=move || !full.get()
                    fallback=move || {
                        view! {
                            <p class="mx-1 mt-3 text-xs text-faint">
                                "This keybar is full. Remove an action before adding another."
                            </p>
                        }
                    }
                >
                    <div class="mt-3">
                        <DialogRoot>
                            <DialogTrigger
                                presentation=DialogTriggerPresentation::FullWidthDashed
                                test_id="keybar-add-action"
                            >
                                <span class="flex items-center justify-center gap-2">
                                    <LucideIcon icon=icondata::LuPlus size=18 />
                                    "Add action"
                                </span>
                            </DialogTrigger>
                            <PreviewActionChooser state />
                        </DialogRoot>
                    </div>
                </Show>
            </div>
        </div>
    }
}

#[component]
fn PreviewKeybarTray(state: PreviewKeybarEditorState) -> impl IntoView {
    view! {
        <KeyTray aria_label="Work profile keybar" test_id="keybar-live-preview">
            <For
                each=move || state.draft.with(|draft| draft.targets().to_vec())
                key=|target| target.key()
                children=move |target| {
                    view! { <PreviewKeybarAction state target /> }
                }
            />
        </KeyTray>
    }
}

#[component]
fn PreviewKeybarAction(
    state: PreviewKeybarEditorState,
    target: PreviewTerminalActionTarget,
) -> AnyView {
    let Some(presentation) = action_presentation(target, &state.shared_actions.get_untracked())
    else {
        return ().into_any();
    };
    let label = StoredValue::new(presentation.label.clone());
    let available = preview_action_available(target);
    let disabled = Signal::derive(move || !available);
    let variant = match target {
        PreviewTerminalActionTarget::BuiltIn(PreviewBuiltInAction::Interrupt) => {
            KeycapVariant::Danger
        }
        PreviewTerminalActionTarget::BuiltIn(_) | PreviewTerminalActionTarget::Shared(_) => {
            KeycapVariant::Default
        }
    };
    let content = presentation.keybar_label.map_or_else(
        || {
            let icon = preview_icon_data(&presentation.icon_id);
            view! {
                <span class="flex max-w-28 items-center gap-1.5 px-0.5">
                    <LucideIcon icon size=14 />
                    <span class="truncate">{presentation.label.clone()}</span>
                </span>
            }
            .into_any()
        },
        |compact_label| view! { <span>{compact_label}</span> }.into_any(),
    );

    view! {
        <Keycap
            variant
            disabled
            aria_label=presentation.label
            test_id=format!("keybar-preview:{}", target.key())
            on_click=Callback::new(move |()| {
                state.status.set(format!("Preview activated {}.", label.get_value()));
            })
        >
            {content}
        </Keycap>
    }
    .into_any()
}

#[component]
fn PreviewKeybarActionRow(
    state: PreviewKeybarEditorState,
    target: PreviewTerminalActionTarget,
) -> AnyView {
    let Some(presentation) = action_presentation(target, &state.shared_actions.get_untracked())
    else {
        return ().into_any();
    };
    let placement = Signal::derive(move || {
        let targets = state.draft.get().targets;
        let index = targets.iter().position(|current| *current == target)?;
        ReorderableListPlacement::try_new(index, targets.len())
    });
    let label = StoredValue::new(presentation.label.clone());
    let move_up = Callback::new(move |()| {
        state.move_target(target, PreviewMoveDirection::Up, &label.get_value());
    });
    let move_down = Callback::new(move |()| {
        state.move_target(target, PreviewMoveDirection::Down, &label.get_value());
    });
    let remove = Callback::new(move |()| {
        state.remove_target(target, &label.get_value());
    });
    let icon = preview_icon_data(&presentation.icon_id);

    view! {
        <ReorderableListItem placement test_id=format!("keybar-row:{}", target.key())>
            <ReorderableListItemContent>
                <IconTile size=IconTileSize::Compact>
                    <LucideIcon icon size=18 />
                </IconTile>
                <ListItemText>
                    <span>{presentation.label}</span>
                    <span>{presentation.detail}</span>
                </ListItemText>
            </ReorderableListItemContent>
            <ReorderableListItemControls
                placement
                on_move_up=move_up
                on_move_down=move_down
                on_remove=remove
                move_up_label=format!("Move {} up", label.get_value())
                move_down_label=format!("Move {} down", label.get_value())
                remove_label=format!("Remove {}", label.get_value())
            />
        </ReorderableListItem>
    }
    .into_any()
}

#[component]
fn PreviewActionChooser(state: PreviewKeybarEditorState) -> impl IntoView {
    let dialog = use_dialog_control();
    let create = Callback::new(move |()| {
        dialog.close();
        state.begin_create();
    });

    view! {
        <DialogSheet
            title="Add action"
            description="Choose any shared or built-in terminal action for this profile keybar."
            presentation=DialogSheetPresentation::Floating
        >
            <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
                <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
                    "Shared actions"
                </p>
                <Card>
                    <For
                        each=move || {
                            state
                                .shared_actions
                                .get()
                                .iter()
                                .map(PreviewSharedAction::target)
                                .collect::<Vec<_>>()
                        }
                        key=|target| target.key()
                        children=move |target| {
                            view! { <PreviewActionChoice state target /> }
                        }
                    />
                </Card>

                <p class="mb-2 mt-4 text-xs font-bold uppercase tracking-overline text-faint">
                    "App actions"
                </p>
                <Card>
                    <For
                        each=move || {
                            PreviewBuiltInAction::ALL
                                .into_iter()
                                .filter(|action| action.keybar_label().is_none())
                                .map(PreviewTerminalActionTarget::BuiltIn)
                                .collect::<Vec<_>>()
                        }
                        key=|target| target.key()
                        children=move |target| {
                            view! { <PreviewActionChoice state target /> }
                        }
                    />
                </Card>

                <p class="mb-2 mt-4 text-xs font-bold uppercase tracking-overline text-faint">
                    "Terminal keys"
                </p>
                <Card>
                    <For
                        each=move || {
                            PreviewBuiltInAction::ALL
                                .into_iter()
                                .filter(|action| action.keybar_label().is_some())
                                .map(PreviewTerminalActionTarget::BuiltIn)
                                .collect::<Vec<_>>()
                        }
                        key=|target| target.key()
                        children=move |target| {
                            view! { <PreviewActionChoice state target /> }
                        }
                    />
                </Card>
            </div>
            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>"Cancel"</DialogCloseButton>
                <Button on_click=create>"Create shared action"</Button>
            </DialogActions>
        </DialogSheet>
    }
}

#[component]
fn PreviewActionChoice(
    state: PreviewKeybarEditorState,
    target: PreviewTerminalActionTarget,
) -> AnyView {
    let dialog = use_dialog_control();
    let Some(presentation) = action_presentation(target, &state.shared_actions.get_untracked())
    else {
        return ().into_any();
    };
    let disabled = Signal::derive(move || {
        state
            .draft
            .with(|draft| draft.is_full() || draft.contains(target))
    });
    let icon = preview_icon_data(&presentation.icon_id);
    let label = StoredValue::new(presentation.label.clone());
    let select = Callback::new(move |()| {
        state.add_target(target, &label.get_value());
        dialog.close();
    });

    view! {
        <SettingsRow disabled on_click=select>
            <IconTile size=IconTileSize::Compact>
                <LucideIcon icon size=18 />
            </IconTile>
            <ListItemText>
                <span>{presentation.label}</span>
                <span>{presentation.detail}</span>
            </ListItemText>
            <Chevron />
        </SettingsRow>
    }
    .into_any()
}

#[variant]
fn default_profile() -> AnyView {
    view! { <KeybarEditorPreview initial_targets=default_keybar_targets() /> }.into_any()
}

#[variant]
fn customized_with_shared_actions() -> AnyView {
    view! { <KeybarEditorPreview initial_targets=customized_keybar_targets() /> }.into_any()
}

/// Interactive per-profile keybar placement with a shared terminal action catalog.
#[story(id = "keybar-editor", name = "Keybar Editor")]
const KEYBAR_EDITOR: () = &[default_profile, customized_with_shared_actions];

#[cfg(test)]
mod tests {
    use super::*;

    fn built_in(action: PreviewBuiltInAction) -> PreviewTerminalActionTarget {
        PreviewTerminalActionTarget::BuiltIn(action)
    }

    #[test]
    fn draft_enforces_unique_targets_and_the_action_cap() {
        let duplicate = built_in(PreviewBuiltInAction::Escape);
        assert_eq!(
            PreviewKeybarDraft::try_new(vec![duplicate, duplicate]),
            Err(PreviewKeybarDraftError::Duplicate(duplicate))
        );

        let mut targets = PreviewBuiltInAction::ALL
            .into_iter()
            .map(PreviewTerminalActionTarget::BuiltIn)
            .collect::<Vec<_>>();
        targets.extend((1..=14).map(PreviewTerminalActionTarget::Shared));
        let mut draft = PreviewKeybarDraft::try_new(targets).unwrap();
        assert_eq!(draft.targets().len(), KEYBAR_ACTION_COUNT_MAX);
        assert_eq!(
            draft.add(PreviewTerminalActionTarget::Shared(15)),
            Err(PreviewKeybarDraftError::Full)
        );
    }

    #[test]
    fn draft_reorders_and_removes_placed_actions() {
        let escape = built_in(PreviewBuiltInAction::Escape);
        let paste = built_in(PreviewBuiltInAction::PasteClipboard);
        let shared = PreviewTerminalActionTarget::Shared(1);
        let mut draft = PreviewKeybarDraft::try_new(vec![escape, paste, shared]).unwrap();

        assert_eq!(draft.move_target(shared, PreviewMoveDirection::Up), Ok(()));
        assert_eq!(draft.targets(), &[escape, shared, paste]);
        assert_eq!(
            draft.move_target(escape, PreviewMoveDirection::Up),
            Err(PreviewKeybarDraftError::MoveUnavailable {
                target: escape,
                direction: PreviewMoveDirection::Up,
            })
        );
        assert_eq!(draft.remove(shared), Ok(()));
        assert_eq!(draft.targets(), &[escape, paste]);
    }
}
