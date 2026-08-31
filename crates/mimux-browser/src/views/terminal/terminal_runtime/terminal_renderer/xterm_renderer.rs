//! xterm.js adapter for [`TerminalRenderer`].
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use wasm_bindgen::{JsCast, prelude::*};

use super::{
    super::super::terminal_model::{
        terminal_backspace_repeat::{
            TerminalBackspaceKeyEvent, TerminalBackspaceKeyPressKind, TerminalRendererKeyEvent,
        },
        terminal_input::TerminalInput,
        terminal_pointer_input::MouseTracking,
    },
    terminal_renderer_contract::{TerminalRenderer, TerminalRendererConfig},
};

type JsValueClosure = Closure<dyn FnMut(JsValue)>;
type EventClosure = Closure<dyn FnMut(web_sys::Event)>;
type XtermKeyClosure = Closure<dyn FnMut(XtermKeyEvent)>;
type CustomKeyEventClosure = Closure<dyn FnMut(web_sys::KeyboardEvent) -> bool>;
const TERMINAL_HOST_PROPERTY: &str = "__mimuxTerminal";
const ANSI_KEYS: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightMagenta",
    "brightCyan",
    "brightWhite",
];

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = Terminal)]
    type Xterm;

    #[wasm_bindgen(constructor, js_class = "Terminal")]
    fn new_with_options(opts: &JsValue) -> Xterm;

    #[wasm_bindgen(method)]
    fn open(this: &Xterm, el: &web_sys::Element);

    #[wasm_bindgen(method)]
    fn focus(this: &Xterm);

    #[wasm_bindgen(method)]
    fn blur(this: &Xterm);

    // xterm parses writes asynchronously, so callers must provide an owned JS array.
    #[wasm_bindgen(method)]
    fn write(this: &Xterm, data: &js_sys::Uint8Array);

    #[wasm_bindgen(method)]
    fn paste(this: &Xterm, data: &str);

    #[wasm_bindgen(method, js_name = onData)]
    fn on_data(this: &Xterm, cb: &Closure<dyn FnMut(JsValue)>);

    #[wasm_bindgen(method, js_name = onKey)]
    fn on_key(this: &Xterm, cb: &Closure<dyn FnMut(XtermKeyEvent)>);

    #[wasm_bindgen(method, js_name = attachCustomKeyEventHandler)]
    fn attach_custom_key_event_handler(
        this: &Xterm,
        handler: &Closure<dyn FnMut(web_sys::KeyboardEvent) -> bool>,
    );

    type XtermKeyEvent;

    #[wasm_bindgen(method, getter, js_name = domEvent)]
    fn dom_event(this: &XtermKeyEvent) -> web_sys::KeyboardEvent;

    #[wasm_bindgen(method, js_name = loadAddon)]
    fn load_addon(this: &Xterm, addon: &JsValue);

    #[wasm_bindgen(method)]
    fn dispose(this: &Xterm);

    #[wasm_bindgen(method, getter)]
    fn cols(this: &Xterm) -> u16;

    #[wasm_bindgen(method, getter)]
    fn rows(this: &Xterm) -> u16;

    #[wasm_bindgen(method)]
    fn select(this: &Xterm, column: u32, row: u32, length: u32);

    #[wasm_bindgen(method, js_name = getSelection)]
    fn get_selection(this: &Xterm) -> String;

    #[wasm_bindgen(method, js_name = clearSelection)]
    fn clear_selection(this: &Xterm);

    #[wasm_bindgen(method, getter)]
    fn buffer(this: &Xterm) -> XtermBufferNamespace;

    type XtermBufferNamespace;

    #[wasm_bindgen(method, getter)]
    fn active(this: &XtermBufferNamespace) -> XtermBuffer;

    type XtermBuffer;

    #[wasm_bindgen(method, getter, js_name = viewportY)]
    fn viewport_y(this: &XtermBuffer) -> u32;

    #[wasm_bindgen(method, js_name = scrollToBottom)]
    fn scroll_to_bottom(this: &Xterm);

    #[wasm_bindgen(method, js_name = scrollLines)]
    fn scroll_lines(this: &Xterm, amount: i32);

    #[wasm_bindgen(method)]
    fn refresh(this: &Xterm, start: u16, end: u16);

    #[wasm_bindgen(method, js_name = clearTextureAtlas)]
    fn clear_texture_atlas(this: &Xterm);

    #[wasm_bindgen(method, getter)]
    fn modes(this: &Xterm) -> JsValue;

    // The UMD bundle exposes the constructor as window.FitAddon.FitAddon.
    #[wasm_bindgen(js_namespace = FitAddon, js_name = FitAddon)]
    type FitAddon;

    #[wasm_bindgen(constructor, js_class = "FitAddon.FitAddon")]
    fn new() -> FitAddon;

    #[wasm_bindgen(method)]
    fn fit(this: &FitAddon);
}

pub struct XtermRenderer {
    terminal: Xterm,
    fit: FitAddon,
    terminal_host: RefCell<Option<web_sys::Element>>,
    // xterm retains only the JavaScript callback reference.
    input_callback: RefCell<Option<JsValueClosure>>,
    verbatim_input_active: Rc<Cell<bool>>,
    key_callback: RefCell<Option<XtermKeyClosure>>,
    custom_key_event_callback: RefCell<Option<CustomKeyEventClosure>>,
    // Clear committed text so mobile keyboards cannot rewrite it into later input frames.
    // Composition state prevents clearing while xterm still reads an active IME sequence.
    terminal_helper_textarea: Rc<RefCell<Option<web_sys::HtmlTextAreaElement>>>,
    composition_active: Rc<Cell<bool>>,
    composition_start_callback: RefCell<Option<EventClosure>>,
    composition_end_callback: RefCell<Option<EventClosure>>,
}

impl XtermRenderer {
    pub fn new(configuration: &TerminalRendererConfig) -> Self {
        let terminal = Xterm::new_with_options(&build_options(configuration));
        let fit = FitAddon::new();
        terminal.load_addon(fit.as_ref());
        Self {
            terminal,
            fit,
            terminal_host: RefCell::new(None),
            input_callback: RefCell::new(None),
            verbatim_input_active: Rc::new(Cell::new(false)),
            key_callback: RefCell::new(None),
            custom_key_event_callback: RefCell::new(None),
            terminal_helper_textarea: Rc::new(RefCell::new(None)),
            composition_active: Rc::new(Cell::new(false)),
            composition_start_callback: RefCell::new(None),
            composition_end_callback: RefCell::new(None),
        }
    }

    fn expose_terminal(&self, node: &web_sys::Element) {
        let _ = js_sys::Reflect::set(
            node,
            &JsValue::from_str(TERMINAL_HOST_PROPERTY),
            self.terminal.as_ref(),
        );
        *self.terminal_host.borrow_mut() = Some(node.clone());
    }

    /// Locates xterm's helper textarea and tracks IME composition state.
    fn track_helper_textarea(&self, node: &web_sys::Element) {
        let Ok(Some(element)) = node.query_selector(".xterm-helper-textarea") else {
            return;
        };
        let Ok(textarea) = element.dyn_into::<web_sys::HtmlTextAreaElement>() else {
            return;
        };
        let composition_active = Rc::clone(&self.composition_active);
        let composition_start_callback =
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_| composition_active.set(true));
        let composition_active = Rc::clone(&self.composition_active);
        let composition_end_callback =
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_| composition_active.set(false));
        let _ = textarea.add_event_listener_with_callback(
            "compositionstart",
            composition_start_callback.as_ref().unchecked_ref(),
        );
        let _ = textarea.add_event_listener_with_callback(
            "compositionend",
            composition_end_callback.as_ref().unchecked_ref(),
        );
        *self.composition_start_callback.borrow_mut() = Some(composition_start_callback);
        *self.composition_end_callback.borrow_mut() = Some(composition_end_callback);
        *self.terminal_helper_textarea.borrow_mut() = Some(textarea);
    }
}

/// Translates renderer configuration into xterm options.
fn build_options(configuration: &TerminalRendererConfig) -> JsValue {
    let options = js_sys::Object::new();
    let set_option = |key: &str, value: JsValue| {
        let _ = js_sys::Reflect::set(&options, &JsValue::from_str(key), &value);
    };
    set_option("fontFamily", JsValue::from_str(&configuration.font_family));
    set_option(
        "fontSize",
        JsValue::from_f64(f64::from(configuration.font_size)),
    );
    set_option("fontWeight", JsValue::from_str(&configuration.font_weight));
    set_option(
        "fontWeightBold",
        JsValue::from_str(&configuration.font_weight_bold),
    );
    set_option(
        "lineHeight",
        JsValue::from_f64(f64::from(configuration.line_height)),
    );
    set_option(
        "letterSpacing",
        JsValue::from_f64(f64::from(configuration.letter_spacing)),
    );
    set_option(
        "scrollback",
        JsValue::from_f64(f64::from(configuration.scrollback)),
    );
    set_option(
        "smoothScrollDuration",
        JsValue::from_f64(f64::from(configuration.smooth_scroll_duration_milliseconds)),
    );
    set_option("allowProposedApi", JsValue::TRUE);

    let theme = js_sys::Object::new();
    let set_theme_color = |key: &str, value: &str| {
        let _ = js_sys::Reflect::set(&theme, &JsValue::from_str(key), &JsValue::from_str(value));
    };
    set_theme_color("background", &configuration.theme.background);
    set_theme_color("foreground", &configuration.theme.foreground);
    set_theme_color("cursor", &configuration.theme.cursor);
    set_theme_color("cursorAccent", &configuration.theme.cursor_accent);
    set_theme_color(
        "selectionBackground",
        &configuration.theme.selection_background,
    );
    for (key, value) in ANSI_KEYS.iter().zip(configuration.theme.ansi.iter()) {
        set_theme_color(key, value);
    }
    set_option("theme", theme.into());

    options.into()
}

fn handle_xterm_data(
    data: &JsValue,
    verbatim_input_active: &Cell<bool>,
    input_handler: &dyn Fn(TerminalInput),
) {
    let Some(text) = data.as_string() else {
        return;
    };
    let input = if verbatim_input_active.get() {
        TerminalInput::Verbatim(text.into_bytes())
    } else {
        TerminalInput::from_xterm_data(text)
    };
    input_handler(input);
}

fn clear_completed_composition(
    composition_active: &Cell<bool>,
    terminal_helper_textarea: &RefCell<Option<web_sys::HtmlTextAreaElement>>,
) {
    if !composition_active.get()
        && let Some(textarea) = terminal_helper_textarea.borrow().as_ref()
    {
        textarea.set_value("");
    }
}

fn renderer_key_event(event: &web_sys::KeyboardEvent) -> TerminalRendererKeyEvent {
    if event.key() != "Backspace" {
        return TerminalRendererKeyEvent::NonBackspacePressed;
    }
    let kind = if event.repeat() {
        TerminalBackspaceKeyPressKind::NativeRepeat
    } else {
        TerminalBackspaceKeyPressKind::Initial
    };
    TerminalRendererKeyEvent::Backspace(TerminalBackspaceKeyEvent::Pressed { kind })
}

fn handle_custom_key_event(
    key_event_handler: &dyn Fn(TerminalRendererKeyEvent),
    event: &web_sys::KeyboardEvent,
) -> bool {
    if event.type_() == "keyup" && event.key() == "Backspace" {
        key_event_handler(TerminalRendererKeyEvent::Backspace(
            TerminalBackspaceKeyEvent::Released,
        ));
    }
    true
}

fn remove_event_listener(
    textarea: &web_sys::HtmlTextAreaElement,
    event_name: &str,
    callback: Option<EventClosure>,
) {
    if let Some(callback) = callback {
        let _ = textarea
            .remove_event_listener_with_callback(event_name, callback.as_ref().unchecked_ref());
    }
}

fn remove_composition_listeners(
    textarea: &web_sys::HtmlTextAreaElement,
    start_callback: Option<EventClosure>,
    end_callback: Option<EventClosure>,
) {
    remove_event_listener(textarea, "compositionstart", start_callback);
    remove_event_listener(textarea, "compositionend", end_callback);
}

impl TerminalRenderer for XtermRenderer {
    fn mount(&self, node: &web_sys::Element) {
        self.terminal.open(node);
        self.expose_terminal(node);
        self.fit.fit();
        self.track_helper_textarea(node);
    }

    fn focus(&self) {
        self.terminal.focus();
    }

    fn blur(&self) {
        self.terminal.blur();
    }

    fn write(&self, bytes: &js_sys::Uint8Array) {
        self.terminal.write(bytes);
    }

    fn paste(&self, text: &str) {
        // xterm dispatches paste data synchronously; mark it so one character remains verbatim.
        self.verbatim_input_active.set(true);
        self.terminal.paste(text);
        self.verbatim_input_active.set(false);
    }

    fn on_input(&self, input_handler: Box<dyn Fn(TerminalInput) + 'static>) {
        let terminal_helper_textarea = Rc::clone(&self.terminal_helper_textarea);
        let composition_active = Rc::clone(&self.composition_active);
        let verbatim_input_active = Rc::clone(&self.verbatim_input_active);
        let closure = Closure::wrap(Box::new(move |data: JsValue| {
            handle_xterm_data(&data, &verbatim_input_active, input_handler.as_ref());
            // Keep completed text out of the next mobile-keyboard input frame.
            clear_completed_composition(&composition_active, &terminal_helper_textarea);
        }) as Box<dyn FnMut(JsValue)>);
        self.terminal.on_data(&closure);
        *self.input_callback.borrow_mut() = Some(closure);
    }

    // iOS may emit one Backspace event for both a tap and a software-key hold.
    fn on_key_event(&self, key_event_handler: Box<dyn Fn(TerminalRendererKeyEvent) + 'static>) {
        let key_event_handler: Rc<dyn Fn(TerminalRendererKeyEvent)> = Rc::from(key_event_handler);
        let pressed_handler = Rc::clone(&key_event_handler);
        let key_callback = Closure::wrap(Box::new(move |event: XtermKeyEvent| {
            let dom_event = event.dom_event();
            pressed_handler(renderer_key_event(&dom_event));
        }) as Box<dyn FnMut(XtermKeyEvent)>);
        self.terminal.on_key(&key_callback);
        *self.key_callback.borrow_mut() = Some(key_callback);

        let custom_key_event_callback =
            Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| -> bool {
                handle_custom_key_event(key_event_handler.as_ref(), &event)
            })
                as Box<dyn FnMut(web_sys::KeyboardEvent) -> bool>);
        self.terminal
            .attach_custom_key_event_handler(&custom_key_event_callback);
        *self.custom_key_event_callback.borrow_mut() = Some(custom_key_event_callback);
    }

    fn fit(&self) -> (u16, u16) {
        self.fit.fit();
        // FitAddon preserves scroll offset; pin to the live screen after row-count changes.
        self.terminal.scroll_to_bottom();
        (self.terminal.cols(), self.terminal.rows())
    }

    fn reconcile_after_resume(&self) -> (u16, u16) {
        self.fit.fit();
        let rows = self.terminal.rows();
        if rows > 0 {
            self.terminal.refresh(0, rows - 1);
        }
        self.terminal.clear_texture_atlas();
        self.terminal.scroll_to_bottom();
        (self.terminal.cols(), rows)
    }

    fn scroll_lines(&self, lines: i32) {
        self.terminal.scroll_lines(lines);
    }

    fn mouse_tracking(&self) -> MouseTracking {
        // The proposed modes API reports `none` until a program enables mouse tracking.
        let mode = js_sys::Reflect::get(
            &self.terminal.modes(),
            &JsValue::from_str("mouseTrackingMode"),
        )
        .ok()
        .and_then(|m| m.as_string());
        match mode.as_deref() {
            Some("none") | None => MouseTracking::Inactive,
            Some(_) => MouseTracking::Active,
        }
    }

    fn dims(&self) -> (u16, u16) {
        (self.terminal.cols(), self.terminal.rows())
    }

    fn select(&self, column: u32, row: u32, length: u32) {
        self.terminal.select(column, row, length);
    }

    fn selection_text(&self) -> String {
        self.terminal.get_selection()
    }

    fn clear_selection(&self) {
        self.terminal.clear_selection();
    }

    fn viewport_y(&self) -> u32 {
        self.terminal.buffer().active().viewport_y()
    }

    fn dispose(&self) {
        // Remove browser listeners before dropping their callback trampolines.
        if let Some(textarea) = self.terminal_helper_textarea.borrow_mut().take() {
            remove_composition_listeners(
                &textarea,
                self.composition_start_callback.borrow_mut().take(),
                self.composition_end_callback.borrow_mut().take(),
            );
        }
        if let Some(node) = self.terminal_host.borrow_mut().take() {
            let _ = js_sys::Reflect::set(
                &node,
                &JsValue::from_str(TERMINAL_HOST_PROPERTY),
                &JsValue::UNDEFINED,
            );
        }
        self.terminal.dispose();
        self.input_callback.borrow_mut().take();
        self.key_callback.borrow_mut().take();
        self.custom_key_event_callback.borrow_mut().take();
    }
}
