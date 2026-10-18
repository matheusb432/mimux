use leptos::prelude::*;
use mimux_models::{
    TerminalKeyCombination, TerminalKeyCombinationKey, TerminalKeyCombinationModifier,
    TerminalNamedKey, TerminalPrintableKey,
};
use thiserror::Error;

use super::{
    dialog::{
        DialogActions, DialogRoot, DialogSheet, DialogSheetPresentation, DialogTrigger,
        DialogTriggerPresentation, use_dialog_control,
    },
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
    selectable_tile::{SelectableTile, SelectableTilePresentation},
};

const KEY_COMBINATION_CHARACTER_KEYS: &str = "abcdefghijklmnopqrstuvwxyz0123456789";
const KEY_COMBINATION_SPECIAL_KEYS: [TerminalNamedKey; 14] = [
    TerminalNamedKey::Escape,
    TerminalNamedKey::Tab,
    TerminalNamedKey::Enter,
    TerminalNamedKey::Backspace,
    TerminalNamedKey::Insert,
    TerminalNamedKey::Delete,
    TerminalNamedKey::ArrowLeft,
    TerminalNamedKey::ArrowUp,
    TerminalNamedKey::ArrowDown,
    TerminalNamedKey::ArrowRight,
    TerminalNamedKey::Home,
    TerminalNamedKey::End,
    TerminalNamedKey::PageUp,
    TerminalNamedKey::PageDown,
];
const KEY_COMBINATION_FUNCTION_KEYS: [TerminalNamedKey; 12] = [
    TerminalNamedKey::F1,
    TerminalNamedKey::F2,
    TerminalNamedKey::F3,
    TerminalNamedKey::F4,
    TerminalNamedKey::F5,
    TerminalNamedKey::F6,
    TerminalNamedKey::F7,
    TerminalNamedKey::F8,
    TerminalNamedKey::F9,
    TerminalNamedKey::F10,
    TerminalNamedKey::F11,
    TerminalNamedKey::F12,
];

/// Holds a terminal key combination the picker can select: a lowercase ASCII alphanumeric key
/// with one modifier, or a named key with an optional modifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyCombination(TerminalKeyCombination);

impl KeyCombination {
    pub fn try_new(combination: TerminalKeyCombination) -> Result<Self, KeyCombinationError> {
        let selectable = match combination.key() {
            TerminalKeyCombinationKey::Printable(key) => {
                KEY_COMBINATION_CHARACTER_KEYS.contains(key.character())
                    && combination.modifier().is_some()
            }
            TerminalKeyCombinationKey::Named(_) => true,
        };
        if selectable {
            Ok(Self(combination))
        } else {
            Err(KeyCombinationError { combination })
        }
    }

    #[must_use]
    pub const fn terminal_combination(self) -> TerminalKeyCombination {
        self.0
    }

    /// Formats the combination with caller-provided modifier labels.
    #[must_use]
    pub fn label(self, control_label: &str, alt_label: &str) -> String {
        let key = key_combination_key_label(self.0.key());
        match self.0.modifier() {
            Some(TerminalKeyCombinationModifier::Control) => format!("{control_label} + {key}"),
            Some(TerminalKeyCombinationModifier::Alt) => format!("{alt_label} + {key}"),
            None => key,
        }
    }
}

/// Reports a combination outside the picker's catalogue.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("key combination {combination:?} is not selectable in the picker")]
pub struct KeyCombinationError {
    combination: TerminalKeyCombination,
}

/// Returns the keycap text for one key combination key.
#[must_use]
pub fn key_combination_key_label(key: TerminalKeyCombinationKey) -> String {
    match key {
        TerminalKeyCombinationKey::Printable(key) => {
            key.character().to_ascii_uppercase().to_string()
        }
        TerminalKeyCombinationKey::Named(key) => named_key_label(key).to_owned(),
    }
}

const fn named_key_label(key: TerminalNamedKey) -> &'static str {
    match key {
        TerminalNamedKey::Enter => "Enter",
        TerminalNamedKey::Escape => "Esc",
        TerminalNamedKey::Tab => "Tab",
        TerminalNamedKey::Backspace => "\u{232b}",
        TerminalNamedKey::ArrowUp => "\u{2191}",
        TerminalNamedKey::ArrowDown => "\u{2193}",
        TerminalNamedKey::ArrowLeft => "\u{2190}",
        TerminalNamedKey::ArrowRight => "\u{2192}",
        TerminalNamedKey::Home => "Home",
        TerminalNamedKey::End => "End",
        TerminalNamedKey::PageUp => "PgUp",
        TerminalNamedKey::PageDown => "PgDn",
        TerminalNamedKey::Insert => "Ins",
        TerminalNamedKey::Delete => "Del",
        TerminalNamedKey::F1 => "F1",
        TerminalNamedKey::F2 => "F2",
        TerminalNamedKey::F3 => "F3",
        TerminalNamedKey::F4 => "F4",
        TerminalNamedKey::F5 => "F5",
        TerminalNamedKey::F6 => "F6",
        TerminalNamedKey::F7 => "F7",
        TerminalNamedKey::F8 => "F8",
        TerminalNamedKey::F9 => "F9",
        TerminalNamedKey::F10 => "F10",
        TerminalNamedKey::F11 => "F11",
        TerminalNamedKey::F12 => "F12",
    }
}

/// Supplies caller-owned copy for [`KeyCombinationPicker`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyCombinationPickerLabels {
    pub title: String,
    pub description: String,
    pub empty: String,
    pub keys: String,
    pub special_keys: String,
    pub function_keys: String,
    pub modifiers: String,
    pub control: String,
    pub alt: String,
    pub close: String,
    pub apply: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct KeyCombinationDraft {
    key: Option<TerminalKeyCombinationKey>,
    modifier: Option<TerminalKeyCombinationModifier>,
}

impl KeyCombinationDraft {
    fn from_combination(combination: Option<KeyCombination>) -> Self {
        combination.map_or_else(Self::default, |combination| Self {
            key: Some(combination.terminal_combination().key()),
            modifier: combination.terminal_combination().modifier(),
        })
    }

    fn select_key(&mut self, key: TerminalKeyCombinationKey) {
        self.key = Some(key);
        if self
            .modifier
            .is_some_and(|modifier| !key.supports_modifier(modifier))
        {
            self.modifier = None;
        }
    }

    fn supports_modifier(self, modifier: TerminalKeyCombinationModifier) -> bool {
        self.key.is_none_or(|key| key.supports_modifier(modifier))
    }

    fn toggle_modifier(&mut self, modifier: TerminalKeyCombinationModifier) {
        if self.supports_modifier(modifier) {
            self.modifier = (self.modifier != Some(modifier)).then_some(modifier);
        }
    }

    fn combination(self) -> Option<KeyCombination> {
        let combination = TerminalKeyCombination::try_new(self.key?, self.modifier).ok()?;
        KeyCombination::try_new(combination).ok()
    }
}

/// Renders a controlled key-combination field and a touch-oriented picker sheet.
#[component]
pub fn KeyCombinationPicker(
    selected: Signal<Option<KeyCombination>>,
    on_change: Callback<KeyCombination>,
    labels: KeyCombinationPickerLabels,
    #[prop(into)] test_id: String,
) -> impl IntoView {
    let labels = StoredValue::new(labels);
    let test_id = StoredValue::new(test_id);

    view! {
        <DialogRoot>
            <DialogTrigger
                presentation=DialogTriggerPresentation::FullWidthDashed
                test_id=test_id.get_value()
            >
                <span class="ui-key-combination-trigger">
                    <LucideIcon icon=icondata::LuKeyboard size=18 />
                    {move || {
                        let labels = labels.get_value();
                        selected
                            .get()
                            .map_or(
                                labels.empty,
                                |combination| { combination.label(&labels.control, &labels.alt) },
                            )
                    }}
                </span>
            </DialogTrigger>
            <KeyCombinationPickerSheet selected on_change labels test_id=test_id.get_value() />
        </DialogRoot>
    }
}

#[component]
fn KeyCombinationPickerSheet(
    selected: Signal<Option<KeyCombination>>,
    on_change: Callback<KeyCombination>,
    labels: StoredValue<KeyCombinationPickerLabels>,
    test_id: String,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let draft = RwSignal::new(KeyCombinationDraft::from_combination(
        selected.get_untracked(),
    ));
    Effect::new(move |open_previous| {
        let open = dialog.is_open();
        if open && open_previous != Some(true) {
            draft.set(KeyCombinationDraft::from_combination(
                selected.get_untracked(),
            ));
        }
        open
    });
    let apply_disabled = Signal::derive(move || draft.get().combination().is_none());
    let keys_test_id = StoredValue::new(format!("{test_id}-keys"));
    let special_keys_test_id = StoredValue::new(format!("{test_id}-special-keys"));
    let function_keys_test_id = StoredValue::new(format!("{test_id}-function-keys"));
    let key_test_id_prefix = StoredValue::new(format!("{test_id}-key"));
    let modifiers_test_id = StoredValue::new(format!("{test_id}-modifiers"));
    let apply_test_id = StoredValue::new(format!("{test_id}-apply"));
    view! {
        <DialogSheet
            close_label=labels.get_value().close
            title=labels.get_value().title
            description=labels.get_value().description
            presentation=DialogSheetPresentation::Floating
        >
            <div class="ui-key-combination-sheet-content">
                <p class="ui-key-combination-heading">{labels.get_value().modifiers}</p>
                <div
                    class="ui-key-combination-modifier-grid"
                    role="group"
                    aria-label=labels.get_value().modifiers
                    data-testid=modifiers_test_id.get_value()
                >
                    {[
                        (TerminalKeyCombinationModifier::Control, labels.get_value().control),
                        (TerminalKeyCombinationModifier::Alt, labels.get_value().alt),
                    ]
                        .into_iter()
                        .map(|(modifier, label)| {
                            let aria_label = label.clone();
                            view! {
                                <SelectableTile
                                    presentation=SelectableTilePresentation::Text
                                    aria_label
                                    selected=Signal::derive(move || {
                                        draft.get().modifier == Some(modifier)
                                    })
                                    disabled=Signal::derive(move || {
                                        !draft.get().supports_modifier(modifier)
                                    })
                                    on_click=Callback::new(move |()| {
                                        draft.update(|draft| draft.toggle_modifier(modifier));
                                    })
                                >
                                    {label}
                                </SelectableTile>
                            }
                        })
                        .collect_view()}
                </div>
                <KeyCombinationKeyGrid
                    heading=labels.get_value().keys
                    keys=KEY_COMBINATION_CHARACTER_KEYS
                        .chars()
                        .filter_map(|key| TerminalPrintableKey::try_new(key).ok())
                        .map(TerminalKeyCombinationKey::Printable)
                        .collect()
                    draft
                    test_id=keys_test_id.get_value()
                    key_test_id_prefix=key_test_id_prefix.get_value()
                />
                <KeyCombinationKeyGrid
                    heading=labels.get_value().special_keys
                    keys=KEY_COMBINATION_SPECIAL_KEYS
                        .into_iter()
                        .map(TerminalKeyCombinationKey::Named)
                        .collect()
                    draft
                    test_id=special_keys_test_id.get_value()
                    key_test_id_prefix=key_test_id_prefix.get_value()
                />
                <KeyCombinationKeyGrid
                    heading=labels.get_value().function_keys
                    keys=KEY_COMBINATION_FUNCTION_KEYS
                        .into_iter()
                        .map(TerminalKeyCombinationKey::Named)
                        .collect()
                    draft
                    test_id=function_keys_test_id.get_value()
                    key_test_id_prefix=key_test_id_prefix.get_value()
                />
            </div>
            <DialogActions slot:actions>
                <IconButton
                    variant=IconButtonVariant::Primary
                    aria_label=labels.get_value().apply
                    test_id=apply_test_id.get_value()
                    disabled=apply_disabled
                    on_click=Callback::new(move |()| {
                        if let Some(combination) = draft.get_untracked().combination() {
                            on_change.run(combination);
                            dialog.close();
                        }
                    })
                >
                    <LucideIcon icon=icondata::LuCheck size=24 />
                </IconButton>
            </DialogActions>
        </DialogSheet>
    }
}

#[component]
fn KeyCombinationKeyGrid(
    heading: String,
    keys: Vec<TerminalKeyCombinationKey>,
    draft: RwSignal<KeyCombinationDraft>,
    test_id: String,
    key_test_id_prefix: String,
) -> impl IntoView {
    view! {
        <p class="ui-key-combination-heading">{heading.clone()}</p>
        <div class="ui-key-combination-grid" role="group" aria-label=heading data-testid=test_id>
            {keys
                .into_iter()
                .map(|key| {
                    let label = key_combination_key_label(key);
                    let key_test_id = format!("{key_test_id_prefix}-{key}");
                    view! {
                        <SelectableTile
                            aria_label=label.clone()
                            title=label.clone()
                            selected=Signal::derive(move || draft.get().key == Some(key))
                            test_id=key_test_id
                            on_click=Callback::new(move |()| {
                                draft.update(|draft| draft.select_key(key));
                            })
                        >
                            <span class="ui-key-combination-key">{label}</span>
                        </SelectableTile>
                    }
                })
                .collect_view()}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(value: &str) -> TerminalKeyCombinationKey {
        value.parse::<TerminalKeyCombinationKey>().unwrap()
    }

    fn combination(
        value: &str,
        modifier: Option<TerminalKeyCombinationModifier>,
    ) -> Result<KeyCombination, KeyCombinationError> {
        KeyCombination::try_new(TerminalKeyCombination::try_new(key(value), modifier).unwrap())
    }

    #[test]
    fn character_keys_require_a_cataloged_key_and_a_modifier() {
        assert!(combination("w", Some(TerminalKeyCombinationModifier::Alt)).is_ok());
        assert!(combination("w", None).is_err());
        assert!(combination("W", Some(TerminalKeyCombinationModifier::Alt)).is_err());
        assert!(combination("-", Some(TerminalKeyCombinationModifier::Alt)).is_err());
    }

    #[test]
    fn named_keys_accept_an_optional_modifier() {
        assert!(combination("page_up", None).is_ok());
        assert_eq!(
            combination("end", Some(TerminalKeyCombinationModifier::Control))
                .unwrap()
                .label("Ctrl", "Alt"),
            "Ctrl + End"
        );
    }

    #[test]
    fn draft_requires_a_modifier_for_characters_and_toggles_the_active_modifier_off() {
        let mut draft = KeyCombinationDraft::default();
        draft.select_key(key("l"));
        assert_eq!(draft.combination(), None);

        draft.toggle_modifier(TerminalKeyCombinationModifier::Control);
        assert_eq!(
            draft.combination(),
            combination("l", Some(TerminalKeyCombinationModifier::Control)).ok()
        );

        draft.toggle_modifier(TerminalKeyCombinationModifier::Control);
        assert_eq!(draft.combination(), None);
    }

    #[test]
    fn draft_drops_and_blocks_modifiers_the_selected_key_cannot_send() {
        let mut draft = KeyCombinationDraft::default();
        draft.toggle_modifier(TerminalKeyCombinationModifier::Control);
        draft.select_key(key("enter"));
        assert_eq!(draft.combination(), combination("enter", None).ok());

        draft.toggle_modifier(TerminalKeyCombinationModifier::Control);
        assert_eq!(draft.modifier, None);
        assert!(!draft.supports_modifier(TerminalKeyCombinationModifier::Control));
        assert!(draft.supports_modifier(TerminalKeyCombinationModifier::Alt));
    }
}
