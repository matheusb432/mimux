use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use libghostty_vt::{
    RenderState, Terminal,
    alloc::Bytes,
    focus, key,
    kitty::graphics::{RustPngDecoder, set_png_decoder},
    mouse, paste,
    render::{self, CellIterator, ImageIterator, RowIteration, RowIterator},
    screen::{CellContentTag, CellWide, Screen},
    style::{self, Palette, PaletteIndex, StyleColor},
    terminal::{
        ConformanceLevel, CursorStyle, DeviceAttributeFeature, DeviceAttributes, DeviceType, Mode,
        PrimaryDeviceAttributes, ScrollViewport, SecondaryDeviceAttributes, SizeReportSize,
        TertiaryDeviceAttributes,
    },
};

use crate::{
    error::{EngineError, UpstreamResultExt as _},
    events::{ClipboardWrite, TerminalEvent},
    frame::{
        CellColor, CellStyle, CellWidth, CursorShape, FrameCursor, FrameDamage, FrameRow,
        RenderFrame, Rgb, StyleFlags, UnderlineStyle,
    },
    geometry::{SurfaceLayout, SurfacePoint, ViewportPosition},
    input::{FocusChange, KeyInput, MouseAction, MouseInput, WheelTarget},
    render_hold::{FrameSource, RenderHold},
    selection_gesture::SelectionGesture,
};

/// Ghostty's own answer to device attribute queries: a VT220 with color and clipboard access.
const DEVICE_ATTRIBUTES: DeviceAttributes = DeviceAttributes {
    primary: PrimaryDeviceAttributes::new(
        ConformanceLevel::VT220,
        &[
            DeviceAttributeFeature::ANSI_COLOR,
            DeviceAttributeFeature::CLIPBOARD,
        ],
    ),
    secondary: SecondaryDeviceAttributes {
        device_type: DeviceType::VT220,
        firmware_version: 10,
        rom_cartridge: 0,
    },
    tertiary: TertiaryDeviceAttributes { unit_id: 0 },
};

/// The modes that decide which mouse events a program receives and their encoding.
const MOUSE_ENCODER_MODES: [Mode; 8] = [
    Mode::X10_MOUSE,
    Mode::NORMAL_MOUSE,
    Mode::BUTTON_MOUSE,
    Mode::ANY_MOUSE,
    Mode::UTF8_MOUSE,
    Mode::SGR_MOUSE,
    Mode::URXVT_MOUSE,
    Mode::SGR_PIXELS_MOUSE,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MouseEncoderInputs {
    modes: [bool; MOUSE_ENCODER_MODES.len()],
    layout: SurfaceLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineOptions {
    pub layout: SurfaceLayout,
    /// Scrollback memory limit in bytes, as Ghostty's `scrollback-limit`; zero keeps none.
    pub scrollback_bytes_max: usize,
}

/// What a terminal starts with and returns to when a program resets it, such as configured
/// colors; program overrides like OSC 10 or DECSCUSR take precedence while they last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalDefaults {
    pub foreground: Rgb,
    pub background: Rgb,
    /// `None` leaves the cursor color to the renderer.
    pub cursor_color: Option<Rgb>,
    /// Entries replacing Ghostty's built-in palette; `None` keeps the built-in entry.
    pub palette: Box<[Option<Rgb>; 256]>,
    pub cursor_shape: CursorShape,
    pub cursor_blinking: bool,
    /// Bytes of kitty graphics images each screen keeps, as Ghostty's `image-storage-limit`;
    /// zero refuses images.
    pub image_storage_bytes_max: u32,
    /// Decoded bytes one Kitty clipboard protocol (OSC 5522) write may carry, as Ghostty's
    /// `clipboard-write-limit-bytes`; `usize::MAX` removes the limit.
    pub clipboard_write_bytes_max: usize,
}

/// One terminal's emulator state; see the [crate documentation](crate) for its threading rules.
pub struct TerminalEngine {
    pub(crate) terminal: Terminal<'static, 'static>,
    /// Shared with the render hold effect, which captures the screen a hold keeps.
    render_state: Rc<RefCell<RenderState<'static>>>,
    render_hold: Rc<Cell<RenderHold>>,
    row_iterator: RowIterator<'static>,
    cell_iterator: CellIterator<'static>,
    image_iterator: ImageIterator<'static>,
    /// The clock kitty graphics animations run on, from the engine's creation.
    animation_clock: Instant,
    image_frame_due: Option<Instant>,
    key_encoder: key::Encoder<'static>,
    key_event: key::Event<'static>,
    mouse_encoder: mouse::Encoder<'static>,
    mouse_event: mouse::Event<'static>,
    events: Rc<RefCell<Vec<TerminalEvent>>>,
    layout: Rc<Cell<SurfaceLayout>>,
    mouse_buttons_pressed: u16,
    /// What the mouse encoder was last configured with.
    mouse_encoder_inputs: Option<MouseEncoderInputs>,
    pub(crate) selection_gesture: SelectionGesture,
    codepoints: Vec<char>,
}

impl std::fmt::Debug for TerminalEngine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TerminalEngine")
            .field("layout", &self.layout.get())
            .finish_non_exhaustive()
    }
}

impl TerminalEngine {
    /// Creates a terminal with Ghostty's defaults, including grapheme clustering (mode 2027).
    pub fn new(options: EngineOptions) -> Result<Self, EngineError> {
        let grid = options.layout.grid;
        let mut terminal =
            Terminal::new(grid.columns(), grid.rows()).during("create the terminal")?;
        terminal
            .set_scrollback_max_bytes(Some(options.scrollback_bytes_max))
            .during("limit the scrollback")?;
        let events = Rc::new(RefCell::new(Vec::new()));
        let layout = Rc::new(Cell::new(options.layout));
        register_effects(&mut terminal, &events, &layout)?;
        let render_state = Rc::new(RefCell::new(
            RenderState::new().during("create the render state")?,
        ));
        let render_hold = Rc::new(Cell::new(RenderHold::Released));
        register_render_hold(&mut terminal, &render_state, &render_hold)?;
        terminal
            .set_mode(Mode::GRAPHEME_CLUSTER, true)
            .during("enable grapheme clustering")?;
        // Sessions come from the server or another host, so a path a program sends names a file
        // on another machine: images arrive only inline.
        terminal
            .set_kitty_image_from_file_allowed(false)
            .during("refuse kitty images from files")?
            .set_kitty_image_temp_file_dir(None)
            .during("refuse kitty images from temporary files")?
            .set_kitty_image_from_shared_mem_allowed(false)
            .during("refuse kitty images from shared memory")?;
        install_png_decoder()?;
        let mut engine = Self {
            terminal,
            render_state,
            render_hold,
            row_iterator: RowIterator::new().during("create the row iterator")?,
            cell_iterator: CellIterator::new().during("create the cell iterator")?,
            image_iterator: ImageIterator::new().during("create the image iterator")?,
            animation_clock: Instant::now(),
            image_frame_due: None,
            key_encoder: key::Encoder::new().during("create the key encoder")?,
            key_event: key::Event::new().during("create a key event")?,
            mouse_encoder: mouse::Encoder::new().during("create the mouse encoder")?,
            mouse_event: mouse::Event::new().during("create a mouse event")?,
            events,
            layout,
            mouse_buttons_pressed: 0,
            mouse_encoder_inputs: None,
            selection_gesture: SelectionGesture::new()?,
            codepoints: Vec::new(),
        };
        engine.resize(options.layout)?;
        Ok(engine)
    }

    /// Parses program output and returns the events it raised, in order, as an [`OutputBatch`] of
    /// one chunk.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TerminalEvent> {
        self.output_batch().feed(bytes)
    }

    /// Starts feeding program output in chunks that no frame separates.
    #[must_use]
    pub fn output_batch(&mut self) -> OutputBatch<'_> {
        let selected = self.selection_bytes().ok().flatten();
        OutputBatch {
            engine: self,
            selected,
        }
    }

    /// Applies a new surface layout; the primary screen reflows to the new width.
    ///
    /// Returns events the resize raised, such as an in-band size report (mode 2048).
    pub fn resize(&mut self, layout: SurfaceLayout) -> Result<Vec<TerminalEvent>, EngineError> {
        self.terminal
            .resize(
                layout.grid.columns(),
                layout.grid.rows(),
                layout.cell.width(),
                layout.cell.height(),
            )
            .during("resize the terminal")?;
        self.layout.set(layout);
        Ok(self.take_events())
    }

    #[must_use]
    pub fn layout(&self) -> SurfaceLayout {
        self.layout.get()
    }

    /// Applies new defaults; a cursor no program has styled takes the new shape at once.
    pub fn set_defaults(&mut self, defaults: &TerminalDefaults) -> Result<(), EngineError> {
        let mut palette = Palette::default();
        for (index, color) in (0..=u8::MAX).zip(defaults.palette.iter()) {
            if let Some(color) = color {
                palette.set(PaletteIndex(index), upstream_rgb(*color));
            }
        }
        self.terminal
            .set_default_fg_color(Some(upstream_rgb(defaults.foreground)))
            .during("set the default foreground")?
            .set_default_bg_color(Some(upstream_rgb(defaults.background)))
            .during("set the default background")?
            .set_default_cursor_color(defaults.cursor_color.map(upstream_rgb))
            .during("set the default cursor color")?
            .set_default_color_palette(Some(palette))
            .during("set the default palette")?
            .set_default_cursor_style(Some(cursor_style(defaults.cursor_shape)))
            .during("set the default cursor style")?
            .set_default_cursor_blink(Some(defaults.cursor_blinking))
            .during("set the default cursor blink")?
            .set_kitty_image_storage_limit(u64::from(defaults.image_storage_bytes_max))
            .during("limit the kitty image storage")?
            .set_clipboard_write_max_bytes(Some(defaults.clipboard_write_bytes_max))
            .during("limit kitty clipboard writes")?;
        Ok(())
    }

    /// Records whether the terminal's view shows, as Ghostty's surface records its occlusion;
    /// returns the visibility report (mode 2033) a change sends a program that asked for one.
    pub fn set_visible(&mut self, visible: bool) -> Result<Vec<TerminalEvent>, EngineError> {
        self.terminal
            .set_visible(Some(visible))
            .during("set the terminal's visibility")?;
        Ok(self.take_events())
    }

    /// The title the program set, or an empty string.
    pub fn title(&self) -> Result<String, EngineError> {
        self.terminal
            .title()
            .map(str::to_owned)
            .during("read the title")
    }

    /// Scrolls the viewport by `rows`; negative values move toward older output.
    pub fn scroll_viewport_by(&mut self, rows: isize) {
        self.terminal.scroll_viewport(ScrollViewport::Delta(rows));
    }

    /// Returns the viewport to the active screen, where new output appears.
    pub fn scroll_viewport_to_bottom(&mut self) {
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
    }

    /// Scrolls so that screen row `row` (see [`ScreenPosition`](crate::ScreenPosition)) is at
    /// the top of the viewport, as far as the scrollback allows.
    pub fn scroll_viewport_to_row(&mut self, row: u32) {
        let row = usize::try_from(row).unwrap_or(usize::MAX);
        self.terminal.scroll_viewport(ScrollViewport::Row(row));
    }

    /// Copies the rows that changed since the previous update into `frame`, with the cursor and
    /// the images it shows; a cursor or images that changed alone are partial damage without
    /// damaged rows.
    ///
    /// Playing kitty animations advance to the frame due now first, at most one frame each, as
    /// Ghostty's renderer advances them before each frame; see [`Self::frame_due`].
    ///
    /// A frame that has not seen this engine's current size is filled completely.
    ///
    /// While a program holds the screen with synchronized output (mode 2026), the frame shows the
    /// screen the program left when the hold began, and animations pause, as Ghostty's renderer
    /// skips its updates; a hold past its bound ends first, see [`Self::frame_due`].
    pub fn update_frame(&mut self, frame: &mut RenderFrame) -> Result<FrameDamage, EngineError> {
        self.end_expired_render_hold(Instant::now())?;
        let hold = self.render_hold.get();
        let source = hold.frame_source();
        match source {
            FrameSource::Terminal => self.tick_animations()?,
            FrameSource::Capture => {}
            FrameSource::Unchanged => return Ok(FrameDamage::Clean),
        }
        let render_state = Rc::clone(&self.render_state);
        let mut render_state = render_state.borrow_mut();
        let snapshot = if source == FrameSource::Capture {
            render_state.snapshot()
        } else {
            render_state
                .update(&self.terminal)
                .during("update the render state")?
        };
        let damage = self.copy_snapshot(&snapshot, frame, source == FrameSource::Capture)?;
        if source == FrameSource::Capture {
            self.render_hold.set(hold.capture_published());
        }
        Ok(damage)
    }

    /// Ends a render hold that has outlasted its bound at `now` by turning synchronized output
    /// off, as Ghostty's `Termio.resetSynchronizedOutput` does; returns whether it ended one.
    pub fn end_expired_render_hold(&mut self, now: Instant) -> Result<bool, EngineError> {
        if !self.render_hold.get().is_expired(now) {
            return Ok(false);
        }
        self.terminal
            .set_mode(Mode::SYNC_OUTPUT, false)
            .during("end synchronized output")?;
        self.render_hold.set(RenderHold::Released);
        Ok(true)
    }

    /// Copies `snapshot` into `frame`; a `captured` one is a render hold's capture, which the
    /// terminal may have moved past.
    fn copy_snapshot(
        &mut self,
        snapshot: &render::Snapshot<'static, '_>,
        frame: &mut RenderFrame,
        captured: bool,
    ) -> Result<FrameDamage, EngineError> {
        let columns = snapshot.cols().during("read the render width")?;
        let rows = snapshot.rows().during("read the render height")?;
        let reshaped = frame.columns() != columns || frame.rows().len() != usize::from(rows);
        if reshaped {
            frame.reshape(columns, rows);
        }
        let dirty = snapshot.dirty().during("read the render dirty state")?;
        // The render state's dirtiness covers cells only, so a cursor that moved over unchanged
        // cells, as a line editor's arrow keys move it, counts on its own.
        let cursor = frame_cursor(snapshot)?;
        let images_changed =
            frame
                .images
                .update(snapshot, &self.terminal, &mut self.image_iterator, captured)?;
        if dirty == render::Dirty::Clean && !reshaped && cursor == frame.cursor && !images_changed {
            return Ok(FrameDamage::Clean);
        }
        let full = reshaped || dirty == render::Dirty::Full;
        if full {
            frame.mark_fully_damaged();
        }

        let colors = snapshot.colors().during("read the render colors")?;
        frame.foreground = rgb(colors.foreground);
        frame.background = rgb(colors.background);
        *frame.palette = colors.palette.map(rgb);
        frame.cursor = cursor;

        let mut row_iteration = self
            .row_iterator
            .update(snapshot)
            .during("iterate render rows")?;
        let mut row_index = 0;
        while let Some(row) = row_iteration.next() {
            let changed = full || row.dirty().during("read row dirtiness")?;
            let frame_row = changed.then(|| frame.row_for_update(row_index)).flatten();
            if let Some(frame_row) = frame_row {
                copy_row(
                    &mut self.cell_iterator,
                    row,
                    frame_row,
                    &mut self.codepoints,
                )?;
                row.set_dirty(false).during("clear row dirtiness")?;
            }
            row_index += 1;
        }
        snapshot
            .set_dirty(render::Dirty::Clean)
            .during("clear the render dirty state")?;
        Ok(if full {
            FrameDamage::Full
        } else {
            FrameDamage::Partial
        })
    }

    /// Whether a program's render hold keeps frames from showing the output it draws.
    #[must_use]
    pub fn render_held(&self) -> bool {
        self.render_hold.get() != RenderHold::Released
    }

    /// When the caller updates a frame again without new input: when a render hold reaches its
    /// bound, or else when a playing kitty animation shows its next frame; `None` while neither
    /// waits.
    #[must_use]
    pub fn frame_due(&self) -> Option<Instant> {
        self.render_hold.get().expires_at().or(self.image_frame_due)
    }

    fn tick_animations(&mut self) -> Result<(), EngineError> {
        let now_ms = u64::try_from(self.animation_clock.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.image_frame_due = self
            .terminal
            .kitty_animation_tick(now_ms)
            .during("advance kitty animations")?
            .map(|next_ms| self.animation_clock + Duration::from_millis(next_ms));
        Ok(())
    }

    /// Encodes a key for the program under its current keyboard modes, including the kitty
    /// keyboard protocol; empty when the key sends nothing.
    pub fn encode_key(&mut self, input: &KeyInput) -> Result<Vec<u8>, EngineError> {
        input.fill_upstream(&mut self.key_event);
        self.key_encoder.set_options_from_terminal(&self.terminal);
        let mut bytes = Vec::new();
        self.key_encoder
            .encode_to_vec(&self.key_event, &mut bytes)
            .during("encode a key")?;
        Ok(bytes)
    }

    /// Encodes a pointer event for a program that enabled mouse tracking; empty otherwise.
    pub fn encode_mouse(&mut self, input: &MouseInput) -> Result<Vec<u8>, EngineError> {
        if let Some(button) = input.button.filter(|button| !button.is_wheel()) {
            let bit = 1_u16 << (button as u16);
            match input.action {
                MouseAction::Press => self.mouse_buttons_pressed |= bit,
                MouseAction::Release => self.mouse_buttons_pressed &= !bit,
                MouseAction::Motion => {}
            }
        }
        self.sync_mouse_encoder()?;
        self.mouse_encoder
            .set_any_button_pressed(self.mouse_buttons_pressed != 0)
            .set_track_last_cell(true);
        self.mouse_event
            .set_action(input.action.to_upstream())
            .set_button(input.button.map(crate::input::MouseButton::to_upstream))
            .set_mods(input.modifiers.to_upstream())
            .set_position(mouse::Position {
                x: input.position.x,
                y: input.position.y,
            });
        let mut bytes = Vec::new();
        self.mouse_encoder
            .encode_to_vec(&self.mouse_event, &mut bytes)
            .during("encode a mouse event")?;
        Ok(bytes)
    }

    /// Gives the mouse encoder the program's tracking modes and the layout, only when they
    /// changed: either resets the encoder's last reported cell, which suppresses repeated motion
    /// within one cell.
    fn sync_mouse_encoder(&mut self) -> Result<(), EngineError> {
        let mut modes = [false; MOUSE_ENCODER_MODES.len()];
        for (enabled, mode) in modes.iter_mut().zip(MOUSE_ENCODER_MODES) {
            *enabled = self
                .terminal
                .mode(mode)
                .during("read a mouse reporting mode")?;
        }
        let layout = self.layout.get();
        let inputs = MouseEncoderInputs { modes, layout };
        let previous = self.mouse_encoder_inputs.replace(inputs);
        if previous.map(|previous| previous.modes) != Some(modes) {
            self.mouse_encoder.set_options_from_terminal(&self.terminal);
        }
        if previous.map(|previous| previous.layout) != Some(layout) {
            self.mouse_encoder.set_size(mouse::EncoderSize {
                screen_width: layout.surface_width_px(),
                screen_height: layout.surface_height_px(),
                cell_width: layout.cell.width(),
                cell_height: layout.cell.height(),
                padding_top: layout.padding.top,
                padding_bottom: layout.padding.bottom,
                padding_right: layout.padding.right,
                padding_left: layout.padding.left,
            });
        }
        Ok(())
    }

    /// Encodes a focus change when the program enabled focus reporting (mode 1004).
    pub fn encode_focus(&self, change: FocusChange) -> Result<Vec<u8>, EngineError> {
        if !self
            .terminal
            .mode(Mode::FOCUS_EVENT)
            .during("read focus reporting")?
        {
            return Ok(Vec::new());
        }
        let event = match change {
            FocusChange::Gained => focus::Event::Gained,
            FocusChange::Lost => focus::Event::Lost,
        };
        let mut buffer = [0_u8; 8];
        let written = event.encode(&mut buffer).during("encode a focus change")?;
        Ok(buffer.get(..written).unwrap_or_default().to_vec())
    }

    /// Whether the program tracks the mouse (modes 9, 1000, 1002, or 1003), so pointer events
    /// are reported instead of selecting text.
    pub fn mouse_tracking(&self) -> Result<bool, EngineError> {
        self.terminal
            .is_mouse_tracking()
            .during("read mouse tracking")
    }

    /// What the program last asked for through XTSHIFTESCAPE (`CSI > Ps s`): `Some(true)` for
    /// Shift in its mouse reports, `Some(false)` for Shift to select instead, `None` if it never
    /// asked since the last full reset.
    pub fn mouse_shift_capture_requested(&self) -> Result<Option<bool>, EngineError> {
        self.terminal
            .mouse_shift_capture()
            .during("read the requested shift capture")
    }

    /// Where the mouse wheel goes under the current modes.
    pub fn wheel_target(&self) -> Result<WheelTarget, EngineError> {
        if self.mouse_tracking()? {
            return Ok(WheelTarget::Program);
        }
        let alternate = self
            .terminal
            .active_screen()
            .during("read the active screen")?
            == Screen::Alternate;
        if alternate
            && self
                .terminal
                .mode(Mode::ALT_SCROLL)
                .during("read alternate scroll")?
        {
            let application = self
                .terminal
                .mode(Mode::DECCKM)
                .during("read cursor key mode")?;
            return Ok(WheelTarget::CursorKeys { application });
        }
        Ok(WheelTarget::Viewport)
    }

    /// Whether the program enabled bracketed paste (mode 2004).
    pub fn bracketed_paste(&self) -> Result<bool, EngineError> {
        self.terminal
            .mode(Mode::BRACKETED_PASTE)
            .during("read bracketed paste")
    }

    /// The viewport cell under `point`, clamped into the grid, as Ghostty maps pointer positions.
    #[must_use]
    pub fn viewport_position(&self, point: SurfacePoint) -> ViewportPosition {
        let layout = self.layout.get();
        let cell = |position: f32, padding: u32, cell: u32, cells: u16| {
            let offset = (f64::from(position) - f64::from(padding)).max(0.0);
            let index = (offset / f64::from(cell)).floor();
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the index is non-negative and clamped to the grid below"
            )]
            let index = index.min(f64::from(u16::MAX)) as u16;
            index.min(cells.saturating_sub(1))
        };
        ViewportPosition {
            column: cell(
                point.x,
                layout.padding.left,
                layout.cell.width(),
                layout.grid.columns(),
            ),
            row: cell(
                point.y,
                layout.padding.top,
                layout.cell.height(),
                layout.grid.rows(),
            ),
        }
    }

    /// Encodes pasted text, bracketed when the program enabled bracketed paste (mode 2004).
    pub fn encode_paste(&self, text: &str) -> Result<Vec<u8>, EngineError> {
        let bracketed = self.bracketed_paste()?;
        let mut data = text.as_bytes().to_vec();
        // Bracket markers and replaced control bytes never more than double the text.
        let mut buffer = vec![0_u8; data.len().saturating_mul(2).saturating_add(16)];
        let written = paste::encode(&mut data, bracketed, &mut buffer).during("encode a paste")?;
        buffer.truncate(written);
        Ok(buffer)
    }

    fn take_events(&mut self) -> Vec<TerminalEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

/// Program output fed to a [`TerminalEngine`] in chunks, which no frame can show between since
/// the batch borrows the engine.
///
/// When the batch drops, output that changed the selected text, as `clear` and a prompt drawn
/// over it do, drops the selection, so no highlight stays over cells it no longer describes; a
/// selection whose text scrolls into history keeps it and stays, and one that cannot be read
/// stays. The batch reads the selected text once at its start and once as it drops, so text that
/// changes and changes back within it keeps the selection.
#[derive(Debug)]
pub struct OutputBatch<'engine> {
    engine: &'engine mut TerminalEngine,
    selected: Option<Bytes<'static>>,
}

impl OutputBatch<'_> {
    /// Parses one chunk of program output and returns the events it raised, in order.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TerminalEvent> {
        self.engine.terminal.vt_write(bytes);
        self.engine.take_events()
    }
}

impl Drop for OutputBatch<'_> {
    fn drop(&mut self) {
        let Some(selected) = self.selected.as_deref() else {
            return;
        };
        if self.engine.selection_bytes().ok().flatten().as_deref() != Some(selected) {
            // Clearing fails only as reading it would, which keeps the selection as before.
            let _ = self.engine.clear_selection();
        }
    }
}

/// Gives this thread's terminals the PNG decoder kitty graphics need; libghostty-vt calls the
/// decoder installed on the thread that feeds the terminal.
fn install_png_decoder() -> Result<(), EngineError> {
    thread_local! {
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }
    if !INSTALLED.get() {
        set_png_decoder(Some(Box::new(RustPngDecoder::new()))).during("install the PNG decoder")?;
        INSTALLED.set(true);
    }
    Ok(())
}

fn register_effects(
    terminal: &mut Terminal<'static, 'static>,
    events: &Rc<RefCell<Vec<TerminalEvent>>>,
    layout: &Rc<Cell<SurfaceLayout>>,
) -> Result<(), EngineError> {
    let push = |events: &Rc<RefCell<Vec<TerminalEvent>>>| {
        let events = Rc::clone(events);
        move |event: TerminalEvent| events.borrow_mut().push(event)
    };
    let reply = push(events);
    let bell = push(events);
    let title = push(events);
    let working_directory = push(events);
    let clipboard = push(events);
    let layout = Rc::clone(layout);
    terminal
        .on_pty_write(move |_, bytes| reply(TerminalEvent::Reply(bytes.to_vec())))
        .during("register the reply effect")?
        .on_bell(move |_| bell(TerminalEvent::Bell))
        .during("register the bell effect")?
        .on_title_changed(move |terminal| {
            title(TerminalEvent::TitleChanged(
                terminal.title().unwrap_or_default().to_owned(),
            ));
        })
        .during("register the title effect")?
        .on_pwd_changed(move |terminal| {
            working_directory(TerminalEvent::WorkingDirectoryChanged(
                terminal.pwd().unwrap_or_default().to_owned(),
            ));
        })
        .during("register the working directory effect")?
        .on_clipboard_write(move |_, write| {
            let result = ClipboardWrite::from_upstream(&write)
                .map(|event| clipboard(TerminalEvent::ClipboardWrite(event)));
            write.reply(result, false);
        })
        .during("register the clipboard effect")?
        .on_device_attributes(|_| Some(DEVICE_ATTRIBUTES))
        .during("register the device attributes effect")?
        .on_size(move |_| {
            let layout = layout.get();
            Some(SizeReportSize {
                rows: layout.grid.rows(),
                columns: layout.grid.columns(),
                cell_width: layout.cell.width(),
                cell_height: layout.cell.height(),
            })
        })
        .during("register the size report effect")?;
    Ok(())
}

/// Keeps the screen a program leaves when it starts a render hold: the effect runs before the
/// terminal parses anything after the hold's start, so the render state captures that screen.
fn register_render_hold(
    terminal: &mut Terminal<'static, 'static>,
    render_state: &Rc<RefCell<RenderState<'static>>>,
    render_hold: &Rc<Cell<RenderHold>>,
) -> Result<(), EngineError> {
    let render_state = Rc::clone(render_state);
    let render_hold = Rc::clone(render_hold);
    terminal
        .on_render_hold(move |terminal, held| {
            let hold = if held {
                // A panic here would abort, so a render state still borrowed keeps the frame
                // published before instead.
                let captured = render_state
                    .try_borrow_mut()
                    .is_ok_and(|mut state| state.update(terminal).is_ok());
                RenderHold::begin(Instant::now(), captured)
            } else {
                RenderHold::Released
            };
            render_hold.set(hold);
        })
        .during("register the render hold effect")?;
    Ok(())
}

fn frame_cursor(snapshot: &render::Snapshot<'static, '_>) -> Result<FrameCursor, EngineError> {
    Ok(FrameCursor {
        position: snapshot
            .cursor_viewport()
            .during("read the cursor position")?
            .map(|cursor| ViewportPosition {
                column: cursor.x,
                row: cursor.y,
            }),
        visible: snapshot.cursor_visible().during("read cursor visibility")?,
        blinking: snapshot.cursor_blinking().during("read cursor blinking")?,
        shape: cursor_shape(
            snapshot
                .cursor_visual_style()
                .during("read the cursor style")?,
        ),
        color: snapshot
            .cursor_color()
            .during("read the cursor color")?
            .map(rgb),
    })
}

fn copy_row(
    cell_iterator: &mut CellIterator<'static>,
    row: &RowIteration<'static, '_>,
    frame_row: &mut FrameRow,
    codepoints: &mut Vec<char>,
) -> Result<(), EngineError> {
    frame_row.clear();
    frame_row.set_selected_columns(
        row.selection()
            .during("read the row selection")?
            .map(|selection| (selection.start_x, selection.end_x)),
    );
    let mut cells = cell_iterator.update(row).during("iterate render cells")?;
    while let Some(cell) = cells.next() {
        let raw = cell.raw_cell().during("read a cell")?;
        let style = if cell.has_styling().during("read cell styling")? {
            cell.style().during("read a cell style")?
        } else {
            style::Style::default()
        };
        let mut style = cell_style(style);
        match raw.content_tag().during("read a cell content tag")? {
            CellContentTag::BgColorPalette => {
                let index = raw.bg_color_palette().during("read a cell background")?;
                style.background = CellColor::Palette(index.0);
            }
            CellContentTag::BgColorRgb => {
                let color = raw.bg_color_rgb().during("read a cell background")?;
                style.background = CellColor::Rgb(rgb(color));
            }
            CellContentTag::Codepoint | CellContentTag::CodepointGrapheme => {}
        }
        let codepoint_count = cell.graphemes_len().during("read a cell's text length")?;
        codepoints.clear();
        codepoints.resize(codepoint_count, '\0');
        if codepoint_count > 0 {
            cell.graphemes_buf(codepoints)
                .during("read a cell's text")?;
        }
        let width = cell_width(raw.wide().during("read a cell width")?);
        frame_row.push_cell(codepoints, width, style);
    }
    Ok(())
}

fn rgb(color: style::RgbColor) -> Rgb {
    Rgb {
        red: color.r,
        green: color.g,
        blue: color.b,
    }
}

fn upstream_rgb(color: Rgb) -> style::RgbColor {
    style::RgbColor {
        r: color.red,
        g: color.green,
        b: color.blue,
    }
}

fn cursor_style(shape: CursorShape) -> CursorStyle {
    match shape {
        CursorShape::Block => CursorStyle::Block,
        CursorShape::BlockHollow => CursorStyle::BlockHollow,
        CursorShape::Bar => CursorStyle::Bar,
        CursorShape::Underline => CursorStyle::Underline,
    }
}

fn cell_color(color: StyleColor) -> CellColor {
    match color {
        StyleColor::None => CellColor::Default,
        StyleColor::Palette(index) => CellColor::Palette(index.0),
        StyleColor::Rgb(color) => CellColor::Rgb(rgb(color)),
    }
}

fn cell_style(style: style::Style) -> CellStyle {
    let flags = [
        (style.bold, StyleFlags::BOLD),
        (style.italic, StyleFlags::ITALIC),
        (style.faint, StyleFlags::FAINT),
        (style.blink, StyleFlags::BLINK),
        (style.inverse, StyleFlags::INVERSE),
        (style.invisible, StyleFlags::INVISIBLE),
        (style.strikethrough, StyleFlags::STRIKETHROUGH),
        (style.overline, StyleFlags::OVERLINE),
    ]
    .into_iter()
    .filter(|(enabled, _)| *enabled)
    .fold(StyleFlags::empty(), |flags, (_, flag)| flags | flag);
    CellStyle {
        foreground: cell_color(style.fg_color),
        background: cell_color(style.bg_color),
        underline_color: cell_color(style.underline_color),
        underline: match style.underline {
            style::Underline::Single => UnderlineStyle::Single,
            style::Underline::Double => UnderlineStyle::Double,
            style::Underline::Curly => UnderlineStyle::Curly,
            style::Underline::Dotted => UnderlineStyle::Dotted,
            style::Underline::Dashed => UnderlineStyle::Dashed,
            _ => UnderlineStyle::None,
        },
        flags,
    }
}

fn cell_width(wide: CellWide) -> CellWidth {
    match wide {
        CellWide::Narrow => CellWidth::Narrow,
        CellWide::Wide => CellWidth::Wide,
        CellWide::SpacerTail => CellWidth::SpacerTail,
        CellWide::SpacerHead => CellWidth::SpacerHead,
    }
}

fn cursor_shape(style: render::CursorVisualStyle) -> CursorShape {
    match style {
        render::CursorVisualStyle::Bar => CursorShape::Bar,
        render::CursorVisualStyle::Underline => CursorShape::Underline,
        render::CursorVisualStyle::BlockHollow => CursorShape::BlockHollow,
        _ => CursorShape::Block,
    }
}
