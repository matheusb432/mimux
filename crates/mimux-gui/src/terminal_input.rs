//! The terminal surface's keyboard, input method, pointer, and focus input, sent to the shown
//! tab's terminal as [`UserInput`], after the GTK surface of Ghostty 1.4.0
//! (`src/apprt/gtk/class/surface.zig`).
//!
//! Every key event passes through a `GtkIMMulticontext` first, so dead keys, compose sequences,
//! and input methods work: text the input method commits during a key press travels with that
//! key, which lets the kitty keyboard protocol report both; a composition in progress encodes no
//! keys and shows its preedit text at the cursor; and text committed outside a key press, such as
//! a finished composition, reaches the program as text. Pointer positions and scroll distances
//! are in physical pixels, as the terminal's layout is.
//!
//! Keys the input method lets through meet the window's Ghostty keybindings before the program:
//! [`KeyboardBindings`] decides whether a key reaches the program, and a bound key's actions run
//! on the window through its [`BindingWindow`], on the clipboard, or on the shown terminal.

mod keys;
mod tab_swipe;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Instant,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    keybindings::{
        ActionOutcome, BindingEffect, BoundKey, KeyPress, Keybindings, KeyboardBindings,
        WindowAction, effect,
    },
    path_hover::PathClick,
    tab_terminal::{
        BindingInput, PointerAction, PointerInput, ScrollAxis, ScrollDistance, ScrollInput,
        SendInputError, UserInput, UserInputSender,
    },
    window_shell::TabStep,
};
use mimux_models::ghostty::config::keybind::KeybindFlag;
use mimux_terminal_engine::{
    ClipboardDestination, FocusChange, KeyAction, KeyInput, MouseButton, SurfacePoint,
    codepoint_width,
};
use mimux_terminal_renderer::cells::{Preedit, PreeditCell};

use self::tab_swipe::TabSwipe;
use crate::{
    surface_layout::FramebufferScale, terminal_canvas::TerminalCanvas, terminal_clipboard,
};

/// Ghostty multiplies touchpad scrolls for a livelier response.
const PRECISION_SCROLL_MULTIPLIER: f64 = 10.0;
/// The pointer shape over the terminal, as Ghostty's default `text` mouse shape.
const POINTER_CURSOR: &str = "text";

/// What a window does for the keybindings and tab swipes of its terminal surface.
pub(crate) trait BindingWindow {
    /// Performs `action`; returns whether it performed, which `performable:` bindings need.
    fn perform(&self, action: WindowAction) -> bool;
    /// Steps to the adjacent tab for a touchpad's horizontal swipe, stopping at the tab row's
    /// ends.
    fn swipe_tab(&self, step: TabStep);
    /// Every terminal in the window, which `all:` bindings act on.
    fn terminals(&self) -> Vec<UserInputSender>;
}

/// Performs the window actions that act on the toplevel alone, the same in every window; false
/// for actions that do not.
pub(crate) fn perform_toplevel_action(
    window: &impl IsA<gtk4::Window>,
    action: WindowAction,
) -> bool {
    let window = window.upcast_ref::<gtk4::Window>();
    match action {
        WindowAction::ToggleFullscreen if window.is_fullscreen() => window.unfullscreen(),
        WindowAction::ToggleFullscreen => window.fullscreen(),
        WindowAction::ToggleMaximize if window.is_maximized() => window.unmaximize(),
        WindowAction::ToggleMaximize => window.maximize(),
        WindowAction::CloseWindow => window.close(),
        WindowAction::OpenPalette
        | WindowAction::TogglePalette
        | WindowAction::CloseTab(_)
        | WindowAction::PreviousTab
        | WindowAction::NextTab
        | WindowAction::LastTab
        | WindowAction::GotoTab(_)
        | WindowAction::MoveTab(_)
        | WindowAction::ReloadConfig
        | WindowAction::OpenSettings
        | WindowAction::FontSize(_)
        | WindowAction::Paste(_)
        | WindowAction::ToggleAgentsPanel
        | WindowAction::ToggleBranchesPanel
        | WindowAction::TogglePin
        | WindowAction::ToggleTaskPicker => return false,
    }
    true
}

/// Marks and opens paths under the pointer while Ctrl is held, as the session window's main
/// window does; positions are in physical pixels.
pub(crate) trait PathPointer {
    /// The pointer rests at `position` with Ctrl held, or `None` once Ctrl is released or the
    /// pointer left.
    fn hover(&self, position: Option<SurfacePoint>);
    /// Clicked with Ctrl held at `position`; returns whether a path opened, which keeps the
    /// click, and its release, from the terminal.
    fn click(&self, position: SurfacePoint, click: PathClick) -> bool;
}

/// The shown terminal's cursor cell, in the canvas's logical pixels, which input method popups
/// open beside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ImeCursor {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

impl ImeCursor {
    /// The cursor area the input method places its popups around, as Ghostty 1.4.0's
    /// `updateImePosition` reports it: a pixel-wide strip through the middle of the cell spanning
    /// the line's height, snapped outward to whole pixels, so a candidate list flipped above the
    /// cursor leaves the line being typed visible.
    fn input_method_area(self) -> gdk::Rectangle {
        let top = self.y.floor();
        let bottom = (self.y + self.height).ceil();
        gdk::Rectangle::new(
            whole_pixels((self.x + self.width / 2.0).floor()),
            whole_pixels(top),
            1,
            whole_pixels((bottom - top).max(1.0)),
        )
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "surface coordinates fit in i32"
)]
fn whole_pixels(logical: f64) -> i32 {
    logical as i32
}

/// Whether a key event is being handled, and whether the input method was composing when it
/// started: input methods order commit and preedit-end differently, as Ghostty's `IMKeyEvent`
/// notes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyEventPhase {
    Outside,
    Composing,
    NotComposing,
}

pub(crate) struct TerminalInput {
    area: glib::WeakRef<TerminalCanvas>,
    im: gtk4::IMMulticontext,
    ime_cursor: Box<dyn Fn() -> Option<ImeCursor>>,
    /// Hands the composing text to whatever draws it at the cursor.
    preedit_changed: Box<dyn Fn(Option<Preedit>)>,
    target: RefCell<Option<UserInputSender>>,
    keyboard: RefCell<KeyboardBindings>,
    window: RefCell<Option<Rc<dyn BindingWindow>>>,
    /// The focus the shown terminal was last told about.
    focused: Cell<bool>,
    composing: Cell<bool>,
    key_event: Cell<KeyEventPhase>,
    /// Text the input method committed during the key event being handled.
    committed: RefCell<Option<String>>,
    preedit: RefCell<Option<Preedit>>,
    pointer: Cell<Option<SurfacePoint>>,
    /// The press that focused the surface or opened a path does not reach the terminal, nor
    /// does its release.
    /// The button whose next release the terminal does not see, as after its press opened a path.
    suppressed_release: Cell<Option<MouseButton>>,
    paths: RefCell<Option<Rc<dyn PathPointer>>>,
    /// Whether Ctrl was held at the last pointer motion or Ctrl key the window saw.
    control: Cell<bool>,
    /// The configured `gtk-horizontal-tab-scroll`.
    tab_swipes: Cell<bool>,
    tab_swipe: RefCell<TabSwipe>,
}

impl TerminalInput {
    /// Handles `area`'s input with `keybindings` from now on; `ime_cursor` locates the shown
    /// terminal's cursor, and `preedit_changed` hears the input method's composing text, which
    /// the terminal draws at its cursor.
    pub(crate) fn attach(
        area: &TerminalCanvas,
        keybindings: Keybindings,
        ime_cursor: impl Fn() -> Option<ImeCursor> + 'static,
        preedit_changed: impl Fn(Option<Preedit>) + 'static,
    ) -> Rc<Self> {
        area.set_cursor_from_name(Some(POINTER_CURSOR));
        let input = Rc::new(Self {
            area: area.downgrade(),
            im: gtk4::IMMulticontext::new(),
            ime_cursor: Box::new(ime_cursor),
            preedit_changed: Box::new(preedit_changed),
            target: RefCell::new(None),
            keyboard: RefCell::new(KeyboardBindings::new(keybindings)),
            window: RefCell::new(None),
            focused: Cell::new(false),
            composing: Cell::new(false),
            key_event: Cell::new(KeyEventPhase::Outside),
            committed: RefCell::new(None),
            preedit: RefCell::new(None),
            pointer: Cell::new(None),
            suppressed_release: Cell::new(None),
            paths: RefCell::new(None),
            control: Cell::new(false),
            tab_swipes: Cell::new(true),
            tab_swipe: RefCell::new(TabSwipe::default()),
        });
        input.connect_input_method(area);
        input.connect_keys(area);
        input.connect_pointer(area);
        input
    }

    /// Runs window actions through `window` from now on.
    pub(crate) fn set_window(&self, window: Rc<dyn BindingWindow>) {
        self.window.replace(Some(window));
    }

    /// Lets `paths` mark paths under the pointer while Ctrl is held and take Ctrl+clicks on them.
    pub(crate) fn set_path_pointer(&self, paths: Rc<dyn PathPointer>) {
        self.paths.replace(Some(paths));
    }

    /// Follows Ctrl as the window sees it, whichever widget holds the keyboard.
    pub(crate) fn set_control_held(&self, held: bool) {
        self.hover_paths(held);
    }

    /// Looks again under a resting pointer while Ctrl is held, as after the terminal's output
    /// changed beneath it.
    pub(crate) fn repoint_paths(&self) {
        if self.control.get() {
            self.hover_paths(true);
        }
    }

    /// Tells the path pointer where the pointer rests while `control` is held.
    fn hover_paths(&self, control: bool) {
        self.control.set(control);
        let paths = self.paths.borrow().clone();
        if let Some(paths) = paths {
            paths.hover(self.pointer.get().filter(|_| control));
        }
    }

    /// Lets a touchpad's horizontal swipe switch tabs from now on, or reach the program.
    pub(crate) fn set_tab_swipes(&self, enabled: bool) {
        self.tab_swipes.set(enabled);
    }

    /// Matches keys against `keybindings` from now on, dropping any key sequence in progress and
    /// every active key table.
    pub(crate) fn set_keybindings(&self, keybindings: Keybindings) {
        self.keyboard.borrow_mut().set_bindings(keybindings);
    }

    /// Sends input to `target`, the shown tab's terminal, or nowhere. A focused surface tells
    /// the previous terminal it lost focus and the new one it gained it, any composition ends,
    /// and a key sequence in progress ends, its keys reaching the previous terminal.
    pub(crate) fn set_target(&self, target: Option<UserInputSender>) {
        let same = match (&*self.target.borrow(), &target) {
            (Some(current), Some(next)) => current.same_terminal(next),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.end_composition();
        let sequence = self.keyboard.borrow_mut().end_sequence();
        let previous = self.target.replace(target);
        if let Some(previous) = &previous {
            for key in sequence {
                send(previous, UserInput::Key(key));
            }
        }
        if self.focused.get() {
            if let Some(previous) = previous {
                send(&previous, UserInput::Focus(FocusChange::Lost));
            }
            self.send(UserInput::Focus(FocusChange::Gained));
        }
    }

    /// Follows whether the surface has keyboard focus in an active window, which programs that
    /// asked for focus reports (mode 1004) hear about.
    pub(crate) fn set_focused(&self, focused: bool) {
        if self.focused.replace(focused) == focused {
            return;
        }
        if !focused {
            self.hover_paths(false);
        }
        self.send(UserInput::Focus(if focused {
            FocusChange::Gained
        } else {
            FocusChange::Lost
        }));
    }

    fn send(&self, input: UserInput) {
        let target = self.target.borrow().clone();
        if let Some(target) = target {
            send(&target, input);
        }
    }

    fn connect_input_method(self: &Rc<Self>, area: &TerminalCanvas) {
        let im = &self.im;
        im.connect_preedit_start(handler(self, |input, _| {
            input.composing.set(true);
            input.committed.replace(None);
            input.place_input_method();
        }));
        im.connect_preedit_changed(handler(self, |input, im: &gtk4::IMMulticontext| {
            // Some input methods commit and continue composing without a new preedit-start.
            input.composing.set(true);
            let (text, _, _) = im.preedit_string();
            input.show_preedit(Some(&text));
            input.place_input_method();
        }));
        im.connect_preedit_end(handler(self, |input, _| {
            input.composing.set(false);
            input.show_preedit(None);
        }));
        let weak = Rc::downgrade(self);
        im.connect_commit(move |_, text| {
            if let Some(input) = weak.upgrade() {
                input.commit(text);
            }
        });
        let weak = Rc::downgrade(self);
        area.connect_realize(move |area| {
            if let Some(input) = weak.upgrade() {
                input.im.set_client_widget(Some(area));
            }
        });
        let weak = Rc::downgrade(self);
        area.connect_unrealize(move |_| {
            if let Some(input) = weak.upgrade() {
                input.im.set_client_widget(None::<&gtk4::Widget>);
            }
        });
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_enter(handler(self, |input, _| {
            input.place_input_method();
            input.im.focus_in();
        }));
        focus.connect_leave(handler(self, |input, _| input.im.focus_out()));
        area.add_controller(focus);
    }

    /// Text committed during a plain key press travels with that key; otherwise, such as at the
    /// end of a composition, it reaches the program on its own.
    fn commit(&self, text: &str) {
        if self.key_event.get() == KeyEventPhase::NotComposing {
            self.committed.replace(Some(text.to_owned()));
            return;
        }
        self.composing.set(false);
        // Some input methods end the composition only by committing.
        self.show_preedit(None);
        self.send(UserInput::Text(text.to_owned()));
    }

    /// Shows the input method's text at the cursor, or nothing for `None`; any change clears
    /// the selection, as typing does.
    fn show_preedit(&self, text: Option<&str>) {
        let preedit = text.and_then(preedit_cells);
        let had_preedit = self.preedit.replace(preedit.clone()).is_some();
        if had_preedit || text.is_some() {
            self.send(UserInput::ClearSelection);
        }
        (self.preedit_changed)(preedit);
    }

    fn end_composition(&self) {
        self.im.reset();
        self.composing.set(false);
        if self.preedit.replace(None).is_some() {
            (self.preedit_changed)(None);
        }
    }

    fn connect_keys(self: &Rc<Self>, area: &TerminalCanvas) {
        let keys = gtk4::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |controller, keyval, keycode, state| {
            weak.upgrade().map_or(glib::Propagation::Proceed, |input| {
                input.key(controller, KeyAction::Press, keyval, keycode, state)
            })
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |controller, keyval, keycode, state| {
            if let Some(input) = weak.upgrade() {
                input.key(controller, KeyAction::Release, keyval, keycode, state);
            }
        });
        area.add_controller(keys);
    }

    /// Ghostty's `keyEvent`: every event passes through the input method, which may consume it,
    /// then the keybindings; GTK reports repeats as presses. Without a shown terminal, only
    /// window actions run.
    fn key(
        &self,
        controller: &gtk4::EventControllerKey,
        action: KeyAction,
        keyval: gdk::Key,
        keycode: u32,
        state: gdk::ModifierType,
    ) -> glib::Propagation {
        let Some(target) = self.target.borrow().clone() else {
            return if action != KeyAction::Release
                && self.window_key(controller, keyval, keycode, state)
            {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            };
        };
        let Some(event) = controller.current_event() else {
            return glib::Propagation::Proceed;
        };
        let Some(key_event) = event.downcast_ref::<gdk::KeyEvent>() else {
            return glib::Propagation::Proceed;
        };
        self.place_input_method();
        let was_composing = self.composing.get();
        self.key_event.set(if was_composing {
            KeyEventPhase::Composing
        } else {
            KeyEventPhase::NotComposing
        });
        let handled = self.im.filter_keypress(&event);
        self.key_event.set(KeyEventPhase::Outside);
        let committed = self.committed.take();
        // A composing input method took the key, a key ended a composition by committing it, or
        // the input method acted on the key without text, such as opening an emoji picker.
        if handled && (self.composing.get() || was_composing || committed.is_none()) {
            return glib::Propagation::Stop;
        }
        let mut input = key_input(controller, key_event, action, keyval, keycode, state);
        input.text = committed.or(input.text);
        input.composing = self.composing.get();
        let press = self.keyboard.borrow_mut().key(&input);
        match press {
            KeyPress::Unbound { flushed } => {
                for key in flushed.into_iter().chain([input]) {
                    send(&target, UserInput::Key(key));
                }
            }
            KeyPress::Swallowed => {}
            KeyPress::Bound(bound) => {
                self.run_binding(bound, &target);
                // As in Ghostty, a binding ends a composition its key interrupted.
                if self.composing.get() {
                    self.end_composition();
                }
            }
        }
        glib::Propagation::Stop
    }

    /// Runs a bound key's actions in order and sends the program what the binding lets through:
    /// window actions and pastes run here, keyboard actions change the key state, and terminal
    /// actions go to `target`, or to every terminal for an `all:` or `global:` binding.
    fn run_binding(&self, mut bound: BoundKey, target: &UserInputSender) {
        let window = self.window.borrow().clone();
        let flags = bound.actions().flags();
        let everywhere = flags.contains(KeybindFlag::All) || flags.contains(KeybindFlag::Global);
        let mut performed = false;
        let mut terminal_actions = Vec::new();
        for action in bound.actions().actions().to_vec() {
            match effect(&action) {
                BindingEffect::Window(WindowAction::Paste(source)) => {
                    performed |= self.paste(source, target);
                }
                BindingEffect::Window(action) => {
                    performed |= window.as_ref().is_some_and(|window| window.perform(action));
                }
                BindingEffect::Terminal(action) => terminal_actions.push(action),
                BindingEffect::Keyboard(action) => {
                    performed |= self.keyboard.borrow_mut().perform(&mut bound, &action);
                }
                BindingEffect::Ignore => performed = true,
                BindingEffect::Unsupported(_) => {}
            }
        }
        let outcome = if performed {
            ActionOutcome::Performed
        } else if terminal_actions.is_empty() {
            ActionOutcome::NotPerformed
        } else {
            ActionOutcome::TerminalDecides
        };
        let settlement = self.keyboard.borrow_mut().settle(bound, outcome);
        let (unperformed_keys, keys) = if settlement.unless_performed {
            (settlement.keys, Vec::new())
        } else {
            (Vec::new(), settlement.keys)
        };
        let others = window
            .filter(|_| everywhere && !terminal_actions.is_empty())
            .map_or_default(|window| window.terminals());
        for terminal in others.iter().filter(|other| !other.same_terminal(target)) {
            let actions = terminal_actions.clone();
            send(
                terminal,
                UserInput::Binding(BindingInput {
                    actions,
                    unperformed_keys: Vec::new(),
                }),
            );
        }
        if !terminal_actions.is_empty() || !unperformed_keys.is_empty() {
            send(
                target,
                UserInput::Binding(BindingInput {
                    actions: terminal_actions,
                    unperformed_keys,
                }),
            );
        }
        for key in keys {
            send(target, UserInput::Key(key));
        }
    }

    /// Pastes `source` into `target`; false when the clipboard offers no text.
    fn paste(&self, source: ClipboardDestination, target: &UserInputSender) -> bool {
        let Some(area) = self.area.upgrade() else {
            return false;
        };
        terminal_clipboard::paste(&area, source, target.clone())
    }

    /// Runs the window actions a key press binds while no terminal takes the keyboard, such as
    /// over the session palette or with no tab shown; returns whether one performed, which
    /// swallows the key. Key sequences, terminal actions, and `ignore` do not apply there.
    pub(crate) fn window_key(
        &self,
        controller: &gtk4::EventControllerKey,
        keyval: gdk::Key,
        keycode: u32,
        state: gdk::ModifierType,
    ) -> bool {
        let Some(event) = controller.current_event() else {
            return false;
        };
        let Some(key_event) = event.downcast_ref::<gdk::KeyEvent>() else {
            return false;
        };
        let input = key_input(
            controller,
            key_event,
            KeyAction::Press,
            keyval,
            keycode,
            state,
        );
        let Some(actions) = self.keyboard.borrow().window_binding(&input).cloned() else {
            return false;
        };
        let Some(window) = self.window.borrow().clone() else {
            return false;
        };
        let mut performed = false;
        for action in actions.actions() {
            if let BindingEffect::Window(action) = effect(action)
                && !matches!(action, WindowAction::Paste(_))
            {
                performed |= window.perform(action);
            }
        }
        performed
    }

    /// Tells the input method where the cursor is, so its popups open beside it, as Ghostty 1.4.0
    /// does at each key press, when a composition starts or changes, and on gaining focus.
    fn place_input_method(&self) {
        if let Some(cursor) = (self.ime_cursor)() {
            self.im.set_cursor_location(&cursor.input_method_area());
        }
    }

    fn connect_pointer(self: &Rc<Self>, area: &TerminalCanvas) {
        let click = gtk4::GestureClick::new();
        click.set_button(0);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |gesture, _, x, y| {
            if let Some(input) = weak.upgrade() {
                input.button(gesture, true, x, y);
            }
        });
        let weak = Rc::downgrade(self);
        click.connect_released(move |gesture, _, x, y| {
            if let Some(input) = weak.upgrade() {
                input.button(gesture, false, x, y);
            }
        });
        area.add_controller(click);

        let motion = gtk4::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |controller, x, y| {
            if let Some(input) = weak.upgrade() {
                input.motion(controller, x, y);
            }
        });
        motion.connect_leave(handler(self, TerminalInput::leave));
        area.add_controller(motion);

        // Separate controllers for each axis, in Ghostty's order, so GTK hands a diagonal scroll
        // to the same one as in Ghostty.
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |controller, _, dy| {
            weak.upgrade().map_or(glib::Propagation::Proceed, |input| {
                input.scroll(controller, dy)
            })
        });
        area.add_controller(scroll);
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::HORIZONTAL);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |controller, dx, _| {
            weak.upgrade().map_or(glib::Propagation::Proceed, |input| {
                input.scroll_horizontal(controller, dx)
            })
        });
        area.add_controller(scroll);
    }

    fn button(&self, gesture: &gtk4::GestureClick, pressed: bool, x: f64, y: f64) {
        let Some(area) = self.area.upgrade() else {
            return;
        };
        if self.target.borrow().is_none() {
            return;
        }
        let button = mouse_button(gesture.current_button());
        let path_click = match button {
            Some(MouseButton::Left) => Some(PathClick::Open),
            Some(MouseButton::Right) => Some(PathClick::OpenFolder),
            _ => None,
        };
        if pressed
            && let Some(path_click) = path_click
            && gesture
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK)
            && self.open_path(physical_point(&area, x, y), path_click)
        {
            self.suppressed_release.set(button);
            return;
        }
        if pressed {
            let had_focus = area.has_focus();
            if !had_focus {
                area.grab_focus();
            }
            if !had_focus && button == Some(MouseButton::Left) {
                self.suppressed_release.set(button);
                return;
            }
        } else if button.is_some() && self.suppressed_release.get() == button {
            self.suppressed_release.set(None);
            return;
        }
        // Ghostty 1.4.0 still sends this click to a program that tracks the mouse; dropping it
        // keeps primary paste off meaning that no middle click pastes, such as tmux's default
        // middle-click paste of its buffer.
        if button == Some(MouseButton::Middle) && !primary_paste_enabled() {
            return;
        }
        let Some(button) = button else {
            return;
        };
        self.send(UserInput::Pointer(PointerInput {
            action: if pressed {
                PointerAction::Press(button)
            } else {
                PointerAction::Release(button)
            },
            modifiers: keys::modifiers(gesture.current_event_state()),
            position: Some(physical_point(&area, x, y)),
            time: Instant::now(),
        }));
    }

    fn open_path(&self, position: SurfacePoint, click: PathClick) -> bool {
        let paths = self.paths.borrow().clone();
        paths.is_some_and(|paths| paths.click(position, click))
    }

    /// Reports motion that moved at least a pixel: GTK also reports motion when the surface
    /// resizes under the pointer or the window title changes.
    fn motion(&self, controller: &gtk4::EventControllerMotion, x: f64, y: f64) {
        let Some(area) = self.area.upgrade() else {
            return;
        };
        let position = physical_point(&area, x, y);
        let still = self.pointer.get().is_some_and(|last| {
            (last.x - position.x).abs() < 1.0 && (last.y - position.y).abs() < 1.0
        });
        if still {
            return;
        }
        self.pointer.set(Some(position));
        let state = controller.current_event_state();
        self.hover_paths(state.contains(gdk::ModifierType::CONTROL_MASK));
        self.send(UserInput::Pointer(PointerInput {
            action: PointerAction::Motion,
            modifiers: keys::modifiers(state),
            position: Some(position),
            time: Instant::now(),
        }));
    }

    fn leave(&self, controller: &gtk4::EventControllerMotion) {
        self.pointer.set(None);
        self.hover_paths(false);
        self.send(UserInput::Pointer(PointerInput {
            action: PointerAction::Motion,
            modifiers: keys::modifiers(controller.current_event_state()),
            position: None,
            time: Instant::now(),
        }));
    }

    fn scroll(&self, controller: &gtk4::EventControllerScroll, dy: f64) -> glib::Propagation {
        let Some(area) = self.area.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if self.target.borrow().is_none() {
            return glib::Propagation::Proceed;
        }
        // GTK's positive deltas scroll down, toward newer output. Its scroll unit tells a wheel's
        // notches, fractional from a high-resolution wheel, from a touchpad's surface pixels.
        let distance = match controller.unit() {
            gdk::ScrollUnit::Surface => ScrollDistance::Pixels(
                framebuffer_scale(&area).physical_f64(-dy) * PRECISION_SCROLL_MULTIPLIER,
            ),
            _ => ScrollDistance::Notches(-dy),
        };
        self.send(UserInput::Scroll(ScrollInput {
            axis: ScrollAxis::Vertical,
            distance,
            modifiers: keys::modifiers(controller.current_event_state()),
        }));
        glib::Propagation::Stop
    }

    /// A touchpad's horizontal swipe switches tabs while `gtk-horizontal-tab-scroll` is on, as
    /// in Ghostty, whether or not the program tracks the mouse; other horizontal scrolls reach the
    /// shown terminal, unscaled by Ghostty's touchpad multiplier.
    fn scroll_horizontal(
        &self,
        controller: &gtk4::EventControllerScroll,
        dx: f64,
    ) -> glib::Propagation {
        let Some(area) = self.area.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let unit = controller.unit();
        if unit == gdk::ScrollUnit::Surface && self.tab_swipes.get() {
            let step = self.tab_swipe.borrow_mut().travel(dx, Instant::now());
            let window = self.window.borrow().clone();
            if let (Some(step), Some(window)) = (step, window) {
                window.swipe_tab(step);
            }
            return glib::Propagation::Stop;
        }
        if self.target.borrow().is_none() {
            return glib::Propagation::Proceed;
        }
        // GTK's positive deltas scroll right.
        let distance = match unit {
            gdk::ScrollUnit::Surface => {
                ScrollDistance::Pixels(framebuffer_scale(&area).physical_f64(-dx))
            }
            _ => ScrollDistance::Notches(-dx),
        };
        self.send(UserInput::Scroll(ScrollInput {
            axis: ScrollAxis::Horizontal,
            distance,
            modifiers: keys::modifiers(controller.current_event_state()),
        }));
        glib::Propagation::Stop
    }
}

impl Drop for TerminalInput {
    fn drop(&mut self) {
        self.im.set_client_widget(None::<&gtk4::Widget>);
    }
}

/// A signal handler that runs `act` while the input lives.
fn handler<T>(
    input: &Rc<TerminalInput>,
    act: impl Fn(&TerminalInput, &T) + 'static,
) -> impl Fn(&T) + 'static {
    let input: Weak<TerminalInput> = Rc::downgrade(input);
    move |argument| {
        if let Some(input) = input.upgrade() {
            act(&input, argument);
        }
    }
}

/// A stopped tab's terminal takes no input, which its status card already shows, so only dropped
/// input is logged.
fn send(target: &UserInputSender, input: UserInput) {
    if let Err(error @ SendInputError::Full) = target.send(input) {
        eprintln!("input did not reach the terminal: {error}");
    }
}

/// The input method's text as preedit cells, skipping zero-width characters as Ghostty does;
/// `None` when nothing shows.
fn preedit_cells(text: &str) -> Option<Preedit> {
    Preedit::new(
        text.chars()
            .filter_map(|character| match codepoint_width(character) {
                0 => None,
                width => Some(PreeditCell {
                    character,
                    wide: width >= 2,
                }),
            })
            .collect(),
    )
}

/// A key event as the engine and the keybindings read it, with the text its keyval types; the
/// caller adds what the input method committed and whether it is composing.
fn key_input(
    controller: &gtk4::EventControllerKey,
    event: &gdk::KeyEvent,
    action: KeyAction,
    keyval: gdk::Key,
    keycode: u32,
    state: gdk::ModifierType,
) -> KeyInput {
    let key = keys::physical_key(keyval, keycode, event.is_modifier());
    let num_lock = event.device().is_some_and(|device| device.is_num_locked());
    KeyInput {
        key,
        action,
        modifiers: keys::key_event_modifiers(state, num_lock, key, action),
        consumed_modifiers: keys::modifiers(event.consumed_modifiers()),
        text: keys::keyval_text(keyval),
        unshifted: controller
            .widget()
            .and_then(|widget| unshifted_character(&widget.display(), event, keycode)),
        composing: false,
    }
}

/// The character the key types on its own in the event's keyboard layout, which the kitty
/// keyboard protocol reports as the key's base.
fn unshifted_character(
    display: &gdk::Display,
    event: &gdk::KeyEvent,
    keycode: u32,
) -> Option<char> {
    let layout = i32::try_from(event.layout()).ok()?;
    display
        .map_keycode(keycode)?
        .into_iter()
        .find(|(key, _)| key.group() == layout && key.level() == 0)
        .and_then(|(_, keyval)| keyval.to_unicode())
}

/// GDK numbers buttons as X11 does; wheel buttons arrive as scroll events instead.
fn mouse_button(button: u32) -> Option<MouseButton> {
    Some(match button {
        1 => MouseButton::Left,
        2 => MouseButton::Middle,
        3 => MouseButton::Right,
        8 => MouseButton::Back,
        9 => MouseButton::Forward,
        _ => return None,
    })
}

/// Whether a middle click pastes the primary selection (`gtk-enable-primary-paste`).
fn primary_paste_enabled() -> bool {
    gtk4::Settings::default().is_none_or(|settings| settings.is_gtk_enable_primary_paste())
}

/// The canvas's logical point `(x, y)` on its framebuffer, which pointer positions reach the
/// terminal in; unscaled while the canvas lies on no surface.
fn physical_point(area: &TerminalCanvas, x: f64, y: f64) -> SurfacePoint {
    match area.pixels() {
        Some(pixels) => pixels.physical_point(x, y),
        #[expect(
            clippy::cast_possible_truncation,
            reason = "surface coordinates fit in f32"
        )]
        None => SurfacePoint {
            x: x as f32,
            y: y as f32,
        },
    }
}

/// The scale of `area`'s framebuffer, which scroll distances reach the terminal in.
fn framebuffer_scale(area: &TerminalCanvas) -> FramebufferScale {
    area.pixels()
        .map_or(FramebufferScale::UNSCALED, |pixels| pixels.scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preedit_cells_take_their_terminal_widths() {
        let preedit = preedit_cells("a日\u{301}").unwrap();
        assert_eq!(
            preedit.cells(),
            [
                PreeditCell {
                    character: 'a',
                    wide: false
                },
                PreeditCell {
                    character: '日',
                    wide: true
                },
            ]
        );
        assert_eq!(preedit_cells(""), None);
        assert_eq!(preedit_cells("\u{301}"), None);
    }

    #[test]
    fn the_input_method_area_spans_the_cursor_line_through_the_cell_middle() {
        let area = |cursor: ImeCursor| {
            let area = cursor.input_method_area();
            (area.x(), area.y(), area.width(), area.height())
        };
        let cell = ImeCursor {
            x: 40.5,
            y: 20.25,
            width: 8.4,
            height: 17.6,
        };
        assert_eq!(area(cell), (44, 20, 1, 18));
        let flat = ImeCursor {
            height: 0.0,
            y: 3.0,
            ..cell
        };
        assert_eq!(area(flat), (44, 3, 1, 1));
    }

    #[test]
    fn buttons_follow_x11_numbering() {
        assert_eq!(mouse_button(1), Some(MouseButton::Left));
        assert_eq!(mouse_button(2), Some(MouseButton::Middle));
        assert_eq!(mouse_button(3), Some(MouseButton::Right));
        assert_eq!(mouse_button(8), Some(MouseButton::Back));
        assert_eq!(mouse_button(4), None);
    }
}
