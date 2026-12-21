//! xterm.js adapter for [`TerminalRenderer`].

mod repaint_buffer;
mod textarea_input;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gloo_timers::callback::Timeout;
use js_sys::Uint8Array;
use mimux_models::{TerminalNamedKey, terminal::TerminalRowCells};
use mimux_wire::terminal::{
    TerminalDimensions,
    input::{TerminalInput, TerminalKey},
};
use num_traits::ToPrimitive;
use wasm_bindgen::prelude::*;

use super::{
    super::super::terminal_model::{
        terminal_cursor_block::{TerminalCursorBlock, TerminalScreenLayout, TerminalScreenModes},
        terminal_path::{TerminalScreenRow, row_cell_text},
        terminal_pointer_input::MouseTracking,
        terminal_selection::{
            TerminalBufferCell, TerminalSelectionEndpoints, TerminalSelectionRange,
            to_xterm_selection,
        },
    },
    terminal_renderer_contract::{TerminalFitRows, TerminalRenderer, TerminalRendererConfig},
};
use crate::shared::keyboard_viewport::SoftwareKeyboardShowing;

type JsValueClosure = Closure<dyn FnMut(JsValue)>;
type CustomKeyEventClosure = Closure<dyn FnMut(web_sys::KeyboardEvent) -> bool>;
type TerminalFitHandler = Rc<dyn Fn(u16, u16)>;

#[derive(Clone, Copy)]
enum InputSource {
    Xterm,
    Paste,
    NativeBackspace,
}

const TERMINAL_HOST_PROPERTY: &str = "__mimuxTerminal";
const ROWS_PROPERTY: &str = "--terminal-rows";
const CURSOR_ROW_PROPERTY: &str = "--terminal-cursor-row";
const CURSOR_BLOCK_END_ROW_PROPERTY: &str = "--terminal-cursor-block-end-row";
const CURSOR_VISIBILITY_MODE: f64 = 25.0;
const ALTERNATE_BUFFER_KIND: &str = "alternate";
const REPAINT_HOLD_MS_MAX: u32 = 800;
const REPAINT_HOLD_QUIET_MS: u32 = 150;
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

    #[wasm_bindgen(method, getter)]
    fn element(this: &Xterm) -> Option<web_sys::HtmlElement>;

    #[wasm_bindgen(method)]
    fn resize(this: &Xterm, columns: u16, rows: u16);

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

    #[wasm_bindgen(method, js_name = getSelectionPosition)]
    fn get_selection_position(this: &Xterm) -> Option<XtermBufferRange>;

    type XtermBufferRange;

    #[wasm_bindgen(method, getter)]
    fn start(this: &XtermBufferRange) -> XtermBufferCellPosition;

    #[wasm_bindgen(method, getter)]
    fn end(this: &XtermBufferRange) -> XtermBufferCellPosition;

    type XtermBufferCellPosition;

    #[wasm_bindgen(method, getter)]
    fn x(this: &XtermBufferCellPosition) -> u32;

    #[wasm_bindgen(method, getter)]
    fn y(this: &XtermBufferCellPosition) -> u32;

    #[wasm_bindgen(method, js_name = clearSelection)]
    fn clear_selection(this: &Xterm);

    #[wasm_bindgen(method, js_name = hasSelection)]
    fn has_selection(this: &Xterm) -> bool;

    #[wasm_bindgen(method, getter)]
    fn buffer(this: &Xterm) -> XtermBufferNamespace;

    type XtermBufferNamespace;

    #[wasm_bindgen(method, getter)]
    fn active(this: &XtermBufferNamespace) -> XtermBuffer;

    type XtermBuffer;

    #[wasm_bindgen(method, getter, js_name = viewportY)]
    fn viewport_y(this: &XtermBuffer) -> u32;

    #[wasm_bindgen(method, getter, js_name = baseY)]
    fn base_y(this: &XtermBuffer) -> u32;

    #[wasm_bindgen(method, getter, js_name = cursorY)]
    fn cursor_y(this: &XtermBuffer) -> u16;

    #[wasm_bindgen(method, getter, js_name = type)]
    fn kind(this: &XtermBuffer) -> String;

    #[wasm_bindgen(method, js_name = getLine)]
    fn get_line(this: &XtermBuffer, y: u32) -> Option<XtermBufferLine>;

    type XtermBufferLine;

    #[wasm_bindgen(method, js_name = translateToString)]
    fn translate_to_string(this: &XtermBufferLine, trim_right: bool) -> String;

    #[wasm_bindgen(method, js_name = getCell)]
    fn get_cell(this: &XtermBufferLine, x: u32) -> Option<XtermBufferCell>;

    type XtermBufferCell;

    #[wasm_bindgen(method, js_name = getChars)]
    fn get_chars(this: &XtermBufferCell) -> String;

    #[wasm_bindgen(method, js_name = getWidth)]
    fn get_width(this: &XtermBufferCell) -> u32;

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

    #[wasm_bindgen(method, js_name = onSelectionChange)]
    fn on_selection_change(this: &Xterm, callback: &JsValueClosure);

    #[wasm_bindgen(method, js_name = onScroll)]
    fn on_scroll(this: &Xterm, callback: &JsValueClosure);

    #[wasm_bindgen(method, getter)]
    fn modes(this: &Xterm) -> JsValue;

    #[wasm_bindgen(method, getter)]
    fn parser(this: &Xterm) -> XtermParser;

    type XtermParser;

    // The returned disposables are dropped: the handlers live as long as the terminal.
    #[wasm_bindgen(method, js_name = registerCsiHandler)]
    fn register_csi_handler(
        this: &XtermParser,
        id: &JsValue,
        callback: &js_sys::Function,
    ) -> JsValue;

    #[wasm_bindgen(method, js_name = registerEscHandler)]
    fn register_esc_handler(
        this: &XtermParser,
        id: &JsValue,
        callback: &js_sys::Function,
    ) -> JsValue;

    type MimuxKittyImages;

    #[wasm_bindgen(constructor)]
    fn new() -> MimuxKittyImages;

    // The UMD bundle exposes the constructor as window.FitAddon.FitAddon. wasm-bindgen 0.2.130
    // fails to expand an imported type named like its `js_namespace`, so the Rust name differs.
    #[wasm_bindgen(js_namespace = FitAddon, js_name = FitAddon)]
    type XtermFitAddon;

    #[wasm_bindgen(constructor)]
    fn new() -> XtermFitAddon;

    #[wasm_bindgen(method, js_name = proposeDimensions)]
    fn propose_dimensions(this: &XtermFitAddon) -> Option<FitProposal>;

    type FitProposal;

    // NaN when xterm has not measured its cells.
    #[wasm_bindgen(method, getter, js_name = cols)]
    fn columns(this: &FitProposal) -> f64;

    #[wasm_bindgen(method, getter)]
    fn rows(this: &FitProposal) -> f64;

    // In the pinned xterm, onUserInput fires immediately before onData for
    // keystrokes and pastes. The public onData event omits that distinction.
    #[wasm_bindgen(method, getter, js_name = _core)]
    fn core(this: &Xterm) -> XtermCore;
    type XtermCore;
    #[wasm_bindgen(method, getter, js_name = coreService)]
    fn core_service(this: &XtermCore) -> XtermCoreService;
    type XtermCoreService;
    #[wasm_bindgen(method, js_name = onUserInput)]
    fn on_user_input(this: &XtermCoreService, callback: &Closure<dyn FnMut()>);
}

/// The row decision for one software keyboard showing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CoveredFit {
    showing: SoftwareKeyboardShowing,
    rows: CoveredRows,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CoveredRows {
    Keep { visible_rows: u16 },
    Fill,
}

struct RepaintHold {
    buffer: repaint_buffer::RepaintBuffer,
    _deadline: Timeout,
    quiet: Timeout,
}

/// Input callbacks registered with xterm; the textarea adapter attaches when xterm opens.
///
/// xterm retains only the JavaScript callback references.
struct XtermInput {
    textarea_input: Rc<RefCell<Option<textarea_input::TextareaInput>>>,
    send_backspace: Rc<dyn Fn()>,
    _user_input: Closure<dyn FnMut()>,
    _data_callback: JsValueClosure,
    _custom_key_event_callback: CustomKeyEventClosure,
}

struct XtermState {
    terminal: Xterm,
    fit: XtermFitAddon,
    host: RefCell<Option<web_sys::Element>>,
    opened: Cell<bool>,
    writes_pending: Cell<usize>,
    fit_rows_pending: Cell<Option<TerminalFitRows>>,
    preferred: Cell<(u16, u16)>,
    following: Cell<bool>,
    rows_known: Cell<bool>,
    covered_fit: Cell<Option<CoveredFit>>,
    cursor_shown: Rc<Cell<bool>>,
    cursor_block_shown: Cell<Option<(u16, TerminalCursorBlock)>>,
    fit_handler: RefCell<Option<TerminalFitHandler>>,
    repaint_hold: RefCell<Option<RepaintHold>>,
    // Disposed xterm instances can still finish queued writes; JavaScript owns this callback.
    write_complete: js_sys::Function,
    write_parsed: RefCell<Option<Closure<dyn FnMut()>>>,
    scrolled: RefCell<Option<JsValueClosure>>,
    selection_layout_callback: RefCell<Option<JsValueClosure>>,
    selection_layout_handler: RefCell<Option<Rc<dyn Fn()>>>,
    input: RefCell<Option<XtermInput>>,
    input_source: Rc<Cell<InputSource>>,
}

impl XtermState {
    fn new(terminal: Xterm, fit: XtermFitAddon, rows_known: bool) -> Rc<Self> {
        Rc::new_cyclic(|state: &Weak<Self>| {
            let write_complete = Self::write_complete_callback(state.clone());
            let write_parsed = Self::write_parsed_callback(state.clone());
            terminal.on_write_parsed(&write_parsed);
            let scrolled = Self::scrolled_callback(state.clone());
            terminal.on_scroll(&scrolled);
            let cursor_shown = Rc::new(Cell::new(true));
            track_cursor_visibility(&terminal.parser(), &cursor_shown);
            Self {
                preferred: Cell::new((terminal.cols(), terminal.rows())),
                following: Cell::new(false),
                terminal,
                fit,
                host: RefCell::new(None),
                opened: Cell::new(false),
                writes_pending: Cell::new(0),
                fit_rows_pending: Cell::new(None),
                rows_known: Cell::new(rows_known),
                covered_fit: Cell::new(None),
                cursor_shown,
                cursor_block_shown: Cell::new(None),
                fit_handler: RefCell::new(None),
                repaint_hold: RefCell::new(None),
                write_complete,
                write_parsed: RefCell::new(Some(write_parsed)),
                scrolled: RefCell::new(Some(scrolled)),
                selection_layout_callback: RefCell::new(None),
                selection_layout_handler: RefCell::new(None),
                input: RefCell::new(None),
                input_source: Rc::new(Cell::new(InputSource::Xterm)),
            }
        })
    }

    fn write_complete_callback(state: Weak<Self>) -> js_sys::Function {
        Closure::<dyn FnMut()>::new(move || {
            if let Some(state) = state.upgrade() {
                state.writes_pending.set(state.writes_pending.get() - 1);
            }
        })
        .into_js_value()
        .unchecked_into()
    }

    fn write_parsed_callback(state: Weak<Self>) -> Closure<dyn FnMut()> {
        Closure::<dyn FnMut()>::new(move || {
            if let Some(state) = state.upgrade() {
                state.flush();
                state.show_cursor_block();
            }
        })
    }

    fn scrolled_callback(state: Weak<Self>) -> JsValueClosure {
        JsValueClosure::new(move |_| {
            if let Some(state) = state.upgrade() {
                state.show_cursor_block();
            }
        })
    }

    fn fit(&self, rows: TerminalFitRows) {
        self.fit_rows_pending.set(Some(rows));
        self.flush();
    }

    /// Opens xterm on the first fit with layout so hidden hosts never measure glyphs.
    fn flush(&self) {
        if self.writes_pending.get() != 0 {
            return;
        }
        let Some(rows) = self.fit_rows_pending.take() else {
            return;
        };
        let Some(host) = self.laid_out_host() else {
            return;
        };
        if !self.opened.replace(true) {
            self.terminal.open(&host);
            self.attach_textarea_input();
        }
        let Some(proposal) = self.fit.propose_dimensions() else {
            return;
        };
        let (Some(columns), Some(mut rows_fit)) =
            (proposal.columns().to_u16(), proposal.rows().to_u16())
        else {
            return;
        };
        if self.keeps_rows(rows, &host) {
            rows_fit = self.preferred.get().1;
        }
        self.rows_known.set(true);
        self.preferred.set((columns, rows_fit));
        if self.following.get() {
            self.scale_grid();
        } else {
            self.apply_grid(columns, rows_fit);
        }
        self.terminal.refresh(0, self.terminal.rows() - 1);
        let fit_handler = self.fit_handler.borrow().clone();
        if let Some(fit_handler) = fit_handler {
            fit_handler(columns, rows_fit);
        }
        self.show_cursor_block();
    }

    fn apply_grid(&self, columns: u16, rows: u16) {
        if (columns, rows) != (self.terminal.cols(), self.terminal.rows()) {
            let buffer = self.terminal.buffer().active();
            let at_bottom = buffer.viewport_y() == buffer.base_y();
            self.terminal.resize(columns, rows);
            if at_bottom {
                // Remeasure xterm's scroll area after reflow before the next swipe.
                self.terminal.scroll_lines(-1);
                self.terminal.scroll_to_bottom();
            }
        }
        self.scale_grid();
    }

    fn scale_grid(&self) {
        let Some(element) = self.terminal.element() else {
            return;
        };
        let style = element.style();
        let (columns, rows) = self.preferred.get();
        let scale = (f64::from(columns) / f64::from(self.terminal.cols()))
            .min(f64::from(rows) / f64::from(self.terminal.rows()));
        if scale < 1.0 {
            let _ = style.set_property("scale", &scale.to_string());
            let _ = style.set_property("translate", "none");
        } else {
            let _ = style.remove_property("scale");
            let _ = style.remove_property("translate");
        }
    }

    fn follow_grid(self: &Rc<Self>, dimensions: TerminalDimensions) {
        self.following.set(true);
        // The pinned xterm flushes queued writes synchronously on resize.
        // Release our batch first so the new paint alone uses the new grid.
        self.release_repaint_hold();
        self.apply_grid(dimensions.columns(), dimensions.rows());
        self.hold_repaint();
    }

    fn keeps_rows(&self, rows: TerminalFitRows, host: &web_sys::Element) -> bool {
        let TerminalFitRows::Keep(showing) = rows else {
            self.covered_fit.set(None);
            return false;
        };
        let filling = self.covered_fit.get()
            == Some(CoveredFit {
                showing,
                rows: CoveredRows::Fill,
            });
        if filling || !self.rows_known.get() {
            return false;
        }
        let Some(visible_rows) = self.visible_rows(host) else {
            return true;
        };
        let keep = self.cursor_block().fits(self.screen_layout(), visible_rows);
        self.covered_fit.set(Some(CoveredFit {
            showing,
            rows: if keep {
                CoveredRows::Keep { visible_rows }
            } else {
                CoveredRows::Fill
            },
        }));
        keep
    }

    fn visible_rows(&self, host: &web_sys::Element) -> Option<u16> {
        let element = self.terminal.element()?;
        let screen = element.query_selector(".xterm-screen").ok()??;
        let cell_height_px =
            screen.get_bounding_client_rect().height() / f64::from(self.terminal.rows());
        if cell_height_px <= 0.0 {
            return None;
        }
        let inset_block_px = element.client_height() - screen.client_height();
        (f64::from(host.client_height() - inset_block_px) / cell_height_px)
            .floor()
            .to_u16()
    }

    /// Fills the covered host once the cursor block no longer fits it, such as when an editor
    /// starts while the keyboard is shown.
    fn fill_when_cursor_block_outgrows_host(&self, block: TerminalCursorBlock) -> bool {
        let Some(CoveredFit {
            showing,
            rows: CoveredRows::Keep { visible_rows },
        }) = self.covered_fit.get()
        else {
            return false;
        };
        if block.fits(self.screen_layout(), visible_rows) {
            return false;
        }
        self.covered_fit.set(Some(CoveredFit {
            showing,
            rows: CoveredRows::Fill,
        }));
        self.fit(TerminalFitRows::Keep(showing));
        true
    }

    fn cursor_block(&self) -> TerminalCursorBlock {
        let buffer = self.terminal.buffer().active();
        let base_row = buffer.base_y();
        TerminalCursorBlock::locate(buffer.cursor_y(), self.terminal.rows(), |row| {
            buffer
                .get_line(base_row + u32::from(row))
                .is_none_or(|line| line.translate_to_string(true).is_empty())
        })
    }

    fn screen_layout(&self) -> TerminalScreenLayout {
        let synchronized_output = js_sys::Reflect::get(
            &self.terminal.modes(),
            &JsValue::from_str("synchronizedOutputMode"),
        )
        .ok()
        .and_then(|mode| mode.as_bool())
        .unwrap_or(false);
        TerminalScreenModes {
            alternate_screen: self.terminal.buffer().active().kind() == ALTERNATE_BUFFER_KIND,
            cursor_shown: self.cursor_shown.get(),
            synchronized_output,
        }
        .layout()
    }

    /// Publishes the cursor block to the stylesheet, which shifts a grid taller than its host.
    ///
    /// History scrolling keeps the previous shift so the rows under the reader's finger stay put.
    fn show_cursor_block(&self) {
        let Some(element) = self.terminal.element() else {
            return;
        };
        let buffer = self.terminal.buffer().active();
        if buffer.viewport_y() != buffer.base_y() {
            return;
        }
        let rows = self.terminal.rows();
        let block = self.cursor_block();
        if self.fill_when_cursor_block_outgrows_host(block) {
            return;
        }
        if self.cursor_block_shown.replace(Some((rows, block))) == Some((rows, block)) {
            return;
        }
        let style = element.style();
        let _ = style.set_property(ROWS_PROPERTY, &rows.to_string());
        let _ = style.set_property(CURSOR_ROW_PROPERTY, &block.cursor_row.to_string());
        let _ = style.set_property(CURSOR_BLOCK_END_ROW_PROPERTY, &block.end_row.to_string());
        if !self.terminal.has_selection() {
            return;
        }
        let selection_layout_handler = self.selection_layout_handler.borrow().clone();
        if let Some(selection_layout_handler) = selection_layout_handler {
            selection_layout_handler();
        }
    }

    fn laid_out_host(&self) -> Option<web_sys::Element> {
        let host = self.host.borrow().clone()?;
        if host
            .owner_document()
            .is_none_or(|document| document.hidden())
        {
            return None;
        }
        let bounds = host.get_bounding_client_rect();
        (bounds.width() > 0.0 && bounds.height() > 0.0).then_some(host)
    }

    fn write(self: &Rc<Self>, bytes: &[u8]) {
        if let Some(hold) = self.repaint_hold.borrow_mut().as_mut()
            && hold.buffer.try_append(bytes)
        {
            hold.quiet = self.release_repaint_after(REPAINT_HOLD_QUIET_MS);
            return;
        }
        self.release_repaint_hold();
        self.enqueue(bytes);
    }

    fn enqueue(&self, bytes: &[u8]) {
        self.writes_pending.set(self.writes_pending.get() + 1);
        self.terminal
            .write(&Uint8Array::from(bytes), &self.write_complete);
    }

    fn hold_repaint(self: &Rc<Self>) {
        let quiet = self.release_repaint_after(REPAINT_HOLD_QUIET_MS);
        let mut repaint_hold = self.repaint_hold.borrow_mut();
        if let Some(hold) = repaint_hold.as_mut() {
            hold.quiet = quiet;
        } else {
            *repaint_hold = Some(RepaintHold {
                buffer: repaint_buffer::RepaintBuffer::default(),
                _deadline: self.release_repaint_after(REPAINT_HOLD_MS_MAX),
                quiet,
            });
        }
    }

    fn release_repaint_after(self: &Rc<Self>, delay_ms: u32) -> Timeout {
        let state = Rc::downgrade(self);
        Timeout::new(delay_ms, move || {
            if let Some(state) = state.upgrade() {
                state.release_repaint_hold();
            }
        })
    }

    fn release_repaint_hold(&self) {
        let released = self.repaint_hold.borrow_mut().take();
        if let Some(hold) = released
            && !hold.buffer.as_bytes().is_empty()
        {
            self.enqueue(hold.buffer.as_bytes());
        }
    }

    fn attach_textarea_input(&self) {
        let input = self.input.borrow();
        let (Some(input), Some(textarea)) = (input.as_ref(), self.terminal.textarea()) else {
            return;
        };
        *input.textarea_input.borrow_mut() = Some(textarea_input::TextareaInput::new(
            textarea,
            Rc::clone(&input.send_backspace),
        ));
    }

    fn on_input(
        self: &Rc<Self>,
        input_handler: Box<dyn Fn(TerminalInput) + 'static>,
        reply: Box<dyn Fn(String)>,
    ) {
        let input_handler: Rc<dyn Fn(TerminalInput)> = Rc::from(input_handler);
        let terminal = self.terminal.clone();
        let input_source = Rc::clone(&self.input_source);
        let send_backspace: Rc<dyn Fn()> = Rc::new(move || {
            let previous = input_source.replace(InputSource::NativeBackspace);
            // xterm's user-input path restores scroll position and clears terminal selection.
            terminal.input("\u{7f}", true);
            input_source.set(previous);
        });
        let textarea_input = Rc::new(RefCell::new(None::<textarea_input::TextareaInput>));

        let keyboard_input = Rc::clone(&textarea_input);
        let keyboard_state = Rc::downgrade(self);
        let custom_key_event_callback =
            Closure::wrap(Box::new(move |event: web_sys::KeyboardEvent| -> bool {
                // Typing shows its echo instead of waiting for a held repaint to settle.
                if event.type_() == "keydown"
                    && let Some(state) = keyboard_state.upgrade()
                {
                    state.release_repaint_hold();
                }
                keyboard_input
                    .borrow()
                    .as_ref()
                    .is_none_or(|input| input.allows_xterm_key_event(&event))
            })
                as Box<dyn FnMut(web_sys::KeyboardEvent) -> bool>);
        self.terminal
            .attach_custom_key_event_handler(&custom_key_event_callback);

        let from_user = Rc::new(Cell::new(false));
        let origin = Rc::clone(&from_user);
        let user_input = Closure::<dyn FnMut()>::new(move || origin.set(true));
        self.terminal
            .core()
            .core_service()
            .on_user_input(&user_input);
        let data_input = Rc::clone(&textarea_input);
        let input_source = Rc::clone(&self.input_source);
        let data_callback = Closure::wrap(Box::new(move |data: JsValue| {
            let Some(text) = data.as_string() else { return };
            if !from_user.replace(false) && matches!(input_source.get(), InputSource::Xterm) {
                reply(text);
                return;
            }
            handle_xterm_data(text, input_source.get(), input_handler.as_ref());
            if let Some(input) = data_input.borrow().as_ref() {
                input.after_xterm_input();
            }
        }) as Box<dyn FnMut(JsValue)>);
        self.terminal.on_data(&data_callback);

        *self.input.borrow_mut() = Some(XtermInput {
            textarea_input,
            send_backspace,
            _user_input: user_input,
            _data_callback: data_callback,
            _custom_key_event_callback: custom_key_event_callback,
        });
        if self.opened.get() {
            self.attach_textarea_input();
        }
    }

    fn dispose(&self) {
        if let Some(node) = self.host.borrow_mut().take() {
            set_js_property(&node, TERMINAL_HOST_PROPERTY, &JsValue::UNDEFINED);
        }
        self.fit_rows_pending.set(None);
        self.repaint_hold.borrow_mut().take();
        self.terminal.dispose();
        self.write_parsed.borrow_mut().take();
        self.scrolled.borrow_mut().take();
        self.fit_handler.borrow_mut().take();
        self.selection_layout_callback.borrow_mut().take();
        self.selection_layout_handler.borrow_mut().take();
        self.input.borrow_mut().take();
    }
}

/// Follows the cursor visibility programs set, which xterm's public API does not report; each
/// handler declines the sequence so xterm still applies it.
fn track_cursor_visibility(parser: &XtermParser, cursor_shown: &Rc<Cell<bool>>) {
    for (final_byte, shown) in [("h", true), ("l", false)] {
        let cursor_shown = Rc::clone(cursor_shown);
        let callback =
            Closure::<dyn FnMut(js_sys::Array) -> bool>::new(move |params: js_sys::Array| {
                if params
                    .iter()
                    .any(|param| param.as_f64() == Some(CURSOR_VISIBILITY_MODE))
                {
                    cursor_shown.set(shown);
                }
                false
            });
        parser.register_csi_handler(
            &sequence_id(&[("prefix", "?"), ("final", final_byte)]),
            &callback.into_js_value().unchecked_into(),
        );
    }
    let soft_reset_shown = Rc::clone(cursor_shown);
    let soft_reset = Closure::<dyn FnMut(js_sys::Array) -> bool>::new(move |_| {
        soft_reset_shown.set(true);
        false
    });
    parser.register_csi_handler(
        &sequence_id(&[("intermediates", "!"), ("final", "p")]),
        &soft_reset.into_js_value().unchecked_into(),
    );
    let full_reset_shown = Rc::clone(cursor_shown);
    let full_reset = Closure::<dyn FnMut() -> bool>::new(move || {
        full_reset_shown.set(true);
        false
    });
    parser.register_esc_handler(
        &sequence_id(&[("final", "c")]),
        &full_reset.into_js_value().unchecked_into(),
    );
}

fn sequence_id(fields: &[(&str, &str)]) -> JsValue {
    let id = js_sys::Object::new();
    for (key, value) in fields {
        set_js_property(&id, key, &JsValue::from_str(value));
    }
    id.into()
}

fn set_js_property(target: &JsValue, key: &str, value: &JsValue) {
    let _ = js_sys::Reflect::set(target, &JsValue::from_str(key), value);
}

/// Translates renderer configuration into xterm options.
fn build_options(configuration: &TerminalRendererConfig) -> JsValue {
    let options = js_sys::Object::new();
    let set_option = |key: &str, value: JsValue| set_js_property(&options, key, &value);
    set_option("fontFamily", JsValue::from_str(&configuration.font_family));
    set_option(
        "fontSize",
        JsValue::from_f64(f64::from(configuration.font_size.as_xterm_f32())),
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
        set_js_property(&overview_ruler, "width", &JsValue::from(2));
        set_option("overviewRuler", overview_ruler.into());
    }

    let theme = js_sys::Object::new();
    let set_theme_color = |key: &str, value: &str| {
        set_js_property(&theme, key, &JsValue::from_str(value));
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
    text: String,
    input_source: InputSource,
    input_handler: &dyn Fn(TerminalInput),
) {
    let input = match input_source {
        InputSource::Xterm => TerminalInput::from_renderer_data(text),
        InputSource::Paste => TerminalInput::Verbatim(text.into_bytes()),
        InputSource::NativeBackspace => {
            TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::Backspace))
        }
    };
    input_handler(input);
}
pub struct XtermRenderer {
    state: Rc<XtermState>,
    /// The theme's background, which the host shows around the grid.
    background: String,
}

impl XtermRenderer {
    pub fn new(
        configuration: &TerminalRendererConfig,
        dimensions_initial: Option<TerminalDimensions>,
    ) -> Self {
        let options = build_options(configuration);
        let rows_known = dimensions_initial.is_some();
        if let Some(dimensions) = dimensions_initial {
            set_js_property(&options, "cols", &JsValue::from(dimensions.columns()));
            set_js_property(&options, "rows", &JsValue::from(dimensions.rows()));
        }
        let terminal = Xterm::new_with_options(&options);
        let fit = XtermFitAddon::new();
        terminal.load_addon(fit.as_ref());
        terminal.load_addon(MimuxKittyImages::new().as_ref());
        Self {
            state: XtermState::new(terminal, fit, rows_known),
            background: configuration.theme.background.clone(),
        }
    }
}

impl TerminalRenderer for XtermRenderer {
    fn preferred_dimensions(&self) -> (u16, u16) {
        self.state.preferred.get()
    }

    fn follow_grid(&self, dimensions: TerminalDimensions) {
        self.state.follow_grid(dimensions);
    }

    fn start_fresh_stream(&self) {
        if self.state.following.replace(false) {
            let (columns, rows) = self.state.preferred.get();
            self.state.apply_grid(columns, rows);
        }
        self.state.terminal.clear_selection();
        // The queued reset follows output still queued from the previous stream, so that output
        // cannot reach the replacement's screen.
        self.state.hold_repaint();
        if let Some(hold) = self.state.repaint_hold.borrow_mut().as_mut() {
            hold.buffer.start_fresh_stream();
        }
    }

    fn hold_repaint(&self) {
        self.state.hold_repaint();
    }

    fn mount(&self, node: &web_sys::Element, rows: TerminalFitRows) {
        set_js_property(node, TERMINAL_HOST_PROPERTY, self.state.terminal.as_ref());
        if let Some(host) = node.dyn_ref::<web_sys::HtmlElement>() {
            let _ = host
                .style()
                .set_property("background-color", &self.background);
        }
        *self.state.host.borrow_mut() = Some(node.clone());
        self.state.fit(rows);
    }

    fn focus(&self) {
        self.state.terminal.focus();
    }

    fn blur(&self) {
        self.state.terminal.blur();
    }

    fn write(&self, bytes: &[u8]) {
        self.state.write(bytes);
    }

    fn paste(&self, text: &str) {
        self.state.release_repaint_hold();
        // xterm dispatches paste data synchronously; mark it so one character remains verbatim.
        let previous = self.state.input_source.replace(InputSource::Paste);
        self.state.terminal.paste(text);
        self.state.input_source.set(previous);
    }

    fn on_input(&self, handler: Box<dyn Fn(TerminalInput) + 'static>, reply: Box<dyn Fn(String)>) {
        self.state.on_input(handler, reply);
    }

    fn on_fit(&self, handler: Rc<dyn Fn(u16, u16)>) {
        *self.state.fit_handler.borrow_mut() = Some(handler);
    }

    fn on_selection_layout_change(&self, handler: Rc<dyn Fn()>) {
        *self.state.selection_layout_handler.borrow_mut() = Some(Rc::clone(&handler));
        let callback = JsValueClosure::new(move |_| handler());
        self.state.terminal.on_selection_change(&callback);
        self.state.terminal.on_scroll(&callback);
        self.state.terminal.on_resize(&callback);
        *self.state.selection_layout_callback.borrow_mut() = Some(callback);
    }

    fn fit(&self, rows: TerminalFitRows) {
        self.state.fit(rows);
    }

    fn scroll_lines(&self, lines: i32) {
        self.state.terminal.scroll_lines(lines);
    }

    fn mouse_tracking(&self) -> MouseTracking {
        // The proposed modes API reports `none` until a program enables mouse tracking.
        let mode = js_sys::Reflect::get(
            &self.state.terminal.modes(),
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
        (self.state.terminal.cols(), self.state.terminal.rows())
    }

    fn select(&self, endpoints: TerminalSelectionEndpoints) {
        let terminal = &self.state.terminal;
        let selection = to_xterm_selection(endpoints, terminal.cols());
        terminal.select(selection.column, selection.row, selection.length);
    }

    fn selection_range(&self) -> Option<TerminalSelectionRange> {
        let terminal = &self.state.terminal;
        let position = terminal.get_selection_position()?;
        let cell = |position: XtermBufferCellPosition| TerminalBufferCell {
            column: position.x(),
            row: position.y(),
        };
        TerminalSelectionRange::from_xterm(
            cell(position.start()),
            cell(position.end()),
            terminal.cols(),
        )
    }

    fn selection_text(&self) -> String {
        self.state.terminal.get_selection()
    }

    fn clear_selection(&self) {
        self.state.terminal.clear_selection();
    }

    fn viewport_y(&self) -> u32 {
        self.state.terminal.buffer().active().viewport_y()
    }

    fn screen_row(&self, buffer_row: u32) -> Option<TerminalScreenRow> {
        let terminal = &self.state.terminal;
        let buffer = terminal.buffer().active();
        let row = u16::try_from(buffer_row.checked_sub(buffer.base_y())?).ok()?;
        if row >= terminal.rows() {
            return None;
        }
        let line = buffer.get_line(buffer_row)?;
        let cells = (0..u32::from(terminal.cols()))
            .map(|column| {
                line.get_cell(column).map_or_else(
                    || " ".to_owned(),
                    |cell| row_cell_text(cell.get_width(), cell.get_chars()),
                )
            })
            .collect();
        Some(TerminalScreenRow {
            row,
            cells: TerminalRowCells::try_new(cells).ok()?,
        })
    }

    fn dispose(&self) {
        self.state.dispose();
    }
}
