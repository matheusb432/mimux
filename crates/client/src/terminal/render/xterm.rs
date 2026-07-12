//! The ONLY module that names xterm.js. wasm-bindgen externs bind the minimal
//! surface the port needs; everything else stays Rust behind `TerminalRenderer`.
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
    // ── Terminal ──────────────────────────────────────────────────────────────
    #[wasm_bindgen(js_name = Terminal)]
    type Xterm;

    #[wasm_bindgen(constructor, js_class = "Terminal")]
    fn new_with_options(opts: &JsValue) -> Xterm;

    #[wasm_bindgen(method)]
    fn open(this: &Xterm, el: &web_sys::Element);

    #[wasm_bindgen(method)]
    fn focus(this: &Xterm);

    // xterm 5 write() accepts string | Uint8Array. We hand it an owned
    // JS-heap Uint8Array (see `TerminalRenderer::write` below) — never a
    // wasm-memory view, which xterm's async parser would read after the
    // bytes are overwritten.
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

    #[wasm_bindgen(method, js_name = scrollPages)]
    fn scroll_pages(this: &Xterm, page_count: i32);

    #[wasm_bindgen(method, js_name = scrollToBottom)]
    fn scroll_to_bottom(this: &Xterm);

    #[wasm_bindgen(method, js_name = scrollLines)]
    fn scroll_lines(this: &Xterm, amount: i32);

    #[wasm_bindgen(method, getter)]
    fn modes(this: &Xterm) -> JsValue;

    // ── FitAddon ──────────────────────────────────────────────────────────────
    // UMD global: window.FitAddon.FitAddon is the constructor class.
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
    // Keep the onData closure alive for the terminal's lifetime.
    on_data: RefCell<Option<JsValueClosure>>,
    // IME hygiene: xterm only clears its helper textarea on BLUR (plus
    // Enter/^C keydowns), and the keybar no longer blurs it — so committed
    // text would accumulate and become soft-keyboard context, turning clean
    // per-key input into batched/rewritten frames the sticky modifiers can't
    // apply to. `on_input` resets the field after each emission instead;
    // `composing` guards the reset while an IME composition is still being
    // read asynchronously by xterm's CompositionHelper.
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

    /// Locate xterm's helper textarea under the mounted host and start
    /// tracking IME composition state on it.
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

/// Translate `TerminalConfig` into the xterm.js `ITerminalOptions` object.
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
        // xterm.js retains the Uint8Array and parses it asynchronously. Passing
        // `&[u8]` marshals as a *view* into wasm linear memory, which the next
        // PTY frame's allocation overwrites before xterm reads it — rendering
        // garbled output (SSH-0032). Hand over a JS-heap-owned copy instead.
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
            // Emission done — reset the IME surface so the next keystroke
            // starts from an empty field (see the field comment on `helper`).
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
        // FitAddon reflows rows/cols but leaves the viewport's scroll offset
        // untouched. When rows shrink (e.g. the soft keyboard opening shrinks
        // the container), the row the cursor is on can end up pushed into
        // scrollback, below the fold — pin back to the live screen so the
        // line being typed stays visible.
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
        // `modes.mouseTrackingMode` is `"none"` until a program (vim, less,
        // htop, zellij) enables tracking. `allowProposedApi` is already set.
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

    fn dispose(&self) {
        // Remove while the closures' trampolines are still alive, then drop.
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
