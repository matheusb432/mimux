use bitflags::bitflags;
use libghostty_vt::{key, mouse};

use crate::geometry::SurfacePoint;

/// A physical key event to encode for the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub action: KeyAction,
    pub modifiers: Modifiers,
    /// Modifiers the keyboard layout used to produce `text`, such as Shift for `A`.
    pub consumed_modifiers: Modifiers,
    /// Text the key produced under the current layout, if any.
    pub text: Option<String>,
    /// The character the key produces without modifiers, used by the kitty protocol.
    pub unshifted: Option<char>,
    /// Whether an input method is composing; composing keys encode nothing.
    pub composing: bool,
}

impl KeyInput {
    /// A press of `key` without modifiers or text.
    #[must_use]
    pub fn press(key: Key) -> Self {
        Self {
            key,
            action: KeyAction::Press,
            modifiers: Modifiers::empty(),
            consumed_modifiers: Modifiers::empty(),
            text: None,
            unshifted: None,
            composing: false,
        }
    }

    pub(crate) fn fill_upstream(&self, event: &mut key::Event<'_>) {
        event
            .set_key(self.key.to_upstream())
            .set_action(match self.action {
                KeyAction::Press => key::Action::Press,
                KeyAction::Release => key::Action::Release,
                KeyAction::Repeat => key::Action::Repeat,
            })
            .set_mods(self.modifiers.to_upstream())
            .set_consumed_mods(self.consumed_modifiers.to_upstream())
            .set_composing(self.composing)
            .set_utf8(self.text.as_deref())
            .set_unshifted_codepoint(self.unshifted.unwrap_or('\0'));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyAction {
    Press,
    Release,
    Repeat,
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Modifiers: u16 {
        const SHIFT = 1;
        const CONTROL = 1 << 1;
        const ALT = 1 << 2;
        const SUPER = 1 << 3;
        const CAPS_LOCK = 1 << 4;
        const NUM_LOCK = 1 << 5;
    }
}

impl Modifiers {
    pub(crate) fn to_upstream(self) -> key::Mods {
        [
            (Self::SHIFT, key::Mods::SHIFT),
            (Self::CONTROL, key::Mods::CTRL),
            (Self::ALT, key::Mods::ALT),
            (Self::SUPER, key::Mods::SUPER),
            (Self::CAPS_LOCK, key::Mods::CAPS_LOCK),
            (Self::NUM_LOCK, key::Mods::NUM_LOCK),
        ]
        .into_iter()
        .filter(|(modifier, _)| self.contains(*modifier))
        .fold(key::Mods::empty(), |mods, (_, upstream)| mods | upstream)
    }
}

macro_rules! physical_keys {
    ($($name:ident),+ $(,)?) => {
        /// A physical key named after its US-layout position, as in the W3C `KeyboardEvent.code`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum Key {
            $($name),+
        }

        impl Key {
            fn to_upstream(self) -> key::Key {
                match self {
                    $(Self::$name => key::Key::$name),+
                }
            }
        }
    };
}

physical_keys! {
    Unidentified, Backquote, Backslash, BracketLeft, BracketRight, Comma,
    Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    Equal, IntlBackslash, IntlRo, IntlYen,
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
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
}

/// A pointer event to report to a program that enabled mouse tracking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseInput {
    pub action: MouseAction,
    /// The button that changed; `None` for motion without a pressed button.
    pub button: Option<MouseButton>,
    pub modifiers: Modifiers,
    pub position: SurfacePoint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

/// Mouse buttons in X11 numbering; wheel steps arrive as presses of the wheel buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    Back,
    Forward,
}

impl MouseButton {
    pub(crate) fn to_upstream(self) -> mouse::Button {
        match self {
            Self::Left => mouse::Button::Left,
            Self::Middle => mouse::Button::Middle,
            Self::Right => mouse::Button::Right,
            Self::WheelUp => mouse::Button::Four,
            Self::WheelDown => mouse::Button::Five,
            Self::WheelLeft => mouse::Button::Six,
            Self::WheelRight => mouse::Button::Seven,
            Self::Back => mouse::Button::Eight,
            Self::Forward => mouse::Button::Nine,
        }
    }

    pub(crate) fn is_wheel(self) -> bool {
        matches!(
            self,
            Self::WheelUp | Self::WheelDown | Self::WheelLeft | Self::WheelRight
        )
    }
}

impl MouseAction {
    pub(crate) fn to_upstream(self) -> mouse::Action {
        match self {
            Self::Press => mouse::Action::Press,
            Self::Release => mouse::Action::Release,
            Self::Motion => mouse::Action::Motion,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusChange {
    Gained,
    Lost,
}

/// Where turning the mouse wheel goes under the terminal's current modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WheelTarget {
    /// The program tracks the mouse, so wheel steps are reported as wheel button presses.
    Program,
    /// The alternate screen with alternate scroll (mode 1007) and no mouse tracking: wheel steps
    /// become up and down arrow keys, in application form under DECCKM.
    CursorKeys { application: bool },
    /// The viewport scrolls through the scrollback.
    Viewport,
}

/// Whether pasting `text` cannot run commands on its own, such as text without newlines or
/// bracketed-paste terminators; applications confirm unsafe pastes.
#[must_use]
pub fn paste_is_safe(text: &str) -> bool {
    libghostty_vt::paste::is_safe(text)
}

/// The cells `character` occupies when printed alone: 0, 1, or 2.
#[must_use]
pub fn codepoint_width(character: char) -> u8 {
    libghostty_vt::unicode::codepoint_width(character)
}
