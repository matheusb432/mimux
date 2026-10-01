//! xterm.js adapter for [`TerminalRenderer`].

mod textarea_input;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use wasm_bindgen::prelude::*;

use super::{
    super::super::terminal_model::{
        terminal_input::{TerminalInput, TerminalKey},
        terminal_pointer_input::MouseTracking,
    },
    terminal_renderer_contract::{TerminalRenderer, TerminalRendererConfig},
};

type JsValueClosure = Closure<dyn FnMut(JsValue)>;
type CustomKeyEventClosure = Closure<dyn FnMut(web_sys::KeyboardEvent) -> bool>;

#[derive(Clone, Copy)]
enum InputSource {
    Xterm,
    Paste,
    NativeBackspace,
}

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
    #[derive(Clone)]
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
    fn write(this: &Xterm, data: &js_sys::Uint8Array, callback: &js_sys::Function);

    #[wasm_bindgen(method)]
    fn paste(this: &Xterm, data: &str);

    #[wasm_bindgen(method)]
    fn input(this: &Xterm, data: &str, was_user_input: bool);

    #[wasm_bindgen(method, getter)]
    fn textarea(this: &Xterm) -> Option<web_sys::HtmlTextAreaElement>;

    #[wasm_bindgen(method, js_name = onData)]
    fn on_data(this: &Xterm, cb: &Closure<dyn FnMut(JsValue)>);

    #[wasm_bindgen(method, js_name = attachCustomKeyEventHandler)]
    fn attach_custom_key_event_handler(
        this: &Xterm,
        handler: &Closure<dyn FnMut(web_sys::KeyboardEvent) -> bool>,
    );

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

    #[wasm_bindgen(method, js_name = onWriteParsed)]
    fn on_write_parsed(this: &Xterm, callback: &Closure<dyn FnMut()>);

    #[wasm_bindgen(method, js_name = onResize)]
    fn on_resize(this: &Xterm, callback: &JsValueClosure);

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

struct XtermLayout {
    terminal: Xterm,
    fit: FitAddon,
    host: RefCell<Option<web_sys::Element>>,
    writes_pending: Cell<usize>,
    fit_pending: Cell<bool>,
}

impl XtermLayout {
    fn fit(&self) {
        self.fit_pending.set(true);
        self.flush();
    }

    fn flush(&self) {
        if self.writes_pending.get() != 0 || !self.fit_pending.replace(false) {
            return;
        }
        let host = self.host.borrow();
        let Some(host) = host.as_ref() else {
            return;
        };
        if host
            .owner_document()
            .is_none_or(|document| document.hidden())
        {
            return;
        }
        let bounds = host.get_bounding_client_rect();
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return;
        }
        self.fit.fit();
        // Resizing can remeasure the font after FitAddon has chosen rows and columns.
        // Fit once more using the updated cell size before repainting.
        self.fit.fit();
        self.terminal.refresh(0, self.terminal.rows() - 1);
        self.terminal.scroll_to_bottom();
    }
}

struct XtermInstance {
    terminal: Xterm,
    layout: Rc<XtermLayout>,
    write_complete: js_sys::Function,
    write_parsed: RefCell<Option<Closure<dyn FnMut()>>>,
    resize_callback: RefCell<Option<JsValueClosure>>,
    // xterm retains only the JavaScript callback reference.
    input_callback: RefCell<Option<JsValueClosure>>,
    input_source: Rc<Cell<InputSource>>,
    custom_key_event_callback: RefCell<Option<CustomKeyEventClosure>>,
    textarea_input: RefCell<Option<Rc<textarea_input::TextareaInput>>>,
}

impl XtermInstance {
    fn new(configuration: &TerminalRendererConfig, dimensions: Option<(u16, u16)>) -> Self {
        let options = build_options(configuration);
        if let Some((columns, rows)) = dimensions {
            let _ = js_sys::Reflect::set(
                &options,
                &JsValue::from_str("cols"),
                &JsValue::from(columns),
            );
            let _ =
                js_sys::Reflect::set(&options, &JsValue::from_str("rows"), &JsValue::from(rows));
        }
        let terminal = Xterm::new_with_options(&options);
        let fit = FitAddon::new();
        terminal.load_addon(fit.as_ref());
        let layout = Rc::new(XtermLayout {
            terminal: terminal.clone(),
            fit,
            host: RefCell::new(None),
            writes_pending: Cell::new(0),
            fit_pending: Cell::new(false),
        });
        let weak_layout = Rc::downgrade(&layout);
        // Disposed xterm instances can still finish queued writes; JavaScript owns this callback.
        let write_complete = Closure::<dyn FnMut()>::new(move || {
            if let Some(layout) = weak_layout.upgrade() {
                layout.writes_pending.set(layout.writes_pending.get() - 1);
            }
        })
        .into_js_value()
        .unchecked_into();
        let weak_layout = Rc::downgrade(&layout);
        let write_parsed = Closure::<dyn FnMut()>::new(move || {
            if let Some(layout) = weak_layout.upgrade() {
                layout.flush();
            }
        });
        terminal.on_write_parsed(&write_parsed);
        Self {
            terminal,
            layout,
            write_complete,
            write_parsed: RefCell::new(Some(write_parsed)),
            resize_callback: RefCell::new(None),
            input_callback: RefCell::new(None),
            input_source: Rc::new(Cell::new(InputSource::Xterm)),
            custom_key_event_callback: RefCell::new(None),
            textarea_input: RefCell::new(None),
        }
    }

    fn expose_terminal(&self, node: &web_sys::Element) {
        let _ = js_sys::Reflect::set(
            node,
            &JsValue::from_str(TERMINAL_HOST_PROPERTY),
            self.terminal.as_ref(),
        );
        *self.layout.host.borrow_mut() = Some(node.clone());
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

    let touch_pointer = web_sys::window()
        .and_then(|window| window.match_media("(pointer: coarse)").ok().flatten())
        .is_some_and(|query| query.matches());
    if touch_pointer {
        // xterm and FitAddon share this width; zero falls back to the 14px desktop gutter.
        let overview_ruler = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &overview_ruler,
            &JsValue::from_str("width"),
            &JsValue::from(2),
        );
        set_option("overviewRuler", overview_ruler.into());
    }

    let theme = js_sys::Object::new();
    let set_theme_color = |key: &str, value: &str| {
        let _ = js_sys::Reflect::set(&theme, &JsValue::from_str(key), &JsValue::from_str(value));
    };
    set_theme_color("background", &configuration.theme.background);
    set_theme_color("foreground", &configuration.theme.foreground);
    set_theme_color("cursor", &configuration.theme.cursor);
    set_theme_color("cursorAccent", &configuration.theme.cursor_accent);
    set_theme_color("overviewRulerBorder", "#00000000");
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
    input_source: InputSource,
    input_handler: &dyn Fn(TerminalInput),
) {
    let Some(text) = data.as_string() else {
        return;
    };
    let input = match input_source {
        InputSource::Xterm => TerminalInput::from_xterm_data(text),
        InputSource::Paste => TerminalInput::Verbatim(text.into_bytes()),
        InputSource::NativeBackspace => TerminalInput::Key(TerminalKey::Backspace),
    };
    input_handler(input);
}

impl XtermInstance {
    fn mount(&self, node: &web_sys::Element) {
        self.mount_preserving_dimensions(node);
        self.layout.fit();
    }

    fn mount_preserving_dimensions(&self, node: &web_sys::Element) {
        self.terminal.open(node);
        self.expose_terminal(node);
    }

    fn focus(&self) {
        self.terminal.focus();
    }

    fn blur(&self) {
        self.terminal.blur();
    }

    fn write(&self, bytes: &js_sys::Uint8Array) {
        self.layout
            .writes_pending
            .set(self.layout.writes_pending.get() + 1);
        self.terminal.write(bytes, &self.write_complete);
    }

    fn paste(&self, text: &str) {
        // xterm dispatches paste data synchronously; mark it so one character remains verbatim.
        let previous = self.input_source.replace(InputSource::Paste);
        self.terminal.paste(text);
        self.input_source.set(previous);
    }

    fn on_input(&self, input_handler: Box<dyn Fn(TerminalInput) + 'static>) {
        let input_handler: Rc<dyn Fn(TerminalInput)> = Rc::from(input_handler);
        let terminal = self.terminal.clone();
        let input_source = Rc::clone(&self.input_source);
        let send_backspace = Rc::new(move || {
            let previous = input_source.replace(InputSource::NativeBackspace);
            // xterm's user-input path restores scroll position and clears terminal selection.
            terminal.input("\u{7f}", true);
            input_source.set(previous);
        });
        let textarea_input = self
            .terminal
            .textarea()
            .map(|textarea| Rc::new(textarea_input::TextareaInput::new(textarea, send_backspace)));
        self.textarea_input.borrow_mut().clone_from(&textarea_input);

        let keyboard_input = textarea_input.clone();
        let custom_key_event_callback =
            Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| -> bool {
                keyboard_input
                    .as_ref()
                    .is_none_or(|input| input.allows_xterm_key_event(&event))
            })
                as Box<dyn FnMut(web_sys::KeyboardEvent) -> bool>);
        self.terminal
            .attach_custom_key_event_handler(&custom_key_event_callback);
        *self.custom_key_event_callback.borrow_mut() = Some(custom_key_event_callback);

        let input_source = Rc::clone(&self.input_source);
        let closure = Closure::wrap(Box::new(move |data: JsValue| {
            handle_xterm_data(&data, input_source.get(), input_handler.as_ref());
            if let Some(input) = &textarea_input {
                input.after_xterm_input();
            }
        }) as Box<dyn FnMut(JsValue)>);
        self.terminal.on_data(&closure);
        *self.input_callback.borrow_mut() = Some(closure);
    }

    fn on_resize(&self, handler: Rc<dyn Fn(u16, u16)>) {
        let terminal = self.terminal.clone();
        let callback = JsValueClosure::new(move |_| handler(terminal.cols(), terminal.rows()));
        self.terminal.on_resize(&callback);
        *self.resize_callback.borrow_mut() = Some(callback);
    }

    fn fit(&self) {
        self.layout.fit();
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
        if let Some(node) = self.layout.host.borrow_mut().take() {
            let _ = js_sys::Reflect::set(
                &node,
                &JsValue::from_str(TERMINAL_HOST_PROPERTY),
                &JsValue::UNDEFINED,
            );
        }
        self.layout.fit_pending.set(false);
        self.terminal.dispose();
        self.write_parsed.borrow_mut().take();
        self.resize_callback.borrow_mut().take();
        self.input_callback.borrow_mut().take();
        self.custom_key_event_callback.borrow_mut().take();
        self.textarea_input.borrow_mut().take();
    }
}

type TerminalInputHandler = Rc<dyn Fn(TerminalInput)>;
type TerminalResizeHandler = Rc<dyn Fn(u16, u16)>;

pub struct XtermRenderer {
    instance: RefCell<XtermInstance>,
    configuration: TerminalRendererConfig,
    input_handler: RefCell<Option<TerminalInputHandler>>,
    resize_handler: RefCell<Option<TerminalResizeHandler>>,
}

impl XtermRenderer {
    pub fn new(configuration: &TerminalRendererConfig) -> Self {
        Self {
            instance: RefCell::new(XtermInstance::new(configuration, None)),
            configuration: configuration.clone(),
            input_handler: RefCell::new(None),
            resize_handler: RefCell::new(None),
        }
    }
}

impl TerminalRenderer for XtermRenderer {
    fn start_fresh_stream(&self) {
        let mut instance = self.instance.borrow_mut();
        let Some(host) = instance.layout.host.borrow().clone() else {
            return;
        };
        let focused = host.owner_document().is_some_and(|document| {
            !document.hidden()
                && document.active_element().is_some_and(|active| {
                    instance
                        .terminal
                        .textarea()
                        .is_some_and(|textarea| active == textarea.into())
                })
        });
        let dimensions = instance.dims();
        instance.dispose();
        let replacement = XtermInstance::new(&self.configuration, Some(dimensions));
        replacement.mount_preserving_dimensions(&host);
        if let Some(handler) = self.input_handler.borrow().clone() {
            replacement.on_input(Box::new(move |input| handler(input)));
        }
        if let Some(handler) = self.resize_handler.borrow().clone() {
            replacement.on_resize(handler);
        }
        *instance = replacement;
        if focused {
            instance.focus();
        }
    }

    fn mount(&self, node: &web_sys::Element) {
        self.instance.borrow().mount(node);
    }
    fn focus(&self) {
        self.instance.borrow().focus();
    }
    fn blur(&self) {
        self.instance.borrow().blur();
    }
    fn write(&self, bytes: &js_sys::Uint8Array) {
        self.instance.borrow().write(bytes);
    }
    fn paste(&self, text: &str) {
        self.instance.borrow().paste(text);
    }
    fn on_input(&self, handler: Box<dyn Fn(TerminalInput) + 'static>) {
        let handler: TerminalInputHandler = Rc::from(handler);
        *self.input_handler.borrow_mut() = Some(Rc::clone(&handler));
        self.instance
            .borrow()
            .on_input(Box::new(move |input| handler(input)));
    }
    fn on_resize(&self, handler: Rc<dyn Fn(u16, u16)>) {
        *self.resize_handler.borrow_mut() = Some(Rc::clone(&handler));
        self.instance.borrow().on_resize(handler);
    }
    fn fit(&self) {
        self.instance.borrow().fit();
    }

    fn cancel_pending_fit(&self) {
        self.instance.borrow().layout.fit_pending.set(false);
    }
    fn scroll_lines(&self, lines: i32) {
        self.instance.borrow().scroll_lines(lines);
    }
    fn mouse_tracking(&self) -> MouseTracking {
        self.instance.borrow().mouse_tracking()
    }
    fn dims(&self) -> (u16, u16) {
        self.instance.borrow().dims()
    }
    fn select(&self, column: u32, row: u32, length: u32) {
        self.instance.borrow().select(column, row, length);
    }
    fn selection_text(&self) -> String {
        self.instance.borrow().selection_text()
    }
    fn clear_selection(&self) {
        self.instance.borrow().clear_selection();
    }
    fn viewport_y(&self) -> u32 {
        self.instance.borrow().viewport_y()
    }
    fn dispose(&self) {
        self.instance.borrow().dispose();
        self.input_handler.borrow_mut().take();
        self.resize_handler.borrow_mut().take();
    }
}
