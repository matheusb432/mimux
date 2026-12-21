//! Ghostty 1.4.0 keybindings for mimux-gui: Ghostty's default Linux bindings with the configured
//! `keybind` entries applied over them as Ghostty's `Keybinds` applies them, matched against key
//! events as `Binding.Set.getEvent` matches them, and what each bound action does here.
//!
//! [`Keybindings`] holds the bindings; [`KeyboardBindings`] follows one window's key sequences, key
//! tables, and consumed presses. [`effect`] maps each Ghostty action to the window, the shown tab's
//! terminal, or the keyboard state, or reports it unsupported, in which case it never performs.
//! Unlike Ghostty, a binding whose actions are all unsupported leaves its key to the program as if
//! unbound, so keys bound to features mimux-gui lacks, such as splits, reach tmux.

mod defaults;
mod keyboard;
mod shortcut_label;

use std::collections::HashMap;

use mimux_models::ghostty::config::keybind::{
    CloseTabMode, CopyFormat, KeyModifier, KeyModifiers, KeyTableName, KeyTrigger, Keybind,
    KeybindAction, KeybindDirective, KeybindFlag, KeybindFlags, OtherKeybindAction, PhysicalKey,
    TriggerKey,
};
use mimux_terminal_engine::{ClipboardDestination, Key, KeyInput, Modifiers};
use mimux_wire::terminal::input::keybind_action_bytes;

pub use self::keyboard::{
    ActionOutcome, BoundKey, KeyPress, KeyboardAction, KeyboardBindings, Settlement,
};
use crate::tab_terminal::{BindingAction, ViewportScroll};

/// Ghostty's `max_active_key_tables` in `src/Surface.zig`.
const ACTIVE_TABLES_MAX: usize = 8;
/// Ghostty's largest font size in points, and its smallest.
const FONT_SIZE_POINTS_MAX: f32 = 255.0;
const FONT_SIZE_POINTS_MIN: f32 = 1.0;

/// The bindings one configuration produces: the root set and the named key tables.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keybindings {
    root: BindingSet,
    tables: HashMap<KeyTableName, BindingSet>,
    /// Where a `chain=` entry appends: the root set or the table bound most recently.
    chain_target: Option<KeyTableName>,
}

/// What building the bindings found that the window's log reports.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KeybindingReport {
    /// Ghostty actions the configuration binds that mimux-gui does not perform, in the order
    /// they first appear.
    pub unsupported_actions: Vec<&'static str>,
    /// Whether a `global:` binding exists; mimux-gui runs those only while it has focus.
    pub global_bindings: bool,
    /// `chain=` entries that follow no binding or chain `unbind`, which Ghostty rejects.
    pub invalid_chains: usize,
}

impl Keybindings {
    /// Ghostty's default Linux bindings with `directives` applied in order.
    #[must_use]
    pub fn from_directives(directives: &[KeybindDirective]) -> (Self, KeybindingReport) {
        let mut bindings = Self::defaults();
        let mut report = KeybindingReport::default();
        for directive in directives {
            bindings.apply(directive, &mut report);
        }
        (bindings, report)
    }

    fn defaults() -> Self {
        let mut bindings = Self::default();
        for (trigger, action, flags) in defaults::default_bindings() {
            bindings.root.put(
                &[Trigger::new(trigger)],
                &BindingActions::new(flags, action),
            );
        }
        bindings
    }

    fn apply(&mut self, directive: &KeybindDirective, report: &mut KeybindingReport) {
        match directive {
            KeybindDirective::Clear => *self = Self::default(),
            KeybindDirective::Bind(keybind) => {
                report.note(keybind);
                self.root.put_keybind(keybind);
                self.chain_target = None;
            }
            KeybindDirective::BindInTable { table, keybind } => {
                report.note(keybind);
                self.tables
                    .entry(table.clone())
                    .or_default()
                    .put_keybind(keybind);
                self.chain_target = Some(table.clone());
            }
            KeybindDirective::ResetTable(table) => {
                self.tables.insert(table.clone(), BindingSet::default());
                self.chain_target = None;
            }
            KeybindDirective::Chain(action) => {
                report.note_action(action);
                let set = match &self.chain_target {
                    None => Some(&mut self.root),
                    Some(table) => self.tables.get_mut(table),
                };
                let chained = *action != KeybindAction::Unbind
                    && set.is_some_and(|set| set.append_chain(action.clone()));
                if !chained {
                    report.invalid_chains += 1;
                }
            }
        }
    }

    fn set(&self, table: Option<&KeyTableName>) -> Option<&BindingSet> {
        match table {
            None => Some(&self.root),
            Some(table) => self.tables.get(table),
        }
    }

    #[cfg(test)]
    fn lookup(&self, key: &KeyInput) -> Option<&Binding> {
        self.root.get_event(&BindingKey::new(key))
    }
}

impl KeybindingReport {
    fn note(&mut self, keybind: &Keybind) {
        if keybind.flags().contains(KeybindFlag::Global) {
            self.global_bindings = true;
        }
        self.note_action(keybind.action());
    }

    fn note_action(&mut self, action: &KeybindAction) {
        if *action == KeybindAction::Unbind {
            return;
        }
        if let BindingEffect::Unsupported(name) = effect(action)
            && !self.unsupported_actions.contains(&name)
        {
            self.unsupported_actions.push(name);
        }
    }
}

/// A trigger as Ghostty compares them: only Shift, Control, Alt, and Super count, and characters
/// match case-insensitively.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Trigger {
    modifiers: KeyModifiers,
    key: TriggerKey,
}

impl Trigger {
    fn new(trigger: KeyTrigger) -> Self {
        Self {
            modifiers: binding_modifiers(trigger.modifiers),
            key: match trigger.key {
                TriggerKey::Unicode(character) => TriggerKey::Unicode(fold(character)),
                key @ (TriggerKey::Physical(_) | TriggerKey::CatchAll) => key,
            },
        }
    }
}

fn binding_modifiers(modifiers: KeyModifiers) -> KeyModifiers {
    [
        KeyModifier::Shift,
        KeyModifier::Ctrl,
        KeyModifier::Alt,
        KeyModifier::Super,
    ]
    .into_iter()
    .filter(|modifier| modifiers.contains(*modifier))
    .fold(KeyModifiers::EMPTY, KeyModifiers::with)
}

/// Ghostty's case folding for triggers; a character that folds to several keeps its own.
fn fold(character: char) -> char {
    let mut lower = character.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(folded), None) => folded,
        _ => character,
    }
}

/// A key event's parts that bindings match, after Ghostty's `KeyEvent`.
#[derive(Clone, Copy, Debug)]
struct BindingKey {
    physical: Option<PhysicalKey>,
    modifiers: KeyModifiers,
    /// The text the key typed, when it is one character.
    character: Option<char>,
    unshifted: Option<char>,
}

impl BindingKey {
    fn new(key: &KeyInput) -> Self {
        let character = key.text.as_deref().and_then(|text| {
            let mut characters = text.chars();
            characters.next().filter(|_| characters.next().is_none())
        });
        Self {
            physical: physical_key(key.key),
            modifiers: [
                (Modifiers::SHIFT, KeyModifier::Shift),
                (Modifiers::CONTROL, KeyModifier::Ctrl),
                (Modifiers::ALT, KeyModifier::Alt),
                (Modifiers::SUPER, KeyModifier::Super),
            ]
            .into_iter()
            .filter(|(engine, _)| key.modifiers.contains(*engine))
            .fold(KeyModifiers::EMPTY, |modifiers, (_, modifier)| {
                modifiers.with(modifier)
            }),
            character,
            unshifted: key.unshifted,
        }
    }
}

/// A binding set: triggers bound to actions, or leading into nested sets for key sequences.
#[derive(Clone, Debug, Default, PartialEq)]
struct BindingSet {
    bindings: HashMap<Trigger, Binding>,
    /// The sequence of the binding a `chain=` entry appends to, while it is valid.
    chain_parent: Option<Vec<Trigger>>,
}

#[derive(Clone, Debug, PartialEq)]
enum Binding {
    /// The first triggers of key sequences.
    Leader(BindingSet),
    Actions(BindingActions),
}

/// The flags and the actions, in chain order, of one binding; never empty.
#[derive(Clone, Debug, PartialEq)]
pub struct BindingActions {
    flags: KeybindFlags,
    actions: Vec<KeybindAction>,
}

impl BindingActions {
    fn new(flags: KeybindFlags, action: KeybindAction) -> Self {
        Self {
            flags,
            actions: vec![action],
        }
    }

    #[must_use]
    pub const fn flags(&self) -> KeybindFlags {
        self.flags
    }

    #[must_use]
    pub fn actions(&self) -> &[KeybindAction] {
        &self.actions
    }

    /// Whether no action is one mimux-gui performs.
    fn performs_nothing(&self) -> bool {
        self.actions
            .iter()
            .all(|action| matches!(effect(action), BindingEffect::Unsupported(_)))
    }

    /// Ghostty consumes the key unless the binding says `unconsumed:`, and always for `all:` and
    /// `global:` bindings.
    fn consumes(&self) -> bool {
        !self.flags.contains(KeybindFlag::Unconsumed)
            || self.flags.contains(KeybindFlag::All)
            || self.flags.contains(KeybindFlag::Global)
    }
}

/// Whether a put added a binding or unbound one, as Ghostty's `SequenceUnbind` tells its callers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Put {
    Added,
    Unbound,
    /// An unbind that ended in a nested set, which keeps other bindings.
    UnboundInside,
}

impl BindingSet {
    fn put_keybind(&mut self, keybind: &Keybind) {
        let sequence: Vec<_> = keybind
            .sequence()
            .iter()
            .copied()
            .map(Trigger::new)
            .collect();
        let actions = BindingActions::new(keybind.flags(), keybind.action().clone());
        self.chain_parent = match self.put(&sequence, &actions) {
            Put::Added => Some(sequence),
            Put::Unbound | Put::UnboundInside => None,
        };
    }

    /// Ghostty's `parseAndPutRecurse`: leaders become nested sets, a leaf replaces whatever the
    /// trigger held, and `unbind` removes the binding and any leader left empty, restoring an
    /// action the new leader replaced.
    fn put(&mut self, sequence: &[Trigger], actions: &BindingActions) -> Put {
        let Some((trigger, rest)) = sequence.split_first() else {
            return Put::UnboundInside;
        };
        if rest.is_empty() {
            if actions.actions == [KeybindAction::Unbind] {
                self.bindings.remove(trigger);
                return Put::Unbound;
            }
            self.bindings
                .insert(*trigger, Binding::Actions(actions.clone()));
            return Put::Added;
        }
        let old = self.bindings.remove(trigger);
        if let Some(Binding::Leader(mut leader)) = old {
            let put = leader.put(rest, actions);
            if put == Put::Unbound && leader.bindings.is_empty() {
                return Put::Unbound;
            }
            self.bindings.insert(*trigger, Binding::Leader(leader));
            return match put {
                Put::Added => Put::Added,
                Put::Unbound | Put::UnboundInside => Put::UnboundInside,
            };
        }
        let mut leader = Self::default();
        if leader.put(rest, actions) == Put::Added {
            self.bindings.insert(*trigger, Binding::Leader(leader));
            return Put::Added;
        }
        if let Some(old) = old {
            self.bindings.insert(*trigger, old);
        }
        Put::UnboundInside
    }

    /// Appends `action` to the binding a `chain=` entry follows; false without one.
    fn append_chain(&mut self, action: KeybindAction) -> bool {
        let Some(sequence) = self.chain_parent.clone() else {
            return false;
        };
        let Some(Binding::Actions(actions)) = self.get_sequence_mut(&sequence) else {
            return false;
        };
        actions.actions.push(action);
        true
    }

    fn get_sequence_mut(&mut self, sequence: &[Trigger]) -> Option<&mut Binding> {
        let (trigger, rest) = sequence.split_first()?;
        let binding = self.bindings.get_mut(trigger)?;
        match (binding, rest.is_empty()) {
            (binding, true) => Some(binding),
            (Binding::Leader(leader), false) => leader.get_sequence_mut(rest),
            (Binding::Actions(_), false) => None,
        }
    }

    /// The set a key sequence reached, following leaders from this one.
    fn leader(&self, sequence: &[Trigger]) -> Option<&Self> {
        let Some((trigger, rest)) = sequence.split_first() else {
            return Some(self);
        };
        match self.bindings.get(trigger)? {
            Binding::Leader(leader) => leader.leader(rest),
            Binding::Actions(_) => None,
        }
    }

    /// Ghostty's `getEvent`: the physical key, then the typed character, then the unshifted
    /// character, then a catch-all with the event's modifiers, then one without.
    fn get_event(&self, key: &BindingKey) -> Option<&Binding> {
        self.get_event_trigger(key).map(|(_, binding)| binding)
    }

    fn get_event_trigger(&self, key: &BindingKey) -> Option<(Trigger, &Binding)> {
        let modifiers = key.modifiers;
        let candidates = [
            key.physical.map(TriggerKey::Physical),
            key.character
                .map(|character| TriggerKey::Unicode(fold(character))),
            key.unshifted
                .map(|character| TriggerKey::Unicode(fold(character))),
        ];
        candidates
            .into_iter()
            .flatten()
            .map(|key| Trigger { modifiers, key })
            .chain([
                Trigger {
                    modifiers,
                    key: TriggerKey::CatchAll,
                },
                Trigger {
                    modifiers: KeyModifiers::EMPTY,
                    key: TriggerKey::CatchAll,
                },
            ])
            .find_map(|trigger| Some((trigger, self.bindings.get(&trigger)?)))
    }

    /// The binding of `catch_all` without modifiers.
    fn catch_all(&self) -> Option<&Binding> {
        self.bindings.get(&Trigger {
            modifiers: KeyModifiers::EMPTY,
            key: TriggerKey::CatchAll,
        })
    }
}

/// What mimux-gui does for a bound Ghostty action.
#[derive(Clone, Debug, PartialEq)]
pub enum BindingEffect {
    /// The window performs it on the GTK main thread.
    Window(WindowAction),
    /// The tab terminal that received the key performs it.
    Terminal(BindingAction),
    /// Changes the window's key tables or key sequence.
    Keyboard(KeyboardAction),
    /// Swallows the key.
    Ignore,
    /// A Ghostty action mimux-gui does not perform, by its Ghostty name.
    Unsupported(&'static str),
}

/// Window-level actions, performed by the window that received the key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowAction {
    /// Ghostty's `new_tab`: the session palette, which opens sessions as tabs.
    OpenPalette,
    /// Ghostty's `toggle_command_palette`.
    TogglePalette,
    CloseTab(CloseTabMode),
    PreviousTab,
    NextTab,
    LastTab,
    /// A one-based position; past the last tab selects the last.
    GotoTab(usize),
    /// Ghostty's `move_tab`: moves the shown tab by a signed offset among its project's tabs.
    MoveTab(isize),
    ReloadConfig,
    /// Ghostty's `open_config`: the window's Settings tab, which runs the settings picker; the
    /// quake and Ask windows, which have no Settings tab, toggle their Appearance panel instead.
    OpenSettings,
    FontSize(FontSizeChange),
    Paste(ClipboardDestination),
    ToggleFullscreen,
    ToggleMaximize,
    CloseWindow,
    /// Ghostty's `toggle_tab_overview`: the session window's Agents panel, which overviews the
    /// sessions agents run in.
    ToggleAgentsPanel,
    /// Ghostty's `inspector:toggle`: the session window's Branches panel, which inspects every
    /// project's branches as Ghostty's inspector panel inspects its terminal.
    ToggleBranchesPanel,
    /// Ghostty's `toggle_window_float_on_top`: pins the quake, which autohide then leaves shown.
    TogglePin,
    /// Ghostty's `new_split`, in any direction: the session window's task picker, which starts
    /// agents on pwf tasks in new tabs or the shown one.
    ToggleTaskPicker,
}

/// A font size binding, applied to the window's terminals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontSizeChange {
    Increase(f32),
    Decrease(f32),
    Set(f32),
    /// Back to the configured `font-size`.
    Reset,
}

impl FontSizeChange {
    /// The size in points after the change, clamped as Ghostty clamps it.
    #[must_use]
    pub fn apply(self, current: f32, configured: f32) -> f32 {
        let delta = |delta: f32| delta.clamp(0.0, FONT_SIZE_POINTS_MAX);
        match self {
            Self::Increase(points) => (current + delta(points)).min(FONT_SIZE_POINTS_MAX),
            Self::Decrease(points) => (current - delta(points)).max(FONT_SIZE_POINTS_MIN),
            Self::Set(points) => points.clamp(FONT_SIZE_POINTS_MIN, FONT_SIZE_POINTS_MAX),
            Self::Reset => configured,
        }
    }
}

/// What mimux-gui does for `action`.
#[must_use]
pub fn effect(action: &KeybindAction) -> BindingEffect {
    use BindingEffect::{Ignore, Keyboard, Terminal, Unsupported, Window};
    match action {
        KeybindAction::Ignore => Ignore,
        // Unbinding happens while bindings are built, so no binding holds it.
        KeybindAction::Unbind => Unsupported("unbind"),
        KeybindAction::Csi(_) | KeybindAction::Esc(_) | KeybindAction::Text(_) => Terminal(
            BindingAction::Write(keybind_action_bytes(action).unwrap_or_default()),
        ),
        // The engine copies plain text, which every format holds.
        KeybindAction::CopyToClipboard(
            CopyFormat::Plain | CopyFormat::Mixed | CopyFormat::Vt | CopyFormat::Html,
        ) => Terminal(BindingAction::CopySelection(ClipboardDestination::Standard)),
        KeybindAction::PasteFromClipboard => {
            Window(WindowAction::Paste(ClipboardDestination::Standard))
        }
        KeybindAction::PasteFromSelection => {
            Window(WindowAction::Paste(ClipboardDestination::Selection))
        }
        KeybindAction::IncreaseFontSize(points) => {
            Window(WindowAction::FontSize(FontSizeChange::Increase(*points)))
        }
        KeybindAction::DecreaseFontSize(points) => {
            Window(WindowAction::FontSize(FontSizeChange::Decrease(*points)))
        }
        KeybindAction::ResetFontSize => Window(WindowAction::FontSize(FontSizeChange::Reset)),
        KeybindAction::SetFontSize(points) => {
            Window(WindowAction::FontSize(FontSizeChange::Set(*points)))
        }
        KeybindAction::NewTab => Window(WindowAction::OpenPalette),
        KeybindAction::ToggleCommandPalette => Window(WindowAction::TogglePalette),
        KeybindAction::PreviousTab => Window(WindowAction::PreviousTab),
        KeybindAction::NextTab => Window(WindowAction::NextTab),
        KeybindAction::LastTab => Window(WindowAction::LastTab),
        KeybindAction::GotoTab(position) => Window(WindowAction::GotoTab(*position)),
        KeybindAction::MoveTab(offset) => Window(WindowAction::MoveTab(*offset)),
        KeybindAction::CloseTab(mode) => Window(WindowAction::CloseTab(*mode)),
        KeybindAction::CloseSurface => Window(WindowAction::CloseTab(CloseTabMode::This)),
        KeybindAction::ReloadConfig => Window(WindowAction::ReloadConfig),
        KeybindAction::SelectAll => Terminal(BindingAction::SelectAll),
        KeybindAction::ScrollToTop => Terminal(BindingAction::ScrollViewport(ViewportScroll::Top)),
        KeybindAction::ScrollToBottom => {
            Terminal(BindingAction::ScrollViewport(ViewportScroll::Bottom))
        }
        KeybindAction::ScrollPageUp => {
            Terminal(BindingAction::ScrollViewport(ViewportScroll::Pages(-1)))
        }
        KeybindAction::ScrollPageDown => {
            Terminal(BindingAction::ScrollViewport(ViewportScroll::Pages(1)))
        }
        KeybindAction::ScrollPageLines(lines) => Terminal(BindingAction::ScrollViewport(
            ViewportScroll::Rows(isize::from(*lines)),
        )),
        KeybindAction::ActivateKeyTable(table) => Keyboard(KeyboardAction::ActivateTable {
            table: table.clone(),
            once: false,
        }),
        KeybindAction::ActivateKeyTableOnce(table) => Keyboard(KeyboardAction::ActivateTable {
            table: table.clone(),
            once: true,
        }),
        KeybindAction::DeactivateKeyTable => Keyboard(KeyboardAction::DeactivateTable),
        KeybindAction::DeactivateAllKeyTables => Keyboard(KeyboardAction::DeactivateAllTables),
        KeybindAction::EndKeySequence => Keyboard(KeyboardAction::EndSequence),
        KeybindAction::ClearScreen => Unsupported("clear_screen"),
        KeybindAction::Other(other) => other_effect(other),
    }
}

fn other_effect(action: &OtherKeybindAction) -> BindingEffect {
    match action.name {
        "reset" => BindingEffect::Terminal(BindingAction::Reset),
        "toggle_fullscreen" => BindingEffect::Window(WindowAction::ToggleFullscreen),
        "toggle_maximize" => BindingEffect::Window(WindowAction::ToggleMaximize),
        "open_config" => BindingEffect::Window(WindowAction::OpenSettings),
        "toggle_tab_overview" => BindingEffect::Window(WindowAction::ToggleAgentsPanel),
        "inspector" if action.parameter.as_deref() == Some("toggle") => {
            BindingEffect::Window(WindowAction::ToggleBranchesPanel)
        }
        "toggle_window_float_on_top" => BindingEffect::Window(WindowAction::TogglePin),
        "new_split" => BindingEffect::Window(WindowAction::ToggleTaskPicker),
        // mimux-gui has one window, so quitting closes it.
        "close_window" | "quit" => BindingEffect::Window(WindowAction::CloseWindow),
        name => BindingEffect::Unsupported(name),
    }
}

/// The binding name of an engine key, which follows Ghostty's physical keys one to one.
fn physical_key(key: Key) -> Option<PhysicalKey> {
    macro_rules! same_names {
        ($($name:ident),* $(,)?) => {
            match key {
                $(Key::$name => PhysicalKey::$name,)*
                Key::A => PhysicalKey::KeyA,
                Key::B => PhysicalKey::KeyB,
                Key::C => PhysicalKey::KeyC,
                Key::D => PhysicalKey::KeyD,
                Key::E => PhysicalKey::KeyE,
                Key::F => PhysicalKey::KeyF,
                Key::G => PhysicalKey::KeyG,
                Key::H => PhysicalKey::KeyH,
                Key::I => PhysicalKey::KeyI,
                Key::J => PhysicalKey::KeyJ,
                Key::K => PhysicalKey::KeyK,
                Key::L => PhysicalKey::KeyL,
                Key::M => PhysicalKey::KeyM,
                Key::N => PhysicalKey::KeyN,
                Key::O => PhysicalKey::KeyO,
                Key::P => PhysicalKey::KeyP,
                Key::Q => PhysicalKey::KeyQ,
                Key::R => PhysicalKey::KeyR,
                Key::S => PhysicalKey::KeyS,
                Key::T => PhysicalKey::KeyT,
                Key::U => PhysicalKey::KeyU,
                Key::V => PhysicalKey::KeyV,
                Key::W => PhysicalKey::KeyW,
                Key::X => PhysicalKey::KeyX,
                Key::Y => PhysicalKey::KeyY,
                Key::Z => PhysicalKey::KeyZ,
                _ => return None,
            }
        };
    }
    Some(same_names! {
        Backquote, Backslash, BracketLeft, BracketRight, Comma,
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
        Equal, IntlBackslash, IntlRo, IntlYen,
        Minus, Period, Quote, Semicolon, Slash,
        AltLeft, AltRight, Backspace, CapsLock, ContextMenu, ControlLeft, ControlRight, Enter,
        MetaLeft, MetaRight, ShiftLeft, ShiftRight, Space, Tab, Convert, KanaMode, NonConvert,
        Delete, End, Help, Home, Insert, PageDown, PageUp,
        ArrowDown, ArrowLeft, ArrowRight, ArrowUp,
        NumLock, Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8,
        Numpad9, NumpadAdd, NumpadBackspace, NumpadClear, NumpadClearEntry, NumpadComma,
        NumpadDecimal, NumpadDivide, NumpadEnter, NumpadEqual, NumpadMemoryAdd, NumpadMemoryClear,
        NumpadMemoryRecall, NumpadMemoryStore, NumpadMemorySubtract, NumpadMultiply,
        NumpadParenLeft, NumpadParenRight, NumpadSubtract, NumpadSeparator, NumpadUp, NumpadDown,
        NumpadRight, NumpadLeft, NumpadBegin, NumpadHome, NumpadEnd, NumpadInsert, NumpadDelete,
        NumpadPageUp, NumpadPageDown,
        Escape, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18,
        F19, F20, F21, F22, F23, F24, F25, Fn, FnLock, PrintScreen, ScrollLock, Pause,
        BrowserBack, BrowserFavorites, BrowserForward, BrowserHome, BrowserRefresh, BrowserSearch,
        BrowserStop, Eject, LaunchApp1, LaunchApp2, LaunchMail, MediaPlayPause, MediaSelect,
        MediaStop, MediaTrackNext, MediaTrackPrevious, Power, Sleep, AudioVolumeDown,
        AudioVolumeMute, AudioVolumeUp, WakeUp, Copy, Cut, Paste,
    })
}

#[cfg(test)]
mod tests;
