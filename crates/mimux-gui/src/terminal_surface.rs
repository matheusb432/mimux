//! The window's one GL area, which draws whichever tab the window shows, and the font, cell, and
//! GPU state behind it.
//!
//! The renderer's GPU objects belong to the area's GL context: they are created when the area
//! realizes and freed when it unrealizes, with the context current, as [`CellRenderer`] requires.
//! The window's [`TerminalFont`] builds every tab's cells; each tab keeps only CPU-side
//! [`TerminalCells`], rebuilt from its frame's damaged rows before each draw and released once the
//! shell stops listing the tab, which is after its workers stopped; the next render frees the
//! released tab's image textures.
//!
//! The area renders when the shown tab's terminal publishes a frame, at most once per drawn
//! frame, and when it resizes, the shown tab changes, focus changes, the cursor blinks, or an
//! input method's preedit changes, and at `custom-shader-fps` while an animated custom shader
//! runs. Hidden tabs are never rebuilt; their frames keep accumulating damage until they show
//! again. [`TerminalInput`] sends the area's keyboard, pointer, and focus input to the shown tab's
//! terminal, after the window's keybindings.
//!
//! A reloaded configuration replaces the font, colors, padding, cursor settings, custom shaders,
//! and keybindings of every tab at once; a font size a binding chose survives it, as in Ghostty.
//!
//! Tabs are keyed by `Id`: the session window's tab ids, or `()` for the development window's
//! one terminal.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
    hash::Hash,
    num::NonZeroU32,
    ops::Range,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use glow::HasContext as _;
use gtk4::{gdk, glib, prelude::*};
use libloading::os::unix::Library;
use mimux_gui::{
    keybindings::FontSizeChange,
    path_hover::PointedCell,
    tab_terminal::{FrameSlot, UserInputSender},
    terminal_cells::CursorView,
};
use mimux_models::{ghostty::config::GhosttyConfig, terminal::TerminalCell};
use mimux_terminal_engine::{RenderFrame, SurfaceLayout, SurfacePoint};
use mimux_terminal_renderer::{
    cells::{Preedit, TerminalCells},
    font::ContentScale,
    opengl::{CellFrame, CellRenderer, CellRendererError, SurfaceGeometry, SurfacePadding},
    shadertoy::{CustomShader, cursor_motion::CursorMotion},
};
use tokio::sync::{Notify, watch};

use crate::{
    shader_animation::{CursorHopFrames, ShaderAnimation, animation_allowed},
    surface_layout::{SurfacePixels, surface_layout},
    terminal_config::{MeasureCellError, TerminalConfig},
    terminal_font::TerminalFont,
    terminal_input::{BindingWindow, ImeCursor, PathPointer, TerminalInput},
};

/// The renderer's shaders need OpenGL 4.3, as Ghostty 1.3.1's do.
const GL_VERSION_REQUIRED: (i32, i32) = (4, 3);
/// libepoxy is GTK's own GL dispatcher, so its entry points follow whichever API GTK chose:
/// EGL or GLX, desktop GL or GLES.
const EPOXY_LIBRARY: &str = "libepoxy.so.0";
const EPOXY_SYMBOL_PREFIX: &str = "epoxy_";
/// Ghostty 1.3.1's `CURSOR_BLINK_INTERVAL` in `src/renderer/Thread.zig`.
const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(600);
/// Ghostty 1.3.1's `processOutputLocked` in `src/termio/Termio.zig` restarts the blink on
/// output at most this often, so a flood of output does not reset it continuously.
const CURSOR_BLINK_OUTPUT_RESET_INTERVAL_MIN: Duration = Duration::from_millis(500);

/// The shown tab's terminal, which the terminal surface draws.
pub(crate) struct ShownTerminal<Id> {
    pub(crate) id: Id,
    pub(crate) frame: FrameSlot,
    pub(crate) frame_updates: watch::Receiver<()>,
    pub(crate) input: UserInputSender,
}

pub(crate) struct TerminalSurface<Id> {
    area: gtk4::GLArea,
    state: Rc<RefCell<SurfaceState<Id>>>,
    cursor: Rc<SurfaceCursor>,
    input: Rc<TerminalInput>,
    /// Wakes the shown tab's frame watcher once a render consumed its update.
    rendered: Rc<Notify>,
    frame_watcher: RefCell<Option<FrameWatcher>>,
    cursor_hops: CursorHopFrames,
}

impl<Id: Copy + Eq + Hash + 'static> TerminalSurface<Id> {
    /// Opens the configured fonts at the configuration's initial scale; without them the area
    /// draws only the background.
    pub(crate) fn new(config: TerminalConfig) -> Self {
        let area = gtk4::GLArea::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .focus_on_click(true)
            .has_depth_buffer(false)
            .has_stencil_buffer(false)
            .allowed_apis(gdk::GLAPI::GL)
            .build();
        area.set_required_version(GL_VERSION_REQUIRED.0, GL_VERSION_REQUIRED.1);
        let font = match TerminalFont::new(&config.ghostty, config.initial_scale()) {
            Ok(font) => Some(font),
            Err(error) => {
                eprintln!("the terminal font did not load, so terminals draw no text: {error}");
                None
            }
        };
        let keybindings = config.keybindings.clone();
        let state = Rc::new(RefCell::new(SurfaceState {
            config,
            font,
            font_size_adjusted: false,
            shaders_changed: false,
            cursor_motion: None,
            tabs: HashMap::new(),
            shown: None,
            gpu: None,
        }));
        let cursor = Rc::new(SurfaceCursor::new(&area));
        let input = TerminalInput::attach(&area, keybindings, {
            let state = Rc::clone(&state);
            let area = area.downgrade();
            move || {
                let pixels = surface_pixels(&area.upgrade()?);
                state.borrow().ime_cursor(pixels)
            }
        });
        let rendered = Rc::new(Notify::new());
        area.connect_realize({
            let state = Rc::clone(&state);
            move |area| realize(area, &state)
        });
        area.connect_unrealize({
            let state = Rc::clone(&state);
            move |area| unrealize(area, &state)
        });
        area.connect_render({
            let state = Rc::clone(&state);
            let cursor = Rc::clone(&cursor);
            let input = Rc::clone(&input);
            let rendered = Rc::clone(&rendered);
            let animation = ShaderAnimation::new(&area);
            move |area, _| {
                let view = cursor.view();
                let blinking =
                    state
                        .borrow_mut()
                        .render(surface_pixels(area), view, input.preedit().as_ref());
                cursor.set_blinking(blinking);
                let animating = state.borrow().shader_animates(view.focused);
                let rate = state.borrow().config.ghostty.custom_shader_fps;
                animation.frame_drawn(animating, rate);
                // A drawn frame may have replaced the path under a resting pointer.
                input.repoint_paths();
                rendered.notify_waiters();
                glib::Propagation::Stop
            }
        });
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_enter(focus_handler(&cursor, &input, true));
        focus.connect_leave(focus_handler(&cursor, &input, false));
        area.add_controller(focus);
        let cursor_hops = CursorHopFrames::new(&area);
        Self {
            area,
            state,
            cursor,
            input,
            rendered,
            frame_watcher: RefCell::new(None),
            cursor_hops,
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::GLArea {
        &self.area
    }

    /// The area's allocated size; `None` before its first allocation.
    pub(crate) fn pixels(&self) -> Option<SurfacePixels> {
        surface_pixels(&self.area)
    }

    /// Lays out a terminal shown on `pixels` at `scale`, first sizing the window's font for it.
    pub(crate) fn layout(&self, pixels: SurfacePixels, scale: ContentScale) -> SurfaceLayout {
        let mut state = self.state.borrow_mut();
        let cell = match state.font.as_mut() {
            Some(font) => {
                font.set_scale(scale);
                font.cell()
            }
            None => state.config.initial_metrics().cell,
        };
        surface_layout(pixels, state.config.surface_metrics(cell, scale))
    }

    /// Draws `shown` from now on, or the background without it, and focuses a newly shown tab,
    /// which receives the area's input.
    pub(crate) fn show(&self, shown: Option<&ShownTerminal<Id>>) {
        self.input
            .set_target(shown.map(|shown| shown.input.clone()));
        let id = shown.map(|shown| shown.id);
        {
            let mut state = self.state.borrow_mut();
            if state.shown.as_ref().map(|frame| frame.id) == id {
                return;
            }
            state.shown = shown.map(|shown| ShownFrame {
                id: shown.id,
                slot: shown.frame.clone(),
            });
        }
        self.frame_watcher.replace(shown.map(|shown| FrameWatcher {
            task: watch_frames(
                self.area.downgrade(),
                Rc::downgrade(&self.cursor),
                Rc::clone(&self.rendered),
                shown.frame_updates.clone(),
            ),
        }));
        if shown.is_some() {
            self.area.grab_focus();
        }
        self.area.queue_render();
    }

    /// Releases the cells of tabs the shell no longer lists.
    pub(crate) fn retain_tabs(&self, listed: impl Fn(Id) -> bool) {
        self.state.borrow_mut().tabs.retain(|id, _| listed(*id));
    }

    /// Follows the window becoming active or inactive.
    pub(crate) fn update_focus(&self) {
        let focused = has_input_focus(&self.area);
        self.cursor.set_focused(focused);
        self.input.set_focused(focused);
    }

    /// Runs the window actions of keybindings through `window`.
    pub(crate) fn set_binding_window(&self, window: Rc<dyn BindingWindow>) {
        self.input.set_window(window);
    }

    /// Lets `paths` mark and open paths under the pointer while Ctrl is held; the window tells
    /// the surface whether Ctrl is held through [`Self::set_control_held`].
    pub(crate) fn set_path_pointer(&self, paths: Rc<dyn PathPointer>) {
        self.input.set_path_pointer(paths);
    }

    pub(crate) fn set_control_held(&self, held: bool) {
        self.input.set_control_held(held);
    }

    /// The shown terminal's cells, as the pointer finds them.
    pub(crate) fn cells(&self) -> SurfaceCells<Id> {
        SurfaceCells {
            state: Rc::clone(&self.state),
            area: self.area.downgrade(),
        }
    }

    /// Runs the window actions a key binds while another widget has the keyboard; see
    /// [`TerminalInput::window_key`].
    pub(crate) fn window_key(
        &self,
        controller: &gtk4::EventControllerKey,
        keyval: gdk::Key,
        keycode: u32,
        state: gdk::ModifierType,
    ) -> bool {
        !self.area.has_focus() && self.input.window_key(controller, keyval, keycode, state)
    }

    /// Changes the font size of every terminal the area draws, as a font size binding asks; the
    /// caller lays the shown terminal out again. False without a font.
    pub(crate) fn change_font_size(&self, change: FontSizeChange) -> bool {
        {
            let mut state = self.state.borrow_mut();
            let configured = state.config.ghostty.font_size.points();
            let Some(font) = state.font.as_mut() else {
                return false;
            };
            font.set_points(change.apply(font.points(), configured));
            state.font_size_adjusted = change != FontSizeChange::Reset;
        }
        self.area.queue_render();
        true
    }

    /// Moves the cursor custom shaders read near the shown terminal's cursor while `moving`, so
    /// a previewed cursor or trail shader has motion to draw, and draws the frames that show
    /// it, animating as if the terminal had focus. The terminal's own cursor, its input, and
    /// its program stay as they are; stopping returns the shaders to the drawn cursor.
    pub(crate) fn set_cursor_motion(&self, moving: bool) {
        {
            let mut state = self.state.borrow_mut();
            if state.cursor_motion.is_some() == moving {
                return;
            }
            let motion = moving.then(|| CursorMotion::new(Instant::now()));
            state.cursor_motion = motion;
            if let Some(gpu) = state.gpu.as_mut() {
                gpu.renderer.set_cursor_motion(motion);
            }
        }
        self.cursor_hops.set_hopping(moving);
        self.area.queue_render();
    }

    /// Draws every tab with a reloaded configuration from now on; the caller lays the shown
    /// terminal out again. A font that does not load keeps the previous one.
    pub(crate) fn apply_config(&self, config: TerminalConfig) {
        self.input.set_keybindings(config.keybindings.clone());
        {
            let mut state = self.state.borrow_mut();
            let current = state.font.as_ref();
            let scale = current.map_or(config.initial_scale(), TerminalFont::scale);
            let adjusted_points = current
                .filter(|_| state.font_size_adjusted)
                .map(TerminalFont::points);
            match reloaded_font(&config.ghostty, scale, adjusted_points) {
                Ok(font) => state.font = Some(font),
                Err(error) => {
                    eprintln!("the reloaded terminal font did not load, so it stays: {error}");
                }
            }
            state.config = config;
            state.shaders_changed = true;
        }
        self.area.queue_render();
    }
}

struct SurfaceState<Id> {
    config: TerminalConfig,
    /// Absent when the configured fonts did not load.
    font: Option<TerminalFont>,
    /// Whether a binding changed the font size, which a reloaded configuration keeps.
    font_size_adjusted: bool,
    /// Whether the configuration's custom shaders changed since the GPU loaded them.
    shaders_changed: bool,
    /// Moves the cursor custom shaders read while a shader preview asks for motion.
    cursor_motion: Option<CursorMotion>,
    tabs: HashMap<Id, TerminalCells>,
    shown: Option<ShownFrame<Id>>,
    /// Present while the area is realized with a usable context.
    gpu: Option<Gpu>,
}

struct ShownFrame<Id> {
    id: Id,
    slot: FrameSlot,
}

impl<Id: Copy + Eq + Hash> SurfaceState<Id> {
    /// Draws the shown tab with `preedit` at its cursor, or the configured background without a
    /// tab; returns whether the drawn cursor blinks.
    fn render(
        &mut self,
        pixels: Option<SurfacePixels>,
        view: CursorView,
        preedit: Option<&Preedit>,
    ) -> bool {
        let Some(gpu) = self.gpu.as_mut() else {
            return false;
        };
        // Tabs the shell stopped listing lost their cells; their image textures go with them.
        let tabs = &self.tabs;
        gpu.renderer.retain_images(&gpu.gl, |identity| {
            tabs.values().any(|cells| cells.identity() == identity)
        });
        if std::mem::take(&mut self.shaders_changed) {
            gpu.set_custom_shaders(&self.config.custom_shaders);
        }
        let background = premultiplied_background(&self.config.ghostty);
        let (Some(shown), Some(font), Some(pixels)) = (&self.shown, self.font.as_mut(), pixels)
        else {
            gpu.clear(background);
            return false;
        };
        let cells = self.tabs.entry(shown.id).or_default();
        let rebuilt = shown.slot.with_frame(|frame| {
            // The slot holds an empty frame until the terminal thread publishes one.
            if frame.columns() == 0 {
                return None;
            }
            font.rebuild(cells, frame, view, preedit);
            frame.clear_damage();
            Some(shows_blinking_cursor(frame))
        });
        let Some(blinking) = rebuilt else {
            gpu.clear(background);
            return false;
        };
        let metrics = self.config.surface_metrics(font.cell(), font.scale());
        let layout = surface_layout(pixels, metrics);
        gpu.draw(&font.cell_frame(cells, surface_geometry(pixels, layout)));
        blinking
    }

    /// Whether an animated custom shader should keep the shown tab drawing; a cursor motion
    /// counts as focus, since the preview asking for it holds the window's focus.
    fn shader_animates(&self, focused: bool) -> bool {
        self.shown.is_some()
            && self
                .gpu
                .as_ref()
                .is_some_and(|gpu| gpu.renderer.has_animated_shaders())
            && animation_allowed(
                self.config.ghostty.custom_shader_animation,
                focused || self.cursor_motion.is_some(),
            )
    }
}

impl<Id> SurfaceState<Id> {
    /// The shown terminal's cursor cell on a surface of `pixels`, in physical pixels.
    fn ime_cursor(&self, pixels: Option<SurfacePixels>) -> Option<ImeCursor> {
        let (shown, font, pixels) = (self.shown.as_ref()?, self.font.as_ref()?, pixels?);
        let position = shown.slot.with_frame(|frame| frame.cursor().position)?;
        let layout = surface_layout(
            pixels,
            self.config.surface_metrics(font.cell(), font.scale()),
        );
        let (width, height) = (layout.cell.width(), layout.cell.height());
        let offset = |index: u16, size: u32, padding: u32| {
            f64::from(
                u32::from(index)
                    .saturating_mul(size)
                    .saturating_add(padding),
            )
        };
        Some(ImeCursor {
            x: offset(position.column, width, layout.padding.left),
            y: offset(position.row, height, layout.padding.top),
            width: f64::from(width),
            height: f64::from(height),
        })
    }
}

/// The shown terminal's cells under surface points, and where they draw.
pub(crate) struct SurfaceCells<Id> {
    state: Rc<RefCell<SurfaceState<Id>>>,
    area: glib::WeakRef<gtk4::GLArea>,
}

impl<Id> SurfaceCells<Id> {
    /// The cell drawn at `point`, in physical pixels, with its row; `None` over the padding or
    /// without a shown terminal.
    pub(crate) fn pointed_cell(&self, point: SurfacePoint) -> Option<PointedCell> {
        let layout = self.layout()?;
        let index = |position: f32, padding: u32, size: u32| {
            let offset = f64::from(position) - f64::from(padding);
            if offset < 0.0 {
                return None;
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the offset is non-negative and the frame bounds the index"
            )]
            let index = (offset / f64::from(size)).floor().min(f64::from(u16::MAX)) as u16;
            Some(index)
        };
        let cell = TerminalCell {
            column: index(point.x, layout.padding.left, layout.cell.width())?,
            row: index(point.y, layout.padding.top, layout.cell.height())?,
        };
        let state = self.state.borrow();
        state
            .shown
            .as_ref()?
            .slot
            .with_frame(|frame| PointedCell::from_frame(frame, cell))
    }

    /// Where `columns` of `row` draw, in the area's logical pixels.
    pub(crate) fn bounds(&self, row: u16, columns: Range<u16>) -> Option<gdk::Rectangle> {
        let layout = self.layout()?;
        let scale = self.area.upgrade()?.scale_factor().max(1);
        let logical = |pixels: u32| i32::try_from(pixels).unwrap_or(i32::MAX) / scale;
        let (width, height) = (layout.cell.width(), layout.cell.height());
        let start = u32::from(columns.start)
            .saturating_mul(width)
            .saturating_add(layout.padding.left);
        let top = u32::from(row)
            .saturating_mul(height)
            .saturating_add(layout.padding.top);
        let length = u32::from(columns.end.saturating_sub(columns.start)).saturating_mul(width);
        Some(gdk::Rectangle::new(
            logical(start),
            logical(top),
            logical(length),
            logical(height),
        ))
    }

    fn layout(&self) -> Option<SurfaceLayout> {
        let pixels = surface_pixels(&self.area.upgrade()?)?;
        let state = self.state.borrow();
        let font = state.font.as_ref()?;
        Some(surface_layout(
            pixels,
            state.config.surface_metrics(font.cell(), font.scale()),
        ))
    }
}

/// Queues a render whenever the shown tab's terminal publishes a frame, then waits for that
/// render, so a terminal publishing faster than the display draws costs one render per frame.
struct FrameWatcher {
    task: glib::JoinHandle<()>,
}

impl Drop for FrameWatcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn watch_frames(
    area: glib::WeakRef<gtk4::GLArea>,
    cursor: Weak<SurfaceCursor>,
    rendered: Rc<Notify>,
    mut frame_updates: watch::Receiver<()>,
) -> glib::JoinHandle<()> {
    glib::spawn_future_local(async move {
        while frame_updates.changed().await.is_ok() {
            let (Some(area), Some(cursor)) = (area.upgrade(), cursor.upgrade()) else {
                return;
            };
            cursor.output_arrived();
            // A waiter registers when created, so the render cannot slip in before it.
            let render_finished = rendered.notified();
            area.queue_render();
            drop((area, cursor));
            render_finished.await;
        }
    })
}

/// The shown cursor's focus and blink phase, after Ghostty 1.3.1's renderer thread
/// (`src/renderer/Thread.zig`): a blinking cursor toggles every [`CURSOR_BLINK_INTERVAL`] while
/// the surface has focus, and gaining focus or receiving output shows it and restarts the
/// interval. Typing restarts it through the program's echo, as in Ghostty. The timer runs only
/// while the shown cursor blinks and the surface has focus.
struct SurfaceCursor {
    area: glib::WeakRef<gtk4::GLArea>,
    focused: Cell<bool>,
    /// Whether the last drawn frame shows a blinking cursor.
    blinking: Cell<bool>,
    blink_visible: Cell<bool>,
    blink_timer: RefCell<Option<glib::SourceId>>,
    blink_reset_at: Cell<Option<Instant>>,
}

impl SurfaceCursor {
    fn new(area: &gtk4::GLArea) -> Self {
        Self {
            area: area.downgrade(),
            focused: Cell::new(false),
            blinking: Cell::new(false),
            blink_visible: Cell::new(true),
            blink_timer: RefCell::new(None),
            blink_reset_at: Cell::new(None),
        }
    }

    fn view(&self) -> CursorView {
        CursorView {
            focused: self.focused.get(),
            blink_visible: self.blink_visible.get(),
        }
    }

    fn set_focused(self: &Rc<Self>, focused: bool) {
        if self.focused.replace(focused) == focused {
            return;
        }
        self.stop_blinking();
        self.sync_blinking();
        if let Some(area) = self.area.upgrade() {
            area.queue_render();
        }
    }

    fn set_blinking(self: &Rc<Self>, blinking: bool) {
        self.blinking.set(blinking);
        self.sync_blinking();
    }

    fn output_arrived(self: &Rc<Self>) {
        if self.blink_timer.borrow().is_none() {
            return;
        }
        let now = Instant::now();
        let recently_reset = self.blink_reset_at.get().is_some_and(|reset_at| {
            now.duration_since(reset_at) <= CURSOR_BLINK_OUTPUT_RESET_INTERVAL_MIN
        });
        if recently_reset {
            return;
        }
        self.blink_reset_at.set(Some(now));
        self.stop_blinking();
        self.sync_blinking();
    }

    /// Starts the timer, showing the cursor, when it should run and stops it when it should not.
    fn sync_blinking(self: &Rc<Self>) {
        let wanted = self.focused.get() && self.blinking.get();
        if wanted == self.blink_timer.borrow().is_some() {
            return;
        }
        if !wanted {
            self.stop_blinking();
            return;
        }
        self.blink_visible.set(true);
        let cursor = Rc::downgrade(self);
        let timer = glib::timeout_add_local(CURSOR_BLINK_INTERVAL, move || {
            // Dropping the cursor removes the timer first.
            let Some(cursor) = cursor.upgrade() else {
                return glib::ControlFlow::Break;
            };
            cursor.blink_visible.set(!cursor.blink_visible.get());
            if let Some(area) = cursor.area.upgrade() {
                area.queue_render();
            }
            glib::ControlFlow::Continue
        });
        self.blink_timer.replace(Some(timer));
    }

    /// Stops the timer and leaves the cursor shown.
    fn stop_blinking(&self) {
        if let Some(timer) = self.blink_timer.take() {
            timer.remove();
        }
        self.blink_visible.set(true);
    }
}

impl Drop for SurfaceCursor {
    fn drop(&mut self) {
        self.stop_blinking();
    }
}

/// The renderer and the GL entry points of the area's context.
struct Gpu {
    gl: glow::Context,
    renderer: CellRenderer,
    /// Only the first failed draw is logged, since a broken driver fails every frame.
    draw_failed: bool,
    /// Keeps the resolved function pointers valid for the context's lifetime.
    _epoxy: Library,
}

#[derive(Debug, thiserror::Error)]
enum GpuError {
    #[error("loading {EPOXY_LIBRARY}: {0}")]
    Epoxy(#[from] libloading::Error),
    #[error(transparent)]
    Renderer(#[from] CellRendererError),
}

impl Gpu {
    /// Requires the area's GL context to be current.
    fn new() -> Result<Self, GpuError> {
        // SAFETY: GTK already links libepoxy, so opening it runs no new initializers.
        let epoxy = unsafe { Library::new(EPOXY_LIBRARY) }?;
        // SAFETY: the caller made a GL context current, and every pointer comes from libepoxy's
        // dispatch table for that name or is null.
        let gl = unsafe { glow::Context::from_loader_function(|name| entry_point(&epoxy, name)) };
        let renderer = CellRenderer::new(&gl)?;
        Ok(Self {
            gl,
            renderer,
            draw_failed: false,
            _epoxy: epoxy,
        })
    }

    /// Runs the translated custom shaders after the cells; when the driver rejects one, the
    /// cells draw without any.
    fn set_custom_shaders(&mut self, shaders: &[CustomShader]) {
        if let Err(error) = self.renderer.set_custom_shaders(&self.gl, shaders) {
            eprintln!("custom shaders do not run: {error}");
        }
    }

    /// Draws into the framebuffer GTK bound for the area.
    fn draw(&mut self, frame: &CellFrame<'_>) {
        if let Err(error) = self.renderer.draw(&self.gl, frame)
            && !std::mem::replace(&mut self.draw_failed, true)
        {
            eprintln!("drawing the terminal failed, and later failures go unreported: {error}");
        }
    }

    fn clear(&self, [red, green, blue, alpha]: [f32; 4]) {
        // SAFETY: GTK makes the area's context current before emitting `render`.
        unsafe {
            self.gl.clear_color(red, green, blue, alpha);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    /// Frees the GPU objects; requires the area's GL context to be current.
    fn destroy(self) {
        self.renderer.destroy(&self.gl);
    }
}

fn realize<Id>(area: &gtk4::GLArea, state: &RefCell<SurfaceState<Id>>) {
    area.make_current();
    // GTK stores context creation failures on the area and draws them in place of the surface.
    if let Some(error) = area.error() {
        eprintln!("the terminal has no OpenGL context, so it draws nothing: {error}");
        return;
    }
    match Gpu::new() {
        Ok(mut gpu) => {
            let mut state = state.borrow_mut();
            gpu.set_custom_shaders(&state.config.custom_shaders);
            gpu.renderer.set_cursor_motion(state.cursor_motion);
            state.shaders_changed = false;
            state.gpu = Some(gpu);
        }
        Err(error) => {
            eprintln!("the terminal renderer did not start, so it draws nothing: {error}");
            area.set_error(Some(&glib::Error::new(
                gdk::GLError::NotAvailable,
                &error.to_string(),
            )));
        }
    }
}

/// Runs before GTK's own unrealize handler destroys the context.
fn unrealize<Id>(area: &gtk4::GLArea, state: &RefCell<SurfaceState<Id>>) {
    let Some(gpu) = state.borrow_mut().gpu.take() else {
        return;
    };
    area.make_current();
    match area.error() {
        None => gpu.destroy(),
        Some(error) => eprintln!("the terminal renderer's GPU objects leaked: {error}"),
    }
}

/// The configured font at `scale`, at `adjusted_points` when a binding chose the size.
fn reloaded_font(
    config: &GhosttyConfig,
    scale: ContentScale,
    adjusted_points: Option<f32>,
) -> Result<TerminalFont, MeasureCellError> {
    let mut font = TerminalFont::new(config, scale)?;
    if let Some(points) = adjusted_points {
        font.set_points(points);
    }
    Ok(font)
}

/// libepoxy exports each GL function as a function-pointer variable named `epoxy_<name>`.
fn entry_point(epoxy: &Library, name: &str) -> *const c_void {
    let symbol = format!("{EPOXY_SYMBOL_PREFIX}{name}");
    // SAFETY: the symbol, when present, is a data symbol holding a function pointer.
    match unsafe { epoxy.get::<*const *const c_void>(symbol.as_bytes()) } {
        // SAFETY: the variable lives in the loaded library and holds a valid dispatch pointer.
        Ok(variable) => unsafe { **variable },
        Err(_) => std::ptr::null(),
    }
}

/// The area's size in physical pixels; `None` before its first allocation.
fn surface_pixels(area: &gtk4::GLArea) -> Option<SurfacePixels> {
    let scale = area.scale_factor();
    physical_pixels(
        area.width().saturating_mul(scale),
        area.height().saturating_mul(scale),
        scale,
    )
}

/// `width` and `height` in physical pixels at the widget's `scale` factor.
pub(crate) fn physical_pixels(width: i32, height: i32, scale: i32) -> Option<SurfacePixels> {
    let positive = |length: i32| u32::try_from(length).ok().filter(|length| *length > 0);
    Some(SurfacePixels {
        width: positive(width)?,
        height: positive(height)?,
        scale: NonZeroU32::new(positive(scale)?)?,
    })
}

/// Follows focus entering or leaving the area; entering counts only in an active window.
fn focus_handler(
    cursor: &Rc<SurfaceCursor>,
    input: &Rc<TerminalInput>,
    entered: bool,
) -> impl Fn(&gtk4::EventControllerFocus) + 'static {
    let cursor = Rc::downgrade(cursor);
    let input = Rc::downgrade(input);
    move |controller| {
        let (Some(cursor), Some(input)) = (cursor.upgrade(), input.upgrade()) else {
            return;
        };
        let focused = entered
            && controller
                .widget()
                .is_some_and(|area| window_is_active(&area));
        cursor.set_focused(focused);
        input.set_focused(focused);
    }
}

/// Keyboard input reaches the area only while it has its window's focus and the window is active.
fn has_input_focus(area: &gtk4::GLArea) -> bool {
    area.has_focus() && window_is_active(area)
}

fn window_is_active(widget: &impl IsA<gtk4::Widget>) -> bool {
    widget
        .root()
        .and_downcast::<gtk4::Window>()
        .is_some_and(|window| window.is_active())
}

/// Whether `frame` shows a cursor that blinks; one scrolled out of view or hidden does not.
fn shows_blinking_cursor(frame: &RenderFrame) -> bool {
    let cursor = frame.cursor();
    cursor.position.is_some() && cursor.visible && cursor.blinking
}

fn surface_geometry(pixels: SurfacePixels, layout: SurfaceLayout) -> SurfaceGeometry {
    let padding = layout.padding;
    SurfaceGeometry {
        width: pixels.width,
        height: pixels.height,
        padding: SurfacePadding {
            top: padding.top,
            right: padding.right,
            bottom: padding.bottom,
            left: padding.left,
        },
    }
}

/// The configured background at its `background-opacity`, premultiplied as GTK composites the
/// area.
fn premultiplied_background(config: &GhosttyConfig) -> [f32; 4] {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the opacity lies between 0 and 1"
    )]
    let alpha = config.background_opacity.value() as f32;
    let [red, green, blue] = config
        .background
        .components()
        .map(|component| f32::from(component) / 255.0 * alpha);
    [red, green, blue, alpha]
}
