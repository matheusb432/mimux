//! xterm.js adapter for [`super::TerminalRenderer`].
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use wasm_bindgen::{JsCast, prelude::*};

use super::{TerminalConfig, TerminalRenderer};
use crate::input::mouse::MouseTracking;

type JsValueClosure = Closure<dyn FnMut(JsValue)>;
type EventClosure = Closure<dyn FnMut(web_sys::Event)>;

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

    #[wasm_bindgen(method, js_name = scrollPages)]
    fn scroll_pages(this: &Xterm, page_count: i32);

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
    term: Xterm,
    fit: FitAddon,
    // xterm retains only the JavaScript callback reference.
    on_data: RefCell<Option<JsValueClosure>>,
    // Clear committed text so mobile keyboards cannot rewrite it into later input frames.
    // Composition state prevents clearing while xterm still reads an active IME sequence.
    helper: Rc<RefCell<Option<web_sys::HtmlTextAreaElement>>>,
    composing: Rc<Cell<bool>>,
    comp_start: RefCell<Option<EventClosure>>,
    comp_end: RefCell<Option<EventClosure>>,
}

impl XtermRenderer {
    pub fn new(cfg: &TerminalConfig) -> Self {
        let term = Xterm::new_with_options(&build_options(cfg));
        let fit = FitAddon::new();
        term.load_addon(fit.as_ref());
        Self {
            term,
            fit,
            on_data: RefCell::new(None),
            helper: Rc::new(RefCell::new(None)),
            composing: Rc::new(Cell::new(false)),
            comp_start: RefCell::new(None),
            comp_end: RefCell::new(None),
        }
    }

    /// Locates xterm's helper textarea and tracks IME composition state.
    fn track_helper_textarea(&self, node: &web_sys::Element) {
        let Ok(Some(el)) = node.query_selector(".xterm-helper-textarea") else {
            return;
        };
        let Ok(ta) = el.dyn_into::<web_sys::HtmlTextAreaElement>() else {
            return;
        };
        let composing = Rc::clone(&self.composing);
        let start = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| composing.set(true));
        let composing = Rc::clone(&self.composing);
        let end = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| composing.set(false));
        let _ =
            ta.add_event_listener_with_callback("compositionstart", start.as_ref().unchecked_ref());
        let _ = ta.add_event_listener_with_callback("compositionend", end.as_ref().unchecked_ref());
        *self.comp_start.borrow_mut() = Some(start);
        *self.comp_end.borrow_mut() = Some(end);
        *self.helper.borrow_mut() = Some(ta);
    }
}

/// Translates renderer configuration into xterm options.
fn build_options(cfg: &TerminalConfig) -> JsValue {
    let o = js_sys::Object::new();
    let set = |k: &str, v: JsValue| {
        let _ = js_sys::Reflect::set(&o, &JsValue::from_str(k), &v);
    };
    set("fontFamily", JsValue::from_str(&cfg.font_family));
    set("fontSize", JsValue::from_f64(f64::from(cfg.font_size)));
    set("fontWeight", JsValue::from_str(&cfg.font_weight));
    set("fontWeightBold", JsValue::from_str(&cfg.font_weight_bold));
    set("lineHeight", JsValue::from_f64(f64::from(cfg.line_height)));
    set(
        "letterSpacing",
        JsValue::from_f64(f64::from(cfg.letter_spacing)),
    );
    set("scrollback", JsValue::from_f64(f64::from(cfg.scrollback)));
    set("allowProposedApi", JsValue::TRUE);

    let theme = js_sys::Object::new();
    let tset = |k: &str, v: &str| {
        let _ = js_sys::Reflect::set(&theme, &JsValue::from_str(k), &JsValue::from_str(v));
    };
    tset("background", &cfg.theme.background);
    tset("foreground", &cfg.theme.foreground);
    tset("cursor", &cfg.theme.cursor);
    tset("cursorAccent", &cfg.theme.cursor_accent);
    tset("selectionBackground", &cfg.theme.selection_background);
    if let Some(ansi) = &cfg.theme.ansi {
        const KEYS: [&str; 16] = [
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
        for (k, v) in KEYS.iter().zip(ansi.iter()) {
            tset(k, v);
        }
    }
    set("theme", theme.into());

    o.into()
}

impl TerminalRenderer for XtermRenderer {
    fn mount(&self, node: &web_sys::Element) {
        self.term.open(node);
        self.fit.fit();
        self.track_helper_textarea(node);
    }

    fn focus(&self) {
        self.term.focus();
    }

    fn write(&self, bytes: &[u8]) {
        // A WASM-memory view may change before xterm's asynchronous parser reads it.
        let len = u32::try_from(bytes.len()).expect("PTY frame length fits a JS Uint8Array");
        let arr = js_sys::Uint8Array::new_with_length(len);
        arr.copy_from(bytes);
        self.term.write(&arr);
    }

    fn on_input(&self, cb: Box<dyn Fn(Vec<u8>) + 'static>) {
        let helper = Rc::clone(&self.helper);
        let composing = Rc::clone(&self.composing);
        let closure = Closure::wrap(Box::new(move |data: JsValue| {
            if let Some(s) = data.as_string() {
                cb(s.into_bytes());
            }
            // Keep completed text out of the next mobile-keyboard input frame.
            if !composing.get()
                && let Some(ta) = helper.borrow().as_ref()
            {
                ta.set_value("");
            }
        }) as Box<dyn FnMut(JsValue)>);
        self.term.on_data(&closure);
        *self.on_data.borrow_mut() = Some(closure);
    }

    fn fit(&self) -> (u16, u16) {
        self.fit.fit();
        // FitAddon preserves scroll offset; pin to the live screen after row-count changes.
        self.term.scroll_to_bottom();
        (self.term.cols(), self.term.rows())
    }

    fn scroll_pages(&self, delta: i32) {
        self.term.scroll_pages(delta);
    }

    fn scroll_lines(&self, lines: i32) {
        self.term.scroll_lines(lines);
    }

    fn mouse_tracking(&self) -> MouseTracking {
        // The proposed modes API reports `none` until a program enables mouse tracking.
        let mode =
            js_sys::Reflect::get(&self.term.modes(), &JsValue::from_str("mouseTrackingMode"))
                .ok()
                .and_then(|m| m.as_string());
        match mode.as_deref() {
            Some("none") | None => MouseTracking::Inactive,
            Some(_) => MouseTracking::Active,
        }
    }

    fn dims(&self) -> (u16, u16) {
        (self.term.cols(), self.term.rows())
    }

    fn select(&self, column: u32, row: u32, length: u32) {
        self.term.select(column, row, length);
    }

    fn selection_text(&self) -> String {
        self.term.get_selection()
    }

    fn clear_selection(&self) {
        self.term.clear_selection();
    }

    fn viewport_y(&self) -> u32 {
        self.term.buffer().active().viewport_y()
    }

    fn dispose(&self) {
        // Remove browser listeners before dropping their callback trampolines.
        if let Some(ta) = self.helper.borrow_mut().take() {
            if let Some(c) = self.comp_start.borrow_mut().take() {
                let _ = ta.remove_event_listener_with_callback(
                    "compositionstart",
                    c.as_ref().unchecked_ref(),
                );
            }
            if let Some(c) = self.comp_end.borrow_mut().take() {
                let _ = ta.remove_event_listener_with_callback(
                    "compositionend",
                    c.as_ref().unchecked_ref(),
                );
            }
        }
        self.term.dispose();
        self.on_data.borrow_mut().take();
    }
}
