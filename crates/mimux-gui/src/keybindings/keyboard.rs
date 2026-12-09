//! One window's keyboard state for its bindings, after Ghostty 1.4.0's `maybeHandleBinding` in
//! `src/Surface.zig`: key sequences in progress and the keys they swallowed, active key tables,
//! and the last press a binding consumed, whose releases it consumes too.
//!
//! [`KeyboardBindings::key`] matches a key; the caller performs a matched binding's actions and
//! hands the outcome to [`KeyboardBindings::settle`], which decides what the program receives.

use std::mem;

use mimux_models::ghostty::config::keybind::{KeyTableName, KeybindAction, KeybindFlag};
use mimux_terminal_engine::{KeyAction, KeyInput};

use super::{
    ACTIVE_TABLES_MAX, Binding, BindingActions, BindingKey, BindingSet, Keybindings, Trigger,
};
use crate::tab_terminal::KeyIdentity;

/// A window's bindings and the keyboard state they act on.
#[derive(Debug)]
pub struct KeyboardBindings {
    bindings: Keybindings,
    sequence: Option<Sequence>,
    /// Keys the sequence in progress swallowed; the program receives them if it ends unbound.
    queued: Vec<KeyInput>,
    /// Active key tables, innermost last.
    tables: Vec<ActiveTable>,
    last_consumed: Option<KeyIdentity>,
}

/// The key sequence in progress: the set it started in and its triggers so far.
#[derive(Debug)]
struct Sequence {
    table: Option<KeyTableName>,
    triggers: Vec<Trigger>,
}

#[derive(Debug)]
struct ActiveTable {
    name: KeyTableName,
    /// Deactivates after its first binding.
    once: bool,
}

/// What a key does to the bindings.
#[derive(Debug, PartialEq)]
pub enum KeyPress {
    /// No binding matches: the program receives `flushed`, the keys an unmatched sequence
    /// swallowed, and then the key.
    Unbound { flushed: Vec<KeyInput> },
    /// The key leads a sequence, releases a consumed press, or ends a sequence the catch-all
    /// ignores.
    Swallowed,
    /// The key triggers a binding; perform its actions, then [`KeyboardBindings::settle`] it.
    Bound(BoundKey),
}

/// A key that triggered a binding, until it is settled.
#[derive(Debug, PartialEq)]
pub struct BoundKey {
    actions: BindingActions,
    key: KeyInput,
    /// The keys of the sequence this key completed.
    queued: Vec<KeyInput>,
    /// Whether an `end_key_sequence` action sends `queued` to the program.
    flush_queued: bool,
}

impl BoundKey {
    #[must_use]
    pub const fn actions(&self) -> &BindingActions {
        &self.actions
    }

    #[must_use]
    pub const fn key(&self) -> &KeyInput {
        &self.key
    }
}

/// Changes to the keyboard state that bindings perform.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KeyboardAction {
    ActivateTable {
        table: KeyTableName,
        once: bool,
    },
    DeactivateTable,
    DeactivateAllTables,
    /// Sends the keys of the sequence this binding ended to the program.
    EndSequence,
}

/// Whether a binding's actions performed, as its `performable:` flag asks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionOutcome {
    Performed,
    NotPerformed,
    /// Only terminal actions remain, and the terminal knows whether they perform, such as a copy
    /// that needs a selection.
    TerminalDecides,
}

/// What the program receives once a binding's actions ran.
#[derive(Debug, Default, PartialEq)]
pub struct Settlement {
    pub keys: Vec<KeyInput>,
    /// Whether the terminal sends `keys` only when none of its actions performs.
    pub unless_performed: bool,
}

impl KeyboardBindings {
    #[must_use]
    pub const fn new(bindings: Keybindings) -> Self {
        Self {
            bindings,
            sequence: None,
            queued: Vec::new(),
            tables: Vec::new(),
            last_consumed: None,
        }
    }

    /// Replaces the bindings, dropping any sequence in progress and every active table, as
    /// Ghostty does when its configuration reloads.
    pub fn set_bindings(&mut self, bindings: Keybindings) {
        *self = Self::new(bindings);
    }

    /// Matches `key` against the sequence in progress, the active tables from the innermost,
    /// and the root bindings, in Ghostty's order.
    pub fn key(&mut self, key: &KeyInput) -> KeyPress {
        if key.action == KeyAction::Release {
            let consumed = self.last_consumed == Some(KeyIdentity::from_key_input(key));
            return if consumed {
                KeyPress::Swallowed
            } else {
                KeyPress::Unbound {
                    flushed: Vec::new(),
                }
            };
        }
        let event = BindingKey::new(key);
        if let Some(sequence) = &self.sequence {
            let matched = self
                .bindings
                .set(sequence.table.as_ref())
                .and_then(|set| set.leader(&sequence.triggers))
                .and_then(|set| matched(set, &event));
            if let Some(matched) = matched {
                let mut triggers = sequence.triggers.clone();
                triggers.push(matched.trigger());
                let table = sequence.table.clone();
                return self.enter(table, triggers, matched, key);
            }
            // Modifiers alone keep the sequence going, so `ctrl+a>ctrl+b` works.
            if key.key.is_modifier() {
                return KeyPress::Unbound {
                    flushed: Vec::new(),
                };
            }
            if self.catch_all_ignores() {
                self.sequence = None;
                self.queued.clear();
                return KeyPress::Swallowed;
            }
            return KeyPress::Unbound {
                flushed: self.end_sequence(),
            };
        }
        let innermost = self.tables.len().checked_sub(1);
        for (index, table) in self.tables.iter().enumerate().rev() {
            let Some(matched) = self
                .bindings
                .tables
                .get(&table.name)
                .and_then(|set| matched(set, &event))
            else {
                continue;
            };
            let name = table.name.clone();
            if table.once && Some(index) == innermost {
                self.tables.pop();
            }
            let trigger = matched.trigger();
            return self.enter(Some(name), vec![trigger], matched, key);
        }
        match matched(&self.bindings.root, &event) {
            Some(matched) => {
                let trigger = matched.trigger();
                self.enter(None, vec![trigger], matched, key)
            }
            None => KeyPress::Unbound {
                flushed: Vec::new(),
            },
        }
    }

    fn enter(
        &mut self,
        table: Option<KeyTableName>,
        triggers: Vec<Trigger>,
        matched: Matched,
        key: &KeyInput,
    ) -> KeyPress {
        match matched {
            Matched::Leader(_) => {
                self.sequence = Some(Sequence { table, triggers });
                self.queued.push(key.clone());
                KeyPress::Swallowed
            }
            Matched::Actions(_, actions) if actions.performs_nothing() => KeyPress::Unbound {
                flushed: self.end_sequence(),
            },
            Matched::Actions(_, actions) => {
                self.last_consumed = None;
                self.sequence = None;
                KeyPress::Bound(BoundKey {
                    actions,
                    key: key.clone(),
                    queued: mem::take(&mut self.queued),
                    flush_queued: false,
                })
            }
        }
    }

    /// Ghostty's `catchAllIsIgnore`: the innermost active table's catch-all, else the root's.
    fn catch_all_ignores(&self) -> bool {
        self.tables
            .iter()
            .rev()
            .filter_map(|table| self.bindings.tables.get(&table.name))
            .chain([&self.bindings.root])
            .find_map(BindingSet::catch_all)
            .is_some_and(|binding| {
                matches!(binding, Binding::Actions(actions)
                    if actions.actions.contains(&KeybindAction::Ignore))
            })
    }

    /// Performs a keyboard action of `bound`'s binding; returns whether it performed.
    pub fn perform(&mut self, bound: &mut BoundKey, action: &KeyboardAction) -> bool {
        match action {
            KeyboardAction::ActivateTable { table, once } => {
                let duplicate = self.tables.last().is_some_and(|top| top.name == *table);
                if !self.bindings.tables.contains_key(table)
                    || duplicate
                    || self.tables.len() >= ACTIVE_TABLES_MAX
                {
                    return false;
                }
                self.tables.push(ActiveTable {
                    name: table.clone(),
                    once: *once,
                });
                true
            }
            KeyboardAction::DeactivateTable => self.tables.pop().is_some(),
            KeyboardAction::DeactivateAllTables => {
                let active = !self.tables.is_empty();
                self.tables.clear();
                active
            }
            KeyboardAction::EndSequence => {
                bound.flush_queued = true;
                true
            }
        }
    }

    /// Decides what the program receives once `bound`'s actions ran with `outcome`, after
    /// Ghostty: `ignore` swallows the key and its sequence, a `performable:` binding that did
    /// not perform lets them through, and otherwise its key reaches the program only when the
    /// binding is `unconsumed:`.
    pub fn settle(&mut self, bound: BoundKey, outcome: ActionOutcome) -> Settlement {
        let BoundKey {
            actions,
            key,
            mut queued,
            flush_queued,
        } = bound;
        let performable = actions.flags.contains(KeybindFlag::Performable);
        let ignores = actions.actions.contains(&KeybindAction::Ignore);
        let passes = !ignores
            && (!actions.consumes() || (performable && outcome == ActionOutcome::NotPerformed));
        if passes {
            queued.push(key);
            return Settlement {
                keys: queued,
                unless_performed: false,
            };
        }
        if !ignores && performable && outcome == ActionOutcome::TerminalDecides {
            queued.push(key);
            return Settlement {
                keys: queued,
                unless_performed: true,
            };
        }
        if !ignores {
            self.last_consumed = Some(KeyIdentity::from_key_input(&key));
        }
        if !flush_queued {
            queued.clear();
        }
        Settlement {
            keys: queued,
            unless_performed: false,
        }
    }

    /// Ends a sequence in progress, returning the keys it swallowed for the program.
    pub fn end_sequence(&mut self) -> Vec<KeyInput> {
        self.sequence = None;
        mem::take(&mut self.queued)
    }

    /// The actions a single key binds in the active tables or the root bindings, for keys that
    /// reach the window outside its terminal; sequences do not apply there.
    #[must_use]
    pub fn window_binding(&self, key: &KeyInput) -> Option<&BindingActions> {
        let event = BindingKey::new(key);
        self.tables
            .iter()
            .rev()
            .filter_map(|table| self.bindings.tables.get(&table.name))
            .chain([&self.bindings.root])
            .find_map(|set| match set.get_event(&event)? {
                Binding::Actions(actions) => Some(actions),
                Binding::Leader(_) => None,
            })
    }
}

/// A binding found for a key, detached from the set so the state can change.
enum Matched {
    Leader(Trigger),
    Actions(Trigger, BindingActions),
}

impl Matched {
    const fn trigger(&self) -> Trigger {
        match self {
            Self::Leader(trigger) | Self::Actions(trigger, _) => *trigger,
        }
    }
}

fn matched(set: &BindingSet, event: &BindingKey) -> Option<Matched> {
    let (trigger, binding) = set.get_event_trigger(event)?;
    Some(match binding {
        Binding::Leader(_) => Matched::Leader(trigger),
        Binding::Actions(actions) => Matched::Actions(trigger, actions.clone()),
    })
}
