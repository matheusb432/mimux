use leptos::prelude::*;
use thiserror::Error;

use super::{
    dialog::{
        DialogActions, DialogActionsPresentation, DialogRoot, DialogSheet, DialogSheetPresentation,
        DialogTrigger, DialogTriggerPresentation, use_dialog_control,
    },
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
    selectable_tile::{SelectableTile, SelectableTilePresentation},
};

const KEY_COMBINATION_KEYS: &str = "abcdefghijklmnopqrstuvwxyz0123456789";

/// Selects the single modifier in a [`KeyCombination`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyCombinationModifier {
    /// Selects the Control modifier.
    Control,
    /// Selects the Alt modifier.
    Alt,
}

/// Holds one lowercase ASCII alphanumeric key and one modifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyCombination {
    key: char,
    modifier: KeyCombinationModifier,
}

impl KeyCombination {
    /// Constructs a combination and normalizes ASCII letters to lowercase.
    pub fn try_new(
        key: char,
        modifier: KeyCombinationModifier,
    ) -> Result<Self, KeyCombinationError> {
        if !key.is_ascii_alphanumeric() {
            return Err(KeyCombinationError { key });
        }

        Ok(Self {
            key: key.to_ascii_lowercase(),
            modifier,
        })
    }

    /// Returns the normalized key.
    #[must_use]
    pub const fn key(self) -> char {
        self.key
    }

    /// Returns the selected modifier.
    #[must_use]
    pub const fn modifier(self) -> KeyCombinationModifier {
        self.modifier
    }

    /// Formats the combination with caller-provided modifier labels.
    #[must_use]
    pub fn label(self, control_label: &str, alt_label: &str) -> String {
        let modifier = match self.modifier {
            KeyCombinationModifier::Control => control_label,
            KeyCombinationModifier::Alt => alt_label,
        };
        format!("{modifier} + {}", self.key.to_ascii_uppercase())
    }
}

/// Reports a key outside the picker's ASCII alphanumeric catalogue.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("key combination requires an ASCII alphanumeric key, got {key:?}")]
pub struct KeyCombinationError {
    key: char,
}

/// Supplies caller-owned copy for [`KeyCombinationPicker`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyCombinationPickerLabels {
    pub title: String,
    pub description: String,
    pub empty: String,
    pub keys: String,
    pub modifiers: String,
    pub control: String,
    pub alt: String,
    pub close: String,
    pub apply: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct KeyCombinationDraft {
    key: Option<char>,
    modifier: Option<KeyCombinationModifier>,
}

impl KeyCombinationDraft {
    const fn from_combination(combination: Option<KeyCombination>) -> Self {
        match combination {
            Some(combination) => Self {
                key: Some(combination.key()),
                modifier: Some(combination.modifier()),
            },
            None => Self {
                key: None,
                modifier: None,
            },
        }
    }

    fn select_key(&mut self, key: char) {
        self.key = Some(key);
    }

    fn toggle_modifier(&mut self, modifier: KeyCombinationModifier) {
        self.modifier = (self.modifier != Some(modifier)).then_some(modifier);
    }

    fn combination(self) -> Option<KeyCombination> {
        KeyCombination::try_new(self.key?, self.modifier?).ok()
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
                <span class="flex items-center justify-center gap-2">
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
    let modifiers_test_id = StoredValue::new(format!("{test_id}-modifiers"));
    let apply_test_id = StoredValue::new(format!("{test_id}-apply"));
    let test_id = StoredValue::new(test_id);

    view! {
        <DialogSheet
            close_label=labels.get_value().close
            title=labels.get_value().title
            description=labels.get_value().description
            presentation=DialogSheetPresentation::Floating
        >
            <div class="ui-key-combination-sheet-content">
                <p class="text-xs font-bold uppercase tracking-overline text-faint">
                    {labels.get_value().keys}
                </p>
                <div
                    class="ui-key-combination-grid mt-2"
                    role="group"
                    aria-label=labels.get_value().keys
                    data-testid=keys_test_id.get_value()
                >
                    {KEY_COMBINATION_KEYS
                        .chars()
                        .map(|key| {
                            let label = key.to_ascii_uppercase().to_string();
                            let aria_label = label.clone();
                            let title = label.clone();
                            let key_test_id = format!("{}-key-{key}", test_id.get_value());
                            view! {
                                <SelectableTile
                                    aria_label
                                    title
                                    selected=Signal::derive(move || draft.get().key == Some(key))
                                    test_id=key_test_id
                                    on_click=Callback::new(move |()| {
                                        draft.update(|draft| draft.select_key(key));
                                    })
                                >
                                    <span class="font-mono text-sm font-bold">{label}</span>
                                </SelectableTile>
                            }
                        })
                        .collect_view()}
                </div>

                <p class="mt-4 text-xs font-bold uppercase tracking-overline text-faint">
                    {labels.get_value().modifiers}
                </p>
                <div
                    class="ui-key-combination-modifier-grid mt-2"
                    role="group"
                    aria-label=labels.get_value().modifiers
                    data-testid=modifiers_test_id.get_value()
                >
                    {[
                        (KeyCombinationModifier::Control, labels.get_value().control),
                        (KeyCombinationModifier::Alt, labels.get_value().alt),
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
            </div>
            <DialogActions presentation=DialogActionsPresentation::Sheet>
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combination_normalizes_letters_and_rejects_punctuation() {
        let combination = KeyCombination::try_new('W', KeyCombinationModifier::Alt);

        assert_eq!(
            combination,
            Ok(KeyCombination {
                key: 'w',
                modifier: KeyCombinationModifier::Alt,
            })
        );
        assert!(KeyCombination::try_new('-', KeyCombinationModifier::Control).is_err());
    }

    #[test]
    fn draft_requires_both_selections_and_toggles_the_active_modifier_off() {
        let mut draft = KeyCombinationDraft::default();
        draft.select_key('l');
        assert_eq!(draft.combination(), None);

        draft.toggle_modifier(KeyCombinationModifier::Control);
        assert_eq!(
            draft.combination(),
            KeyCombination::try_new('l', KeyCombinationModifier::Control).ok()
        );

        draft.toggle_modifier(KeyCombinationModifier::Control);
        assert_eq!(draft.combination(), None);
    }
}
