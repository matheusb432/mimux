//! xterm.js adapter for [`super::TerminalRenderer`].
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use wasm_bindgen::{JsCast, prelude::*};

use super::{
    super::super::terminal_model::MouseTracking,
    terminal_renderer_contract::{TerminalRenderer, TerminalRendererConfig},
};

type JsValueClosure = Closure<dyn FnMut(JsValue)>;
type EventClosure = Closure<dyn FnMut(web_sys::Event)>;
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

    // xterm parses writes asynchronously, so callers must provide an owned JS array.
    #[wasm_bindgen(method)]
    fn write(this: &Xterm, data: &js_sys::Uint8Array);

    #[wasm_bindgen(method, js_name = onData)]
    fn on_data(this: &Xterm, cb: &Closure<dyn FnMut(JsValue)>);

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
    // xterm retains only the JavaScript callback reference.
    input_callback: RefCell<Option<JsValueClosure>>,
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
            input_callback: RefCell::new(None),
            terminal_helper_textarea: Rc::new(RefCell::new(None)),
            composition_active: Rc::new(Cell::new(false)),
            composition_start_callback: RefCell::new(None),
            composition_end_callback: RefCell::new(None),
        }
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

impl TerminalRenderer for XtermRenderer {
    fn mount(&self, node: &web_sys::Element) {
        self.terminal.open(node);
        self.fit.fit();
        self.track_helper_textarea(node);
    }

    fn focus(&self) {
        self.terminal.focus();
    }

    fn write(&self, bytes: &[u8]) {
        // A WASM-memory view may change before xterm's asynchronous parser reads it.
        let bytes_length =
            u32::try_from(bytes.len()).expect("PTY frame length fits a JS Uint8Array");
        let byte_array = js_sys::Uint8Array::new_with_length(bytes_length);
        byte_array.copy_from(bytes);
        self.terminal.write(&byte_array);
    }

    fn on_input(&self, input_handler: Box<dyn Fn(Vec<u8>) + 'static>) {
        let terminal_helper_textarea = Rc::clone(&self.terminal_helper_textarea);
        let composition_active = Rc::clone(&self.composition_active);
        let closure = Closure::wrap(Box::new(move |data: JsValue| {
            if let Some(text) = data.as_string() {
                input_handler(text.into_bytes());
            }
            // Keep completed text out of the next mobile-keyboard input frame.
            if !composition_active.get()
                && let Some(textarea) = terminal_helper_textarea.borrow().as_ref()
            {
                textarea.set_value("");
            }
        }) as Box<dyn FnMut(JsValue)>);
        self.terminal.on_data(&closure);
        *self.input_callback.borrow_mut() = Some(closure);
    }

    fn fit(&self) -> (u16, u16) {
        self.fit.fit();
        // FitAddon preserves scroll offset; pin to the live screen after row-count changes.
        self.terminal.scroll_to_bottom();
        (self.terminal.cols(), self.terminal.rows())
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
            if let Some(callback) = self.composition_start_callback.borrow_mut().take() {
                let _ = textarea.remove_event_listener_with_callback(
                    "compositionstart",
                    callback.as_ref().unchecked_ref(),
                );
            }
            if let Some(callback) = self.composition_end_callback.borrow_mut().take() {
                let _ = textarea.remove_event_listener_with_callback(
                    "compositionend",
                    callback.as_ref().unchecked_ref(),
                );
            }
        }
        self.terminal.dispose();
        self.input_callback.borrow_mut().take();
    }
}
