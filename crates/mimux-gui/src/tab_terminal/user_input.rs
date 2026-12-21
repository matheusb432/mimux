//! What the person at the window does to a tab's terminal, and how the terminal thread answers
//! it against the engine, after the input handling of Ghostty 1.4.0's `src/Surface.zig`: keys
//! and pastes become program input, the pointer either reports to a program that tracks the
//! mouse or selects text, the wheel reports, moves cursor keys, or scrolls the viewport, a
//! horizontal scroll reports to a program that tracks the mouse, and key bindings write, copy,
//! select, scroll, or reset. A paste reaches the program as text even when it enabled Kitty
//! paste events (mode 5522), for the reasons `docs/agents/gui.md` gives.
//!
//! [`InputSettings`] carries the configured `copy-on-select`, `click-repeat-interval`,
//! `mouse-scroll-multiplier`, `clipboard-paste-protection`, and `mouse-shift-capture`. Ghostty's
//! defaults stand in for the rest: typing clears the selection and scrolls to the bottom.

use std::time::{Duration, Instant};

use mimux_models::ghostty::config::{
    CopyOnSelect, GhosttyConfig, MouseScrollMultiplier, MouseShiftCapture,
};
use mimux_terminal_engine::{
    ClipboardDestination, ClipboardWrite, EngineError, FocusChange, Key, KeyAction, KeyInput,
    Modifiers, MouseAction, MouseButton, MouseInput, SelectionAutoscroll, SelectionDrag,
    SelectionPress, SelectionShape, SurfacePoint, TerminalEngine, WheelTarget,
};
use mimux_wire::terminal::TerminalData;

use super::{
    ClipboardRequest, PasteRisk, TabTerminalEvent,
    link_click::{ControlClickOwner, is_control_only, read_link_click},
};

/// How often a selection dragged past the surface's edge scrolls one row, as Ghostty's
/// `selection_scroll_ms` in `src/termio/Thread.zig`.
pub(super) const SELECTION_AUTOSCROLL_INTERVAL: Duration = Duration::from_millis(15);
const BRACKETED_PASTE_END: &str = "\x1b[201~";
/// The most rows or columns one scroll moves, a grid's largest extent, so a runaway delta cannot
/// queue reports or arrows without end.
const SCROLL_CELLS_MAX: u16 = u16::MAX;
/// What a program without bracketed paste reads as Enter, as Ghostty's `isSafe` counts them.
const LINE_BREAKS: [char; 2] = ['\r', '\n'];
/// Where Ghostty reports a pointer that left the surface.
const POINTER_OUTSIDE: SurfacePoint = SurfacePoint { x: -1.0, y: -1.0 };
/// Buttons in Ghostty's order, which picks the first held one for motion reports.
const TRACKED_BUTTONS: [MouseButton; 5] = [
    MouseButton::Left,
    MouseButton::Right,
    MouseButton::Middle,
    MouseButton::Back,
    MouseButton::Forward,
];

/// Something the person at the window did to a tab's terminal, or asked of it.
#[derive(Clone, Debug, PartialEq)]
pub enum UserInput {
    Key(KeyInput),
    /// Text an input method committed outside a key press, such as a finished composition.
    Text(String),
    Pointer(PointerInput),
    Scroll(ScrollInput),
    Focus(FocusChange),
    /// Text to paste; `confirmed` once the person agreed to a paste that could run commands.
    Paste {
        text: String,
        confirmed: bool,
    },
    /// Bytes for the program exactly as given.
    Bytes(TerminalData),
    /// A key binding's actions on this terminal.
    Binding(BindingInput),
    ClearSelection,
}

/// A key binding's terminal actions, applied in order.
#[derive(Clone, Debug, PartialEq)]
pub struct BindingInput {
    pub actions: Vec<BindingAction>,
    /// Keys the program receives only when no action performs, for a `performable:` binding;
    /// empty when the binding consumes its key regardless. The last is the bound key, whose
    /// releases are swallowed once an action performed.
    pub unperformed_keys: Vec<KeyInput>,
}

/// A key binding action a tab terminal performs.
#[derive(Clone, Debug, PartialEq)]
pub enum BindingAction {
    /// Bytes for the program, such as a `text:` or `csi:` binding writes; returns the view to the
    /// bottom.
    Write(Vec<u8>),
    /// Copies the selected text; performs only with a selection.
    CopySelection(ClipboardDestination),
    /// Selects every cell with content, copied as `copy-on-select` asks.
    SelectAll,
    ScrollViewport(ViewportScroll),
    /// Resets the terminal as a full reset (RIS) does.
    Reset,
}

/// The parts of a key event Ghostty compares to tell the releases of a bound key apart
/// (`KeyEvent.bindingHash`): the key, its unshifted character, and Shift, Control, Alt, and Super.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KeyIdentity {
    key: Key,
    modifiers: Modifiers,
    unshifted: Option<char>,
}

impl KeyIdentity {
    pub(crate) fn from_key_input(input: &KeyInput) -> Self {
        Self {
            key: input.key,
            modifiers: input.modifiers
                & (Modifiers::SHIFT | Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER),
            unshifted: input.unshifted,
        }
    }
}

/// The configured input behavior of a tab terminal, which can change while it runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputSettings {
    pub copy_on_select: CopyOnSelect,
    /// The longest gap between the clicks of a double or triple click.
    pub click_repeat_interval: Duration,
    pub scroll_multiplier: MouseScrollMultiplier,
    /// Whether pastes that could run commands wait for confirmation.
    pub paste_protection: bool,
    pub shift_capture: MouseShiftCapture,
}

impl InputSettings {
    #[must_use]
    pub const fn from_config(config: &GhosttyConfig) -> Self {
        Self {
            copy_on_select: config.copy_on_select,
            click_repeat_interval: config.click_repeat_interval,
            scroll_multiplier: config.mouse_scroll_multiplier,
            paste_protection: config.clipboard_paste_protection,
            shift_capture: config.mouse_shift_capture,
        }
    }
}

impl Default for InputSettings {
    fn default() -> Self {
        Self::from_config(&GhosttyConfig::default())
    }
}

/// A pointer button or motion on the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerInput {
    pub action: PointerAction,
    pub modifiers: Modifiers,
    /// In physical surface pixels including padding; `None` once the pointer left the surface.
    pub position: Option<SurfacePoint>,
    pub time: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PointerAction {
    Press(MouseButton),
    Release(MouseButton),
    Motion,
}

/// A wheel or touchpad scroll along one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollInput {
    pub axis: ScrollAxis,
    pub distance: ScrollDistance,
    pub modifiers: Modifiers,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollAxis {
    Vertical,
    Horizontal,
}

/// How far a scroll moves, in its device's unit; positive values move up, toward older output,
/// or left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollDistance {
    /// Wheel notches; a high-resolution wheel reports fractions of one.
    Notches(f64),
    /// Physical pixels, as a touchpad reports them.
    Pixels(f64),
}

/// A viewport movement that is not a wheel turn, such as from a key binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewportScroll {
    Top,
    Bottom,
    /// Rows to scroll; negative values move toward older output.
    Rows(isize),
    /// Screens to scroll; negative values move toward older output.
    Pages(isize),
}

/// What applying input produced besides the engine changes the next frame shows.
#[derive(Debug, Default)]
pub(super) struct InputEffects {
    /// Bytes for the program, in order.
    pub(super) program: Vec<u8>,
    pub(super) events: Vec<TabTerminalEvent>,
    /// Whether a binding asked to reset the terminal after these bytes.
    pub(super) reset: bool,
}

/// The pointer, scroll, and key state one tab's input needs between events.
#[derive(Debug, Default)]
pub(super) struct SurfaceInput {
    settings: InputSettings,
    buttons_held: [bool; TRACKED_BUTTONS.len()],
    modifiers: Modifiers,
    /// The last pointer position inside the surface, which wheel reports and autoscroll use.
    pointer: Option<SurfacePoint>,
    left_pressed_at: Option<Instant>,
    /// Vertical scroll that has not added up to a row yet.
    scroll_remainder_rows: f64,
    /// Horizontal scroll that has not added up to a column yet.
    scroll_remainder_columns: f64,
    /// The last key that produced a press, with its modifiers, to release when focus leaves.
    pressed_key: Option<KeyInput>,
    /// A key whose press a `performable:` binding consumed here, so its releases are swallowed.
    consumed_release: Option<KeyIdentity>,
    autoscroll: SelectionAutoscroll,
    control_click: ControlClickOwner,
    /// A left press the window kept for a link, whose release it keeps too.
    link_pressed: bool,
}

impl SurfaceInput {
    pub(super) const fn set_settings(&mut self, settings: InputSettings) {
        self.settings = settings;
    }

    pub(super) const fn set_control_click(&mut self, owner: ControlClickOwner) {
        self.control_click = owner;
    }

    pub(super) fn apply(
        &mut self,
        engine: &mut TerminalEngine,
        input: UserInput,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        match input {
            UserInput::Key(key) => self.key(engine, &key, effects),
            UserInput::Text(text) => {
                let key = KeyInput {
                    text: Some(text),
                    ..KeyInput::press(Key::Unidentified)
                };
                self.key(engine, &key, effects)
            }
            UserInput::Pointer(pointer) => self.pointer(engine, pointer, effects),
            UserInput::Scroll(scroll) => self.scroll(engine, scroll, effects),
            UserInput::Focus(change) => self.focus(engine, change, effects),
            UserInput::Paste { text, confirmed } => {
                let confirmed = confirmed || !self.settings.paste_protection;
                paste(engine, text, confirmed, effects)
            }
            UserInput::Bytes(data) => {
                effects.program.extend_from_slice(data.as_bytes());
                Ok(())
            }
            UserInput::Binding(binding) => self.binding(engine, binding, effects),
            UserInput::ClearSelection => engine.clear_selection(),
        }
    }

    /// Performs a binding's actions; a `performable:` binding whose actions all fail to
    /// perform sends its keys instead.
    fn binding(
        &mut self,
        engine: &mut TerminalEngine,
        binding: BindingInput,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        let mut performed = false;
        for action in binding.actions {
            performed |= self.perform(engine, action, effects)?;
        }
        if binding.unperformed_keys.is_empty() {
            return Ok(());
        }
        if performed {
            self.consumed_release = binding
                .unperformed_keys
                .last()
                .map(KeyIdentity::from_key_input);
            return Ok(());
        }
        self.consumed_release = None;
        for key in &binding.unperformed_keys {
            self.key(engine, key, effects)?;
        }
        Ok(())
    }

    /// Returns whether the action performed, as Ghostty's `performBindingAction` reports it.
    fn perform(
        &self,
        engine: &mut TerminalEngine,
        action: BindingAction,
        effects: &mut InputEffects,
    ) -> Result<bool, EngineError> {
        match action {
            BindingAction::Write(bytes) => {
                effects.program.extend_from_slice(&bytes);
                engine.scroll_viewport_to_bottom();
            }
            BindingAction::CopySelection(destination) => {
                return copy_selection(engine, destination, effects);
            }
            BindingAction::SelectAll => {
                if engine.select_all()? {
                    self.copy_on_select(engine, effects)?;
                }
            }
            BindingAction::ScrollViewport(scroll) => scroll_viewport(engine, scroll),
            BindingAction::Reset => effects.reset = true,
        }
        Ok(true)
    }

    /// Copies a new selection where `copy-on-select` asks.
    fn copy_on_select(
        &self,
        engine: &TerminalEngine,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        match self.settings.copy_on_select {
            CopyOnSelect::Disabled => {}
            CopyOnSelect::Primary => {
                copy_selection(engine, ClipboardDestination::Primary, effects)?;
            }
            CopyOnSelect::Clipboard => {
                copy_selection(engine, ClipboardDestination::Standard, effects)?;
            }
            CopyOnSelect::Both => {
                copy_selection(engine, ClipboardDestination::Standard, effects)?;
                copy_selection(engine, ClipboardDestination::Primary, effects)?;
            }
        }
        Ok(())
    }

    /// Whether a selection drag past the surface's edge wants [`Self::autoscroll_tick`] every
    /// [`SELECTION_AUTOSCROLL_INTERVAL`].
    pub(super) fn autoscrolling(&self) -> bool {
        self.autoscroll != SelectionAutoscroll::None
    }

    /// Scrolls a selection drag one row past the surface's edge.
    pub(super) fn autoscroll_tick(
        &mut self,
        engine: &mut TerminalEngine,
    ) -> Result<(), EngineError> {
        let drag = SelectionDrag {
            position: self.pointer.unwrap_or(POINTER_OUTSIDE),
            shape: selection_shape(self.modifiers),
        };
        self.autoscroll = engine.autoscroll_selection(&drag)?.unwrap_or_default();
        Ok(())
    }

    fn key(
        &mut self,
        engine: &mut TerminalEngine,
        key: &KeyInput,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        if key.action == KeyAction::Release
            && self.consumed_release == Some(KeyIdentity::from_key_input(key))
        {
            return Ok(());
        }
        self.track_pressed_key(key);
        let bytes = engine.encode_key(key)?;
        if bytes.is_empty() {
            return Ok(());
        }
        effects.program.extend_from_slice(&bytes);
        if !key.key.is_modifier() {
            engine.clear_selection()?;
            engine.scroll_viewport_to_bottom();
        }
        Ok(())
    }

    /// Remembers the key a release must follow when focus leaves, as Ghostty's `pressed_key`.
    fn track_pressed_key(&mut self, key: &KeyInput) {
        let mut pressed = KeyInput {
            key: key.key,
            action: key.action,
            modifiers: key.modifiers,
            consumed_modifiers: key.consumed_modifiers,
            text: None,
            unshifted: key.unshifted,
            composing: key.composing,
        };
        if key.action == KeyAction::Release {
            let Some(previous) = &self.pressed_key else {
                self.pressed_key = None;
                return;
            };
            if previous.key == pressed.key {
                pressed.key = Key::Unidentified;
            }
        }
        self.pressed_key =
            (pressed.key != Key::Unidentified || !pressed.modifiers.is_empty()).then_some(pressed);
    }

    /// Releases the last pressed key and each held modifier on both sides, so a program
    /// receiving key releases does not see keys stuck down after focus leaves.
    fn release_pressed_key(
        &mut self,
        engine: &mut TerminalEngine,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        let Some(mut released) = self.pressed_key.take() else {
            return Ok(());
        };
        released.action = KeyAction::Release;
        let original = released.key;
        if original != Key::Unidentified {
            effects
                .program
                .extend_from_slice(&engine.encode_key(&released)?);
        }
        let sides = [
            (Modifiers::SHIFT, [Key::ShiftRight, Key::ShiftLeft]),
            (Modifiers::CONTROL, [Key::ControlRight, Key::ControlLeft]),
            (Modifiers::ALT, [Key::AltRight, Key::AltLeft]),
            (Modifiers::SUPER, [Key::MetaRight, Key::MetaLeft]),
        ];
        for (modifier, keys) in sides {
            if !released.modifiers.contains(modifier) {
                continue;
            }
            released.modifiers.remove(modifier);
            for key in keys.into_iter().filter(|key| *key != original) {
                released.key = key;
                effects
                    .program
                    .extend_from_slice(&engine.encode_key(&released)?);
            }
        }
        Ok(())
    }

    fn focus(
        &mut self,
        engine: &mut TerminalEngine,
        change: FocusChange,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        if change == FocusChange::Lost {
            self.release_pressed_key(engine, effects)?;
        }
        effects
            .program
            .extend_from_slice(&engine.encode_focus(change)?);
        Ok(())
    }

    fn pointer(
        &mut self,
        engine: &mut TerminalEngine,
        pointer: PointerInput,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        self.modifiers = pointer.modifiers;
        if pointer.position.is_some() {
            self.pointer = pointer.position;
        }
        let position = pointer.position.unwrap_or(POINTER_OUTSIDE);
        match pointer.action {
            PointerAction::Motion => self.motion(engine, position, effects),
            PointerAction::Press(button) => {
                self.button(engine, button, true, position, pointer.time, effects)
            }
            PointerAction::Release(button) => {
                self.button(engine, button, false, position, pointer.time, effects)
            }
        }
    }

    fn button(
        &mut self,
        engine: &mut TerminalEngine,
        button: MouseButton,
        pressed: bool,
        position: SurfacePoint,
        time: Instant,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        if button == MouseButton::Left && self.link_click(engine, pressed, position, effects)? {
            return Ok(());
        }
        if let Some(index) = TRACKED_BUTTONS
            .iter()
            .position(|tracked| *tracked == button)
        {
            self.buttons_held[index] = pressed;
        }
        let shift_selects = self.shift_selects(engine)?;
        if button == MouseButton::Left
            && pressed
            && shift_selects
            && self.extends_selection(engine, time)?
        {
            return self.motion(engine, position, effects);
        }
        if button == MouseButton::Left && !pressed {
            engine.release_selection(Some(position))?;
            self.autoscroll = SelectionAutoscroll::None;
            self.copy_on_select(engine, effects)?;
        }
        if engine.mouse_tracking()? && !shift_selects {
            engine.clear_selection()?;
            engine.cancel_selection_gesture();
            let action = if pressed {
                MouseAction::Press
            } else {
                MouseAction::Release
            };
            let report = engine.encode_mouse(&MouseInput {
                action,
                button: Some(button),
                modifiers: self.modifiers,
                position,
            })?;
            effects.program.extend_from_slice(&report);
            return Ok(());
        }
        if !pressed {
            return Ok(());
        }
        match button {
            MouseButton::Left => {
                self.left_pressed_at = Some(time);
                engine.press_selection(&SelectionPress {
                    position,
                    time,
                    repeat_interval: self.settings.click_repeat_interval,
                    triple_click_selects_output: self
                        .modifiers
                        .intersects(Modifiers::CONTROL | Modifiers::SUPER),
                })?;
            }
            MouseButton::Middle => {
                let paste = ClipboardRequest::Paste(ClipboardDestination::Primary);
                effects.events.push(TabTerminalEvent::Clipboard(paste));
            }
            _ => {}
        }
        Ok(())
    }

    /// Keeps a plain Ctrl+click's left press and release from the program and the selection when
    /// the window answers Ctrl+clicks, and asks to open the link under the release, as tmux's
    /// `C-MouseUp1Pane` binding does; returns whether it kept the button.
    fn link_click(
        &mut self,
        engine: &TerminalEngine,
        pressed: bool,
        position: SurfacePoint,
        effects: &mut InputEffects,
    ) -> Result<bool, EngineError> {
        if pressed {
            self.link_pressed =
                self.control_click == ControlClickOwner::Window && is_control_only(self.modifiers);
            return Ok(self.link_pressed);
        }
        if !std::mem::take(&mut self.link_pressed) {
            return Ok(false);
        }
        if is_control_only(self.modifiers) {
            let click = read_link_click(engine, position)?;
            effects.events.push(TabTerminalEvent::OpenLink(click));
        }
        Ok(true)
    }

    fn held(&self, button: MouseButton) -> bool {
        TRACKED_BUTTONS
            .iter()
            .zip(self.buttons_held)
            .any(|(tracked, held)| *tracked == button && held)
    }

    /// Whether Shift is held and selects text instead of reaching a program that tracks the mouse.
    fn shift_selects(&self, engine: &TerminalEngine) -> Result<bool, EngineError> {
        Ok(self.modifiers.contains(Modifiers::SHIFT)
            && !self
                .settings
                .shift_capture
                .captures(engine.mouse_shift_capture_requested()?))
    }

    /// Whether a Shift press continues the selection of an earlier click instead of starting a
    /// new one; a press soon after the last could still become a double click.
    fn extends_selection(
        &self,
        engine: &TerminalEngine,
        time: Instant,
    ) -> Result<bool, EngineError> {
        let interval = self.settings.click_repeat_interval;
        let settled = self
            .left_pressed_at
            .is_some_and(|pressed| time.saturating_duration_since(pressed) > interval);
        Ok(settled && engine.selection_click_count()? > 0 && engine.has_selection()?)
    }

    fn motion(
        &mut self,
        engine: &mut TerminalEngine,
        position: SurfacePoint,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        let any_held = self.buttons_held.iter().any(|held| *held);
        // Shift selects over a program that tracks the mouse while a button is held.
        let shift_selects = any_held && self.shift_selects(engine)?;
        if engine.mouse_tracking()? && !shift_selects {
            let button = TRACKED_BUTTONS
                .iter()
                .zip(self.buttons_held)
                .find_map(|(button, held)| held.then_some(*button));
            let report = engine.encode_mouse(&MouseInput {
                action: MouseAction::Motion,
                button,
                modifiers: self.modifiers,
                position,
            })?;
            effects.program.extend_from_slice(&report);
            return Ok(());
        }
        if !self.held(MouseButton::Left) {
            return Ok(());
        }
        let drag = SelectionDrag {
            position,
            shape: selection_shape(self.modifiers),
        };
        if let Some(autoscroll) = engine.drag_selection(&drag)? {
            self.autoscroll = autoscroll;
        }
        Ok(())
    }

    fn scroll(
        &mut self,
        engine: &mut TerminalEngine,
        scroll: ScrollInput,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        self.modifiers = scroll.modifiers;
        match scroll.axis {
            ScrollAxis::Vertical => self.scroll_vertical(engine, scroll.distance, effects),
            ScrollAxis::Horizontal => self.scroll_horizontal(engine, scroll.distance, effects),
        }
    }

    fn scroll_vertical(
        &mut self,
        engine: &mut TerminalEngine,
        distance: ScrollDistance,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        let cell_height = f64::from(engine.layout().cell.height());
        let multiplier = self.settings.scroll_multiplier;
        let Some(rows) = scroll_rows(
            &mut self.scroll_remainder_rows,
            distance,
            cell_height,
            multiplier,
        ) else {
            return Ok(());
        };
        let up = rows > 0;
        let steps = rows.unsigned_abs();
        match engine.wheel_target()? {
            WheelTarget::Program => {
                engine.clear_selection()?;
                let button = if up {
                    MouseButton::WheelUp
                } else {
                    MouseButton::WheelDown
                };
                self.report_wheel(engine, button, steps, effects)?;
            }
            WheelTarget::CursorKeys { application } => {
                engine.clear_selection()?;
                let sequence: &[u8] = match (application, up) {
                    (true, true) => b"\x1bOA",
                    (true, false) => b"\x1bOB",
                    (false, true) => b"\x1b[A",
                    (false, false) => b"\x1b[B",
                };
                for _ in 0..steps {
                    effects.program.extend_from_slice(sequence);
                }
            }
            WheelTarget::Viewport => engine.scroll_viewport_by(-rows),
        }
        Ok(())
    }

    /// Reports a horizontal scroll to a program that tracks the mouse; like Ghostty, neither the
    /// alternate screen's cursor keys nor the viewport take one.
    fn scroll_horizontal(
        &mut self,
        engine: &mut TerminalEngine,
        distance: ScrollDistance,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        let cell_width = f64::from(engine.layout().cell.width());
        let Some(columns) =
            scroll_columns(&mut self.scroll_remainder_columns, distance, cell_width)
        else {
            return Ok(());
        };
        if !matches!(engine.wheel_target()?, WheelTarget::Program) {
            return Ok(());
        }
        engine.clear_selection()?;
        let button = if columns > 0 {
            MouseButton::WheelLeft
        } else {
            MouseButton::WheelRight
        };
        self.report_wheel(engine, button, columns.unsigned_abs(), effects)
    }

    /// Reports `steps` presses of a wheel `button` at the pointer.
    fn report_wheel(
        &self,
        engine: &mut TerminalEngine,
        button: MouseButton,
        steps: usize,
        effects: &mut InputEffects,
    ) -> Result<(), EngineError> {
        let input = MouseInput {
            action: MouseAction::Press,
            button: Some(button),
            modifiers: self.modifiers,
            position: self.pointer.unwrap_or(POINTER_OUTSIDE),
        };
        for _ in 0..steps {
            effects
                .program
                .extend_from_slice(&engine.encode_mouse(&input)?);
        }
        Ok(())
    }
}

/// Rows a scroll moves, positive toward older output, after Ghostty's Linux `scrollCallback`: a
/// notch, or its fraction, moves the multiplier's rows, or that fraction of them, and anything
/// short of a row waits in `remainder` for the next scroll.
fn scroll_rows(
    remainder: &mut f64,
    distance: ScrollDistance,
    cell_height: f64,
    multiplier: MouseScrollMultiplier,
) -> Option<isize> {
    let pixels = match distance {
        ScrollDistance::Notches(notches) => notches * cell_height * multiplier.discrete.value(),
        ScrollDistance::Pixels(pixels) => pixels * multiplier.precision.value(),
    };
    whole_cells(remainder, distance, pixels, cell_height)
}

/// Columns a horizontal scroll moves, positive toward the left: a notch, or its fraction, moves
/// one column, or that fraction of one, and a touchpad a column per cell width it travels, as
/// Ghostty's `scrollCallback` counts a precision horizontal scroll; anything short of a column
/// waits in `remainder` for the next scroll.
fn scroll_columns(remainder: &mut f64, distance: ScrollDistance, cell_width: f64) -> Option<isize> {
    let pixels = match distance {
        ScrollDistance::Notches(notches) => notches * cell_width,
        ScrollDistance::Pixels(pixels) => pixels,
    };
    whole_cells(remainder, distance, pixels, cell_width)
}

/// The whole cells `pixels` and `remainder` add up to, keeping what is left in `remainder`.
fn whole_cells(
    remainder: &mut f64,
    distance: ScrollDistance,
    pixels: f64,
    cell_size: f64,
) -> Option<isize> {
    if pixels == 0.0 || !pixels.is_finite() {
        return None;
    }
    let pending = *remainder + pixels;
    if pending.abs() < cell_size {
        *remainder = pending;
        return None;
    }
    let cells = (pending / cell_size).trunc();
    *remainder = match distance {
        // A notch's fractions add up to exactly its cells.
        ScrollDistance::Notches(_) => pending - cells * cell_size,
        // Ghostty keeps `pending - (pending / cell_size) * cell_size`, dropping the fraction of a
        // cell once a touchpad scroll moves.
        ScrollDistance::Pixels(_) => 0.0,
    };
    let cells_max = f64::from(SCROLL_CELLS_MAX);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the cells are whole and clamped to SCROLL_CELLS_MAX"
    )]
    Some(cells.clamp(-cells_max, cells_max) as isize)
}

/// Ghostty selects a rectangle while Control or Super and Alt are held.
fn selection_shape(modifiers: Modifiers) -> SelectionShape {
    if modifiers.contains(Modifiers::ALT)
        && modifiers.intersects(Modifiers::CONTROL | Modifiers::SUPER)
    {
        SelectionShape::Rectangle
    } else {
        SelectionShape::Linear
    }
}

/// Copies the selected text to `destination`; returns whether there was a selection.
fn copy_selection(
    engine: &TerminalEngine,
    destination: ClipboardDestination,
    effects: &mut InputEffects,
) -> Result<bool, EngineError> {
    let Some(text) = engine.selection_text()? else {
        return Ok(false);
    };
    effects
        .events
        .push(TabTerminalEvent::Clipboard(ClipboardRequest::Write(
            ClipboardWrite {
                destination,
                text: Some(text),
            },
        )));
    Ok(true)
}

/// Pastes `text` unless it holds a [`PasteRisk`] and is not `confirmed`. A line break the program
/// would read as Enter outranks the bracketed paste terminator, as the danger the user is told of.
fn paste(
    engine: &mut TerminalEngine,
    text: String,
    confirmed: bool,
    effects: &mut InputEffects,
) -> Result<(), EngineError> {
    if text.is_empty() {
        return Ok(());
    }
    let risk = if !engine.bracketed_paste()? && text.contains(LINE_BREAKS) {
        Some(PasteRisk::LineBreak)
    } else if text.contains(BRACKETED_PASTE_END) {
        Some(PasteRisk::BracketedPasteEnd)
    } else {
        None
    };
    if let Some(risk) = risk.filter(|_| !confirmed) {
        effects.events.push(TabTerminalEvent::Clipboard(
            ClipboardRequest::ConfirmPaste { text, risk },
        ));
        return Ok(());
    }
    engine.scroll_viewport_to_bottom();
    effects
        .program
        .extend_from_slice(&engine.encode_paste(&text)?);
    Ok(())
}

fn scroll_viewport(engine: &mut TerminalEngine, scroll: ViewportScroll) {
    match scroll {
        ViewportScroll::Top => engine.scroll_viewport_to_row(0),
        ViewportScroll::Bottom => engine.scroll_viewport_to_bottom(),
        ViewportScroll::Rows(rows) => engine.scroll_viewport_by(rows),
        ViewportScroll::Pages(pages) => {
            let rows = isize::try_from(engine.layout().grid.rows()).unwrap_or(isize::MAX);
            engine.scroll_viewport_by(pages.saturating_mul(rows));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::{NonZeroU16, NonZeroU32};

    use mimux_models::{
        ghostty::config::{CLICK_REPEAT_INTERVAL_DEFAULT, ScrollMultiplier},
        terminal::LinkClick,
    };
    use mimux_terminal_engine::{
        CellPixelSize, EngineOptions, GridSize, Padding, RenderFrame, SurfaceLayout,
    };

    use super::*;

    const CLICK_REPEAT_INTERVAL: Duration = CLICK_REPEAT_INTERVAL_DEFAULT;
    const CELL_WIDTH_PX: f32 = 10.0;
    const CELL_HEIGHT_PX: f32 = 20.0;
    const NO_EVENTS: [TabTerminalEvent; 0] = [];

    /// The invented tmux client from the engine's input tests: `mouse on` with SGR reports,
    /// focus events, and bracketed paste on the alternate screen.
    const TMUX_MOUSE_MODE: &[u8] =
        b"\x1b[?1049h\x1b[?1006h\x1b[?1000h\x1b[?1002h\x1b[?1004h\x1b[?2004h\x1b[H\x1b[2Jshell $ ";
    /// The invented agent TUI: kitty keyboard flags for disambiguation and event types, bracketed
    /// paste, and focus events, drawn inline on the primary screen.
    const AGENT_TUI: &[u8] = b"\x1b[>3u\x1b[?2004h\x1b[?1004h> ";

    struct Surface {
        engine: TerminalEngine,
        input: SurfaceInput,
        now: Instant,
    }

    impl Surface {
        fn new(columns: u16, rows: u16) -> Self {
            let engine = TerminalEngine::new(EngineOptions {
                layout: SurfaceLayout {
                    grid: GridSize::new(
                        NonZeroU16::new(columns).unwrap(),
                        NonZeroU16::new(rows).unwrap(),
                    ),
                    cell: CellPixelSize::new(
                        NonZeroU32::new(10).unwrap(),
                        NonZeroU32::new(20).unwrap(),
                    ),
                    padding: Padding::default(),
                },
                scrollback_bytes_max: 1_000_000,
            })
            .unwrap();
            Self {
                engine,
                input: SurfaceInput::default(),
                now: Instant::now(),
            }
        }

        fn apply(&mut self, input: UserInput) -> InputEffects {
            let mut effects = InputEffects::default();
            self.input
                .apply(&mut self.engine, input, &mut effects)
                .unwrap();
            effects
        }

        fn pointer(
            &mut self,
            action: PointerAction,
            cell: (u16, u16),
            modifiers: Modifiers,
        ) -> InputEffects {
            self.now += Duration::from_millis(1);
            self.apply(UserInput::Pointer(PointerInput {
                action,
                modifiers,
                position: Some(center(cell)),
                time: self.now,
            }))
        }

        /// A press and release in the same cell, after the repeat interval of any earlier one.
        fn click(&mut self, cell: (u16, u16), button: MouseButton) -> InputEffects {
            self.now += CLICK_REPEAT_INTERVAL * 2;
            let mut effects = self.pointer(PointerAction::Press(button), cell, Modifiers::empty());
            let released = self.pointer(PointerAction::Release(button), cell, Modifiers::empty());
            effects.program.extend(released.program);
            effects.events.extend(released.events);
            effects
        }

        fn wheel(&mut self, distance: ScrollDistance) -> InputEffects {
            self.scroll(ScrollAxis::Vertical, distance)
        }

        fn scroll(&mut self, axis: ScrollAxis, distance: ScrollDistance) -> InputEffects {
            self.apply(UserInput::Scroll(ScrollInput {
                axis,
                distance,
                modifiers: Modifiers::empty(),
            }))
        }

        fn selected_text(&self) -> Option<String> {
            self.engine.selection_text().unwrap()
        }
    }

    fn center((column, row): (u16, u16)) -> SurfacePoint {
        SurfacePoint {
            x: (f32::from(column) + 0.5) * CELL_WIDTH_PX,
            y: (f32::from(row) + 0.5) * CELL_HEIGHT_PX,
        }
    }

    fn primary_write(text: &str) -> TabTerminalEvent {
        TabTerminalEvent::Clipboard(ClipboardRequest::Write(ClipboardWrite {
            destination: ClipboardDestination::Primary,
            text: Some(text.to_owned()),
        }))
    }

    #[test]
    fn tmux_mouse_mode_gets_reports_until_shift_selects_over_it() {
        let mut surface = Surface::new(40, 6);
        surface.engine.feed(TMUX_MOUSE_MODE);
        let left = MouseButton::Left;

        let pressed = surface.pointer(PointerAction::Press(left), (2, 1), Modifiers::empty());
        assert_eq!(pressed.program, b"\x1b[<0;3;2M");
        let dragged = surface.pointer(PointerAction::Motion, (5, 1), Modifiers::empty());
        assert_eq!(dragged.program, b"\x1b[<32;6;2M");
        let released = surface.pointer(PointerAction::Release(left), (5, 1), Modifiers::empty());
        assert_eq!(released.program, b"\x1b[<0;6;2m");
        assert_eq!(released.events, NO_EVENTS);
        assert_eq!(
            surface.wheel(ScrollDistance::Notches(1.0)).program,
            b"\x1b[<64;6;2M".repeat(3)
        );

        // Shift selects the pane's text instead and copies it once released.
        surface.now += CLICK_REPEAT_INTERVAL * 2;
        let shift = Modifiers::SHIFT;
        assert_eq!(
            surface
                .pointer(PointerAction::Press(left), (0, 0), shift)
                .program,
            b""
        );
        surface.pointer(PointerAction::Motion, (5, 0), shift);
        let copied = surface.pointer(PointerAction::Release(left), (5, 0), shift);
        assert_eq!(copied.program, b"");
        assert_eq!(copied.events, [primary_write("shell")]);
        // The next click without Shift goes back to tmux and clears the selection.
        assert_eq!(
            surface.click((1, 1), left).program,
            b"\x1b[<0;2;2M\x1b[<0;2;2m"
        );
        assert_eq!(surface.selected_text(), None);
    }

    #[test]
    fn ctrl_clicks_open_links_only_where_the_window_answers_them() {
        let mut surface = Surface::new(40, 6);
        surface.engine.feed(TMUX_MOUSE_MODE);
        surface
            .engine
            .feed(b"\x1b]8;;https://example.com/a\x1b\\docs\x1b]8;;\x1b\\ src/lib.rs");
        let left = MouseButton::Left;
        let control = Modifiers::CONTROL;

        // tmux opens links itself, so its Ctrl+clicks reach it; SGR reports add 16 for Control.
        let pressed = surface.pointer(PointerAction::Press(left), (9, 0), control);
        assert_eq!(pressed.program, b"\x1b[<16;10;1M");
        let released = surface.pointer(PointerAction::Release(left), (9, 0), control);
        assert_eq!(released.program, b"\x1b[<16;10;1m");
        assert_eq!(released.events, NO_EVENTS);

        surface.input.set_control_click(ControlClickOwner::Window);
        let pressed = surface.pointer(PointerAction::Press(left), (15, 0), control);
        assert_eq!((pressed.program, pressed.events), (Vec::new(), Vec::new()));
        let released = surface.pointer(PointerAction::Release(left), (15, 0), control);
        assert_eq!(released.program, b"");
        assert_eq!(
            released.events,
            [TabTerminalEvent::OpenLink(LinkClick {
                hyperlink: None,
                line: "shell $ docs src/lib.rs".to_owned(),
                column: 15,
            })]
        );
        // A quick second click opens again, as tmux's mouse-up binding fires for double clicks.
        surface.pointer(PointerAction::Press(left), (9, 0), control);
        let again = surface.pointer(PointerAction::Release(left), (9, 0), control);
        assert_eq!(
            again.events,
            [TabTerminalEvent::OpenLink(LinkClick {
                hyperlink: Some("https://example.com/a".to_owned()),
                line: "shell $ docs src/lib.rs".to_owned(),
                column: 9,
            })]
        );

        // Releasing Ctrl first opens nothing, and the program sees neither half of the click.
        surface.pointer(PointerAction::Press(left), (9, 0), control);
        let released = surface.pointer(PointerAction::Release(left), (9, 0), Modifiers::empty());
        assert_eq!(
            (released.program, released.events),
            (Vec::new(), Vec::new())
        );
        // Other modifiers keep their meaning.
        let control_shift = Modifiers::CONTROL | Modifiers::SHIFT;
        surface.now += CLICK_REPEAT_INTERVAL * 2;
        let pressed = surface.pointer(PointerAction::Press(left), (2, 0), control_shift);
        assert_eq!(pressed.program, b"");
        let released = surface.pointer(PointerAction::Release(left), (2, 0), control_shift);
        assert!(
            !released
                .events
                .iter()
                .any(|event| matches!(event, TabTerminalEvent::OpenLink(_)))
        );
        assert_eq!(
            surface.click((1, 1), left).program,
            b"\x1b[<0;2;2M\x1b[<0;2;2m"
        );
    }

    #[test]
    fn shift_clicks_reach_tmux_while_shift_capture_allows_them() {
        let mut surface = Surface::new(40, 6);
        surface.engine.feed(TMUX_MOUSE_MODE);
        surface.input.set_settings(InputSettings {
            shift_capture: MouseShiftCapture::Enabled,
            ..InputSettings::default()
        });
        let left = MouseButton::Left;
        // SGR reports add 4 for Shift and 16 for Control to the button.
        let control_shift = Modifiers::CONTROL | Modifiers::SHIFT;
        let pressed = surface.pointer(PointerAction::Press(left), (2, 1), control_shift);
        assert_eq!(pressed.program, b"\x1b[<20;3;2M");
        let released = surface.pointer(PointerAction::Release(left), (2, 1), control_shift);
        assert_eq!(released.program, b"\x1b[<20;3;2m");

        // A program that declines Shift through XTSHIFTESCAPE gets selection back, unless the
        // setting is `always`.
        surface.engine.feed(b"\x1b[>0s");
        surface.now += CLICK_REPEAT_INTERVAL * 2;
        let shift = Modifiers::SHIFT;
        let declined = surface.pointer(PointerAction::Press(left), (2, 1), shift);
        assert_eq!(declined.program, b"");
        surface.pointer(PointerAction::Release(left), (2, 1), shift);
        surface.input.set_settings(InputSettings {
            shift_capture: MouseShiftCapture::Always,
            ..InputSettings::default()
        });
        surface.now += CLICK_REPEAT_INTERVAL * 2;
        let forced = surface.pointer(PointerAction::Press(left), (2, 1), shift);
        assert_eq!(forced.program, b"\x1b[<4;3;2M");
    }

    #[test]
    fn clicks_select_text_and_copy_it_to_the_primary_selection() {
        let mut surface = Surface::new(30, 4);
        surface.engine.feed(b"cargo build --release\r\nsecond line");

        let left = MouseButton::Left;
        assert_eq!(surface.click((8, 0), left).events, NO_EVENTS);
        surface.pointer(PointerAction::Press(left), (8, 0), Modifiers::empty());
        let double = surface.pointer(PointerAction::Release(left), (8, 0), Modifiers::empty());
        assert_eq!(double.events, [primary_write("build")]);
        surface.pointer(PointerAction::Press(left), (8, 0), Modifiers::empty());
        let triple = surface.pointer(PointerAction::Release(left), (8, 0), Modifiers::empty());
        assert_eq!(triple.events, [primary_write("cargo build --release")]);

        // Typing a key that reaches the program clears the selection.
        let typed = surface.apply(UserInput::Key(KeyInput {
            text: Some("x".to_owned()),
            unshifted: Some('x'),
            ..KeyInput::press(Key::X)
        }));
        assert_eq!(typed.program, b"x");
        assert_eq!(surface.selected_text(), None);

        // A middle click asks the window for the primary selection.
        assert_eq!(
            surface.click((0, 1), MouseButton::Middle).events,
            [TabTerminalEvent::Clipboard(ClipboardRequest::Paste(
                ClipboardDestination::Primary
            ))]
        );
    }

    #[test]
    fn shift_clicks_extend_and_rectangles_need_control_and_alt() {
        let mut surface = Surface::new(20, 4);
        surface
            .engine
            .feed(b"0123456789\r\nabcdefghij\r\nklmnopqrst");
        let left = MouseButton::Left;

        // Pointers rest at cell centers, short of Ghostty's 60% threshold, so a forward drag
        // stops before the cell under the pointer.
        surface.now += CLICK_REPEAT_INTERVAL * 2;
        surface.pointer(PointerAction::Press(left), (1, 0), Modifiers::empty());
        surface.pointer(PointerAction::Motion, (4, 0), Modifiers::empty());
        surface.pointer(PointerAction::Release(left), (4, 0), Modifiers::empty());
        assert_eq!(surface.selected_text().as_deref(), Some("123"));
        surface.now += CLICK_REPEAT_INTERVAL * 2;
        surface.pointer(PointerAction::Press(left), (3, 1), Modifiers::SHIFT);
        let extended = surface.pointer(PointerAction::Release(left), (3, 1), Modifiers::SHIFT);
        assert_eq!(extended.events, [primary_write("123456789\nabc")]);

        let rectangle = Modifiers::CONTROL | Modifiers::ALT;
        surface.now += CLICK_REPEAT_INTERVAL * 2;
        surface.pointer(PointerAction::Press(left), (2, 0), rectangle);
        surface.pointer(PointerAction::Motion, (5, 2), rectangle);
        let copied = surface.pointer(PointerAction::Release(left), (5, 2), rectangle);
        assert_eq!(copied.events, [primary_write("234\ncde\nmno")]);
    }

    #[test]
    fn the_wheel_scrolls_back_on_the_primary_screen_and_sends_arrows_to_a_pager() {
        let mut surface = Surface::new(10, 3);
        for line in 0..10 {
            surface.engine.feed(format!("line {line}\r\n").as_bytes());
        }
        let first_row = |surface: &mut Surface| {
            let mut frame = RenderFrame::default();
            surface.engine.update_frame(&mut frame).unwrap();
            frame.rows()[0].text().trim_end().to_owned()
        };
        assert_eq!(first_row(&mut surface), "line 8");

        assert_eq!(surface.wheel(ScrollDistance::Notches(1.0)).program, b"");
        assert_eq!(first_row(&mut surface), "line 5");
        // A touchpad moves a row per cell height of pixels, after ten-pixel steps add up.
        assert_eq!(surface.wheel(ScrollDistance::Pixels(10.0)).program, b"");
        assert_eq!(first_row(&mut surface), "line 5");
        surface.wheel(ScrollDistance::Pixels(10.0));
        assert_eq!(first_row(&mut surface), "line 4");
        // Typing returns to the bottom.
        surface.apply(UserInput::Key(KeyInput {
            text: Some("q".to_owned()),
            ..KeyInput::press(Key::Q)
        }));
        assert_eq!(first_row(&mut surface), "line 8");

        surface.engine.feed(b"\x1b[?1049h");
        assert_eq!(
            surface.wheel(ScrollDistance::Notches(-1.0)).program,
            b"\x1b[B".repeat(3)
        );
        surface.engine.feed(b"\x1b[?1h");
        assert_eq!(
            surface.wheel(ScrollDistance::Notches(2.0)).program,
            b"\x1bOA".repeat(6)
        );
    }

    #[test]
    fn a_high_resolution_wheel_scrolls_a_notch_s_rows_across_its_fractions() {
        let mut surface = Surface::new(10, 3);
        surface.engine.feed(b"\x1b[?1049h");
        let eighths: Vec<Vec<u8>> = (0..8)
            .map(|_| surface.wheel(ScrollDistance::Notches(0.125)).program)
            .collect();
        assert_eq!(eighths[0], b"");
        assert_eq!(eighths.concat(), b"\x1b[A".repeat(3));
    }

    #[test]
    fn a_scroll_of_no_finite_distance_moves_nothing_and_leaves_later_scrolls_whole() {
        let mut surface = Surface::new(10, 3);
        surface.engine.feed(b"\x1b[?1049h");
        for distance in [
            ScrollDistance::Pixels(f64::INFINITY),
            ScrollDistance::Notches(f64::NEG_INFINITY),
            ScrollDistance::Notches(f64::NAN),
        ] {
            assert_eq!(surface.wheel(distance).program, b"");
        }
        assert_eq!(
            surface.wheel(ScrollDistance::Notches(1.0)).program,
            b"\x1b[A".repeat(3)
        );
    }

    #[test]
    fn horizontal_scrolls_reach_only_a_program_that_tracks_the_mouse() {
        let mut surface = Surface::new(40, 6);
        let sideways = |surface: &mut Surface, distance| {
            surface.scroll(ScrollAxis::Horizontal, distance).program
        };
        surface.engine.feed(b"[?1049h");
        assert_eq!(sideways(&mut surface, ScrollDistance::Notches(1.0)), b"");

        surface.engine.feed(TMUX_MOUSE_MODE);
        surface.pointer(PointerAction::Motion, (3, 2), Modifiers::empty());
        assert_eq!(
            sideways(&mut surface, ScrollDistance::Notches(1.0)),
            b"[<66;4;3M"
        );
        assert_eq!(
            sideways(&mut surface, ScrollDistance::Notches(-2.0)),
            b"[<67;4;3M".repeat(2)
        );
        // A high-resolution wheel's fractions add up to a column; a touchpad moves a column per
        // cell width.
        assert_eq!(sideways(&mut surface, ScrollDistance::Notches(0.5)), b"");
        assert_eq!(
            sideways(&mut surface, ScrollDistance::Notches(0.5)),
            b"[<66;4;3M"
        );
        assert_eq!(sideways(&mut surface, ScrollDistance::Pixels(-6.0)), b"");
        assert_eq!(
            sideways(&mut surface, ScrollDistance::Pixels(-6.0)),
            b"[<67;4;3M"
        );
    }

    #[test]
    fn agent_tui_keys_and_focus_follow_its_kitty_flags() {
        let mut surface = Surface::new(40, 4);
        surface.engine.feed(AGENT_TUI);
        let shift_enter = KeyInput {
            modifiers: Modifiers::SHIFT,
            ..KeyInput::press(Key::Enter)
        };
        assert_eq!(
            surface.apply(UserInput::Key(shift_enter)).program,
            b"\x1b[13;2u"
        );
        let control_a = KeyInput {
            modifiers: Modifiers::CONTROL,
            unshifted: Some('a'),
            ..KeyInput::press(Key::A)
        };
        assert_eq!(
            surface.apply(UserInput::Key(control_a)).program,
            b"\x1b[97;5u"
        );
        // Losing focus releases the held key, reported because the program asked for event
        // types, before reporting the focus change.
        assert_eq!(
            surface.apply(UserInput::Focus(FocusChange::Lost)).program,
            b"\x1b[97;5:3u\x1b[O"
        );
        assert_eq!(
            surface.apply(UserInput::Focus(FocusChange::Gained)).program,
            b"\x1b[I"
        );
        assert_eq!(
            surface.apply(UserInput::Text("é".to_owned())).program,
            "é".as_bytes()
        );
    }

    #[test]
    fn risky_pastes_wait_for_confirmation_naming_their_risk() {
        let mut surface = Surface::new(20, 3);
        let paste = |text: &str, confirmed| UserInput::Paste {
            text: text.to_owned(),
            confirmed,
        };
        let confirmation = |text: &str, risk| {
            [TabTerminalEvent::Clipboard(
                ClipboardRequest::ConfirmPaste {
                    text: text.to_owned(),
                    risk,
                },
            )]
        };
        let breaking_and_terminating = "x\x1b[201~\nrm -rf build";

        assert_eq!(surface.apply(paste("ls -la", false)).program, b"ls -la");
        let risky = surface.apply(paste("rm -rf build\n", false));
        assert_eq!(risky.program, b"");
        assert_eq!(
            risky.events,
            confirmation("rm -rf build\n", PasteRisk::LineBreak)
        );
        assert_eq!(
            surface.apply(paste("rm -rf build\n", true)).program,
            b"rm -rf build\r"
        );
        // Without bracketed paste, the line break is what could run a command.
        assert_eq!(
            surface.apply(paste(breaking_and_terminating, false)).events,
            confirmation(breaking_and_terminating, PasteRisk::LineBreak)
        );
        assert_eq!(
            surface.apply(paste("x\x1b[201~y", false)).events,
            confirmation("x\x1b[201~y", PasteRisk::BracketedPasteEnd)
        );

        // Bracketed paste frames line breaks, but not its own terminator.
        surface.engine.feed(b"\x1b[?2004h");
        assert_eq!(
            surface.apply(paste("one\ntwo", false)).program,
            b"\x1b[200~one\ntwo\x1b[201~"
        );
        let escaping = surface.apply(paste(breaking_and_terminating, false));
        assert_eq!(escaping.program, b"");
        assert_eq!(
            escaping.events,
            confirmation(breaking_and_terminating, PasteRisk::BracketedPasteEnd)
        );
        // A confirmed terminator reaches the program with its escape replaced, inside the frame.
        assert_eq!(
            surface.apply(paste(breaking_and_terminating, true)).program,
            b"\x1b[200~x [201~\nrm -rf build\x1b[201~"
        );
    }

    fn binding(actions: Vec<BindingAction>) -> UserInput {
        UserInput::Binding(BindingInput {
            actions,
            unperformed_keys: Vec::new(),
        })
    }

    fn first_row(surface: &mut Surface) -> String {
        let mut frame = RenderFrame::default();
        surface.engine.update_frame(&mut frame).unwrap();
        frame.rows()[0].text().trim_end().to_owned()
    }

    #[test]
    fn copy_select_all_and_viewport_bindings_act_on_the_engine() {
        let mut surface = Surface::new(12, 2);
        surface.engine.feed(b"alpha\r\nbeta\r\ngamma");
        let copy = || {
            binding(vec![BindingAction::CopySelection(
                ClipboardDestination::Standard,
            )])
        };

        assert_eq!(surface.apply(copy()).events, NO_EVENTS);
        assert_eq!(
            surface
                .apply(binding(vec![BindingAction::SelectAll]))
                .events,
            [primary_write("alpha\nbeta\ngamma")]
        );
        assert_eq!(
            surface.apply(copy()).events,
            [TabTerminalEvent::Clipboard(ClipboardRequest::Write(
                ClipboardWrite {
                    destination: ClipboardDestination::Standard,
                    text: Some("alpha\nbeta\ngamma".to_owned()),
                }
            ))]
        );
        surface.apply(UserInput::ClearSelection);
        assert_eq!(surface.selected_text(), None);

        let scroll = |scroll| binding(vec![BindingAction::ScrollViewport(scroll)]);
        surface.apply(scroll(ViewportScroll::Top));
        assert_eq!(first_row(&mut surface), "alpha");
        // A page down stops at the active screen.
        surface.apply(scroll(ViewportScroll::Pages(1)));
        assert_eq!(first_row(&mut surface), "beta");
        surface.apply(scroll(ViewportScroll::Top));
        // Written bytes return the view to the bottom, as typing does.
        let written = surface.apply(binding(vec![BindingAction::Write(b"\x1b[42~".to_vec())]));
        assert_eq!(written.program, b"\x1b[42~");
        assert_eq!(first_row(&mut surface), "beta");
        assert!(surface.apply(binding(vec![BindingAction::Reset])).reset);
    }

    #[test]
    fn a_performable_copy_sends_its_key_without_a_selection_and_swallows_it_with_one() {
        let mut surface = Surface::new(20, 3);
        surface.engine.feed(AGENT_TUI);
        surface.engine.feed(b"cargo");
        let ctrl_shift_c = |action| KeyInput {
            action,
            modifiers: Modifiers::CONTROL | Modifiers::SHIFT,
            text: Some("C".to_owned()),
            unshifted: Some('c'),
            ..KeyInput::press(Key::C)
        };
        let performable_copy = || {
            UserInput::Binding(BindingInput {
                actions: vec![BindingAction::CopySelection(ClipboardDestination::Standard)],
                unperformed_keys: vec![ctrl_shift_c(KeyAction::Press)],
            })
        };

        let unperformed = surface.apply(performable_copy());
        assert_eq!(unperformed.program, b"\x1b[99;6u");
        assert_eq!(unperformed.events, NO_EVENTS);
        assert_eq!(
            surface
                .apply(UserInput::Key(ctrl_shift_c(KeyAction::Release)))
                .program,
            b"\x1b[99;6:3u"
        );

        surface.apply(binding(vec![BindingAction::SelectAll]));
        let copied = surface.apply(performable_copy());
        assert_eq!(copied.program, b"");
        assert_eq!(copied.events.len(), 1);
        // The program never saw the press, so it does not see the release either.
        assert_eq!(
            surface
                .apply(UserInput::Key(ctrl_shift_c(KeyAction::Release)))
                .program,
            b""
        );
    }

    #[test]
    fn copy_on_select_copies_a_finished_selection_to_the_clipboards_it_names() {
        let write = |destination| {
            TabTerminalEvent::Clipboard(ClipboardRequest::Write(ClipboardWrite {
                destination,
                text: Some("beta".to_owned()),
            }))
        };
        for (copy_on_select, writes) in [
            (CopyOnSelect::Disabled, Vec::new()),
            (
                CopyOnSelect::Primary,
                vec![write(ClipboardDestination::Primary)],
            ),
            (
                CopyOnSelect::Clipboard,
                vec![write(ClipboardDestination::Standard)],
            ),
            (
                CopyOnSelect::Both,
                vec![
                    write(ClipboardDestination::Standard),
                    write(ClipboardDestination::Primary),
                ],
            ),
        ] {
            let mut surface = Surface::new(20, 1);
            surface.engine.feed(b"alpha beta");
            surface.input.set_settings(InputSettings {
                copy_on_select,
                ..InputSettings::default()
            });
            let left = MouseButton::Left;
            surface.pointer(PointerAction::Press(left), (7, 0), Modifiers::empty());
            surface.pointer(PointerAction::Release(left), (7, 0), Modifiers::empty());
            surface.pointer(PointerAction::Press(left), (7, 0), Modifiers::empty());
            let double = surface.pointer(PointerAction::Release(left), (7, 0), Modifiers::empty());
            assert_eq!(double.events, writes, "{copy_on_select:?}");
        }
    }

    #[test]
    fn input_settings_choose_copies_click_repeats_scroll_distance_and_paste_protection() {
        let mut surface = Surface::new(20, 3);
        surface.engine.feed(b"alpha beta");
        surface.input.set_settings(InputSettings {
            copy_on_select: CopyOnSelect::Both,
            click_repeat_interval: Duration::from_millis(50),
            scroll_multiplier: MouseScrollMultiplier {
                precision: ScrollMultiplier::clamped(1.0).unwrap(),
                discrete: ScrollMultiplier::clamped(1.0).unwrap(),
            },
            paste_protection: false,
            ..InputSettings::default()
        });
        let left = MouseButton::Left;
        surface.pointer(PointerAction::Press(left), (7, 0), Modifiers::empty());
        surface.pointer(PointerAction::Release(left), (7, 0), Modifiers::empty());
        // Past the configured interval, the second click starts over instead of selecting a word.
        surface.now += Duration::from_millis(60);
        surface.pointer(PointerAction::Press(left), (7, 0), Modifiers::empty());
        let single = surface.pointer(PointerAction::Release(left), (7, 0), Modifiers::empty());
        assert_eq!(single.events, NO_EVENTS);
        surface.pointer(PointerAction::Press(left), (7, 0), Modifiers::empty());
        let double = surface.pointer(PointerAction::Release(left), (7, 0), Modifiers::empty());
        let write = |destination| {
            TabTerminalEvent::Clipboard(ClipboardRequest::Write(ClipboardWrite {
                destination,
                text: Some("beta".to_owned()),
            }))
        };
        assert_eq!(
            double.events,
            [
                write(ClipboardDestination::Standard),
                write(ClipboardDestination::Primary)
            ]
        );

        for line in 0..10 {
            surface.engine.feed(format!("\r\nline {line}").as_bytes());
        }
        surface.wheel(ScrollDistance::Notches(1.0));
        assert_eq!(first_row(&mut surface), "line 6");

        let pasted = surface.apply(UserInput::Paste {
            text: "rm -rf build\n".to_owned(),
            confirmed: false,
        });
        assert_eq!(pasted.program, b"rm -rf build\r");
    }
}
