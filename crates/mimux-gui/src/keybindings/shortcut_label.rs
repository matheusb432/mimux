//! How a tooltip names the keys bound to a window action.

use mimux_models::ghostty::config::keybind::{KeyModifier, TriggerKey};

use super::{Binding, BindingEffect, BindingSet, Keybindings, Trigger, WindowAction, effect};
use crate::sentence::capitalized;

impl Keybindings {
    /// The keys that perform `action` outside a key table, such as `Ctrl+Shift+T`, or `None` when
    /// no key does. Of several bindings, it names the shortest.
    #[must_use]
    pub fn shortcut_label(&self, action: WindowAction) -> Option<String> {
        self.root
            .shortcut_labels(&BindingEffect::Window(action))
            .into_iter()
            .min_by(|left, right| (left.len(), left).cmp(&(right.len(), right)))
    }
}

impl BindingSet {
    fn shortcut_labels(&self, bound: &BindingEffect) -> Vec<String> {
        self.bindings
            .iter()
            .filter_map(|(trigger, binding)| Some((trigger_label(*trigger)?, binding)))
            .flat_map(|(label, binding)| match binding {
                Binding::Leader(set) => set
                    .shortcut_labels(bound)
                    .into_iter()
                    .map(|rest| format!("{label}, {rest}"))
                    .collect(),
                Binding::Actions(actions)
                    if actions
                        .actions()
                        .iter()
                        .any(|action| effect(action) == *bound) =>
                {
                    vec![label]
                }
                Binding::Actions(_) => Vec::new(),
            })
            .collect()
    }
}

fn trigger_label(trigger: Trigger) -> Option<String> {
    let key = match trigger.key {
        TriggerKey::Unicode(' ') => "Space".to_owned(),
        TriggerKey::Unicode(character) => character.to_uppercase().collect(),
        TriggerKey::Physical(key) => physical_key_label(key.name()),
        TriggerKey::CatchAll => return None,
    };
    let modifiers = [
        (KeyModifier::Ctrl, "Ctrl"),
        (KeyModifier::Alt, "Alt"),
        (KeyModifier::Shift, "Shift"),
        (KeyModifier::Super, "Super"),
    ];
    let mut names: Vec<&str> = modifiers
        .into_iter()
        .filter(|(modifier, _)| trigger.modifiers.contains(*modifier))
        .map(|(_, name)| name)
        .collect();
    names.push(&key);
    Some(names.join("+"))
}

/// `T` for `key_t`, `1` for `digit_1`, and `Page Up` for `page_up`.
fn physical_key_label(name: &str) -> String {
    name.strip_prefix("key_")
        .or_else(|| name.strip_prefix("digit_"))
        .unwrap_or(name)
        .split('_')
        .map(capitalized)
        .collect::<Vec<_>>()
        .join(" ")
}
