//! Ghostty `keybind` entries: triggers, flags, key tables, and actions.

use thiserror::Error;

mod physical_key;

pub use physical_key::PhysicalKey;

/// One `keybind` entry. Entries apply in order over Ghostty's default bindings;
/// an empty `keybind =` drops earlier entries so the defaults apply again.
#[derive(Clone, Debug, PartialEq)]
pub enum KeybindDirective {
    /// `keybind = clear`: remove every binding, including the defaults and every key table.
    Clear,
    /// A binding in the root table.
    Bind(Keybind),
    /// `<table>/<binding>`: a binding in a named key table.
    BindInTable {
        table: KeyTableName,
        keybind: Keybind,
    },
    /// `<table>/`: define the table or remove all of its bindings.
    ResetTable(KeyTableName),
    /// `chain=<action>`: append an action to the most recent binding, in its table.
    Chain(KeybindAction),
}

/// A trigger sequence, its flags, and the action it performs.
#[derive(Clone, Debug, PartialEq)]
pub struct Keybind {
    flags: KeybindFlags,
    sequence: Vec<KeyTrigger>,
    action: KeybindAction,
}

impl Keybind {
    /// Global and all-surface bindings cannot be sequences.
    pub fn try_new(
        flags: KeybindFlags,
        sequence: Vec<KeyTrigger>,
        action: KeybindAction,
    ) -> Result<Self, KeybindError> {
        if sequence.is_empty() {
            return Err(KeybindError::SequenceEmpty);
        }
        if sequence.len() > 1
            && (flags.contains(KeybindFlag::Global) || flags.contains(KeybindFlag::All))
        {
            return Err(KeybindError::SequenceScope);
        }
        Ok(Self {
            flags,
            sequence,
            action,
        })
    }

    #[must_use]
    pub const fn flags(&self) -> KeybindFlags {
        self.flags
    }

    /// Leader triggers followed by the final trigger; never empty.
    #[must_use]
    pub fn sequence(&self) -> &[KeyTrigger] {
        &self.sequence
    }

    #[must_use]
    pub const fn action(&self) -> &KeybindAction {
        &self.action
    }
}

/// A set of members of a small enum, stored as bits.
macro_rules! member_set {
    ($(#[$attribute:meta])* $set:ident of $member:ident) => {
        $(#[$attribute])*
        #[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
        pub struct $set(u8);

        impl $set {
            pub const EMPTY: Self = Self(0);

            #[must_use]
            pub const fn contains(self, member: $member) -> bool {
                self.0 & (1 << member as u8) != 0
            }

            /// Returns `false` when the member was already present.
            pub fn insert(&mut self, member: $member) -> bool {
                let absent = !self.contains(member);
                self.0 |= 1 << member as u8;
                absent
            }

            #[must_use]
            pub const fn with(self, member: $member) -> Self {
                Self(self.0 | 1 << member as u8)
            }
        }
    };
}

/// A keybind prefix.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum KeybindFlag {
    /// `all:`: perform the action on every surface.
    All,
    /// `global:`: trigger even while the application is unfocused.
    Global,
    /// `unconsumed:`: also send the key's encoding to the running program.
    Unconsumed,
    /// `performable:`: consume the key only when the action can be performed.
    Performable,
}

member_set!(
    /// The prefixes on one keybind.
    KeybindFlags of KeybindFlag
);

/// Modifiers and one key, such as `ctrl+shift+t`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct KeyTrigger {
    pub modifiers: KeyModifiers,
    pub key: TriggerKey,
}

/// A generic modifier, which matches the key on either side.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum KeyModifier {
    Shift,
    Ctrl,
    Alt,
    Super,
    CapsLock,
    NumLock,
}

member_set!(
    /// The modifiers a trigger requires.
    KeyModifiers of KeyModifier
);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TriggerKey {
    /// A key location, independent of keyboard layout.
    Physical(PhysicalKey),
    /// The unmodified character a key produces, matched case-insensitively.
    Unicode(char),
    /// Any key no other binding matches.
    CatchAll,
}

/// A key table name: non-empty, without `/`, `=`, `+`, or `>`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct KeyTableName(String);

impl KeyTableName {
    pub fn try_new(name: String) -> Result<Self, KeybindError> {
        if name.is_empty() || name.contains(['/', '=', '+', '>']) {
            return Err(KeybindError::TableName);
        }
        Ok(Self(name))
    }
}

impl AsRef<str> for KeyTableName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// A binding action. Ghostty actions without a variant here stay in [`KeybindAction::Other`].
#[derive(Clone, Debug, PartialEq)]
pub enum KeybindAction {
    /// Swallow the key.
    Ignore,
    /// Remove the trigger's binding so the key reaches the running program.
    Unbind,
    /// Send `ESC [` followed by the text.
    Csi(String),
    /// Send `ESC` followed by the text.
    Esc(String),
    /// Send these bytes, the text with its Zig string escapes decoded: `\xNN` is one byte, so
    /// they need not be UTF-8.
    Text(Vec<u8>),
    CopyToClipboard(CopyFormat),
    PasteFromClipboard,
    PasteFromSelection,
    IncreaseFontSize(f32),
    DecreaseFontSize(f32),
    ResetFontSize,
    SetFontSize(f32),
    NewTab,
    PreviousTab,
    NextTab,
    LastTab,
    /// A one-based tab position.
    GotoTab(usize),
    /// Moves the tab by a signed offset.
    MoveTab(isize),
    CloseTab(CloseTabMode),
    CloseSurface,
    ReloadConfig,
    ToggleCommandPalette,
    SelectAll,
    ClearScreen,
    ScrollToTop,
    ScrollToBottom,
    ScrollPageUp,
    ScrollPageDown,
    ScrollPageLines(i16),
    ActivateKeyTable(KeyTableName),
    ActivateKeyTableOnce(KeyTableName),
    DeactivateKeyTable,
    DeactivateAllKeyTables,
    EndKeySequence,
    Other(OtherKeybindAction),
}

/// A valid Ghostty action Mimux does not model, with its unparsed parameter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OtherKeybindAction {
    pub name: &'static str,
    pub parameter: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CopyFormat {
    Plain,
    Vt,
    Html,
    /// Plain text with HTML alongside, letting the receiver choose.
    #[default]
    Mixed,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum CloseTabMode {
    #[default]
    This,
    Other,
    Right,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum KeybindError {
    #[error("a keybind needs a trigger")]
    SequenceEmpty,
    #[error("global and all keybinds cannot be sequences")]
    SequenceScope,
    #[error("key table names are non-empty and exclude `/`, `=`, `+`, and `>`")]
    TableName,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger(character: char) -> KeyTrigger {
        KeyTrigger {
            modifiers: KeyModifiers::EMPTY,
            key: TriggerKey::Unicode(character),
        }
    }

    #[test]
    fn sequences_are_non_empty_and_local_to_the_focused_surface() {
        let sequence = vec![trigger('a'), trigger('n')];
        let keybind =
            Keybind::try_new(KeybindFlags::EMPTY, sequence.clone(), KeybindAction::NewTab).unwrap();
        assert_eq!(keybind.sequence(), sequence);
        assert_eq!(
            Keybind::try_new(KeybindFlags::EMPTY, Vec::new(), KeybindAction::NewTab),
            Err(KeybindError::SequenceEmpty)
        );
        for flags in [
            KeybindFlags::EMPTY.with(KeybindFlag::Global),
            KeybindFlags::EMPTY.with(KeybindFlag::All),
        ] {
            assert_eq!(
                Keybind::try_new(flags, sequence.clone(), KeybindAction::NewTab),
                Err(KeybindError::SequenceScope)
            );
            assert!(Keybind::try_new(flags, vec![trigger('a')], KeybindAction::NewTab).is_ok());
        }
    }

    #[test]
    fn member_sets_report_repeated_members() {
        let mut modifiers = KeyModifiers::EMPTY;
        assert!(modifiers.insert(KeyModifier::Ctrl));
        assert!(!modifiers.insert(KeyModifier::Ctrl));
        assert!(modifiers.insert(KeyModifier::NumLock));
        assert_eq!(
            modifiers,
            KeyModifiers::EMPTY
                .with(KeyModifier::NumLock)
                .with(KeyModifier::Ctrl)
        );
        assert!(!modifiers.contains(KeyModifier::Shift));
    }

    #[test]
    fn table_names_exclude_binding_syntax() {
        assert_eq!(
            KeyTableName::try_new("copy mode:1".to_owned())
                .unwrap()
                .as_ref(),
            "copy mode:1"
        );
        for name in ["", "a/b", "a=b", "ctrl+a", "a>b"] {
            assert_eq!(
                KeyTableName::try_new(name.to_owned()),
                Err(KeybindError::TableName)
            );
        }
    }
}
