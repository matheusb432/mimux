//! The window's one [`TerminalCanvas`], which draws whichever tab the window shows, and the
//! font, cell, and GPU state behind it.
//!
//! The renderer's GPU objects belong to the canvas's GL context: they are created when the
//! canvas realizes and freed when it unrealizes, with the context current, as [`CellRenderer`]
//! requires. The canvas draws at its surface's scale, fractional ones included, so every
//! conversion between the widget's logical pixels and the terminal's framebuffer goes through
//! the [`SurfacePixels`] it draws.
//!
//! The window's [`TerminalFont`] builds every tab's cells; each tab keeps only CPU-side
//! [`TerminalCells`], rebuilt from its frame's damaged rows before each draw and released once the
//! shell stops listing the tab, which is after its workers stopped; the next render frees the
//! released tab's image textures.
//!
//! The canvas renders when the shown tab's terminal publishes a frame, at most once per drawn
//! frame, and when it resizes, the shown tab changes, focus changes, the cursor blinks, or an
//! input method's preedit changes, and at `custom-shader-fps` while an animated custom shader
//! runs. Hidden tabs are never rebuilt; their frames keep accumulating damage until they show
//! again. [`TerminalInput`] sends the canvas's keyboard, pointer, and focus input to the shown
//! tab's terminal, after the window's keybindings.
//!
//! A reloaded configuration replaces the font, colors, padding, cursor settings, custom shaders,
//! and keybindings of every tab at once; a font size a binding chose survives it, as in Ghostty.
//! It opens the font's faces anew only when it chooses other faces, and compiles the custom
//! shaders anew only when they changed.
//!
//! A column over the canvas's start edge, such as the Agents sidebar, insets the grid of every
//! tab, and so does a band over its top edge, such as the session window's top bar. The canvas
//! blurs its custom shader picture beneath the column's glass, beneath the band, beneath a panel
//! the window's overlay layer shows over it, and beneath the cards over the stage, each in its
//! own pane. Focus within the column counts as the terminal's for `custom-shader-animation`, so
//! the picture behind the glass keeps moving.
//!
//! Tabs are keyed by `Id`: the session window's tab ids, or `()` for the development window's
//! one terminal.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::Hash,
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
use mimux_terminal_engine::{CellPixelSize, RenderFrame, SurfaceLayout, SurfacePoint};
use mimux_terminal_renderer::{
    cells::{Preedit, TerminalCells},
    font::ContentScale,
    opengl::{
        CellFrame, CellRenderer, CellRendererError, CustomProgramBinary, GLASS_PANES_MAX,
        GlassPane, SurfaceGeometry, SurfacePadding,
    },
    shadertoy::{CustomShader, cursor_motion::CursorMotion},
};
use tokio::sync::{Notify, watch};

use crate::{
    frame_probe::{self, DrawRelay, FrameProbe, FrameStage},
    glass_look::{BandGlass, ColumnGlass, PanelGlass},
    shader_animation::{CursorHopFrames, ShaderAnimation, animation_allowed},
    shader_workshop::{ShaderWorkshop, WorkshopError},
    stage_card_glass::StageCard,
    surface_layout::{StartColumn, SurfaceMetrics, SurfacePixels, surface_layout_below},
    terminal_canvas::{self, TerminalCanvas},
    terminal_config::TerminalConfig,
    terminal_font::TerminalFont,
    terminal_input::{BindingWindow, ImeCursor, PathPointer, TerminalInput},
};

/// Ghostty 1.4.0's `CURSOR_BLINK_INTERVAL` in `src/renderer/Thread.zig`.
const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(600);
/// Ghostty 1.4.0's `processOutputLocked` in `src/termio/Termio.zig` restarts the blink on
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
    canvas: TerminalCanvas,
    state: Rc<RefCell<SurfaceState<Id>>>,
    cursor: Rc<SurfaceCursor>,
    input: Rc<TerminalInput>,
    /// Wakes the shown tab's frame watcher once a render consumed its update.
    rendered: Rc<Notify>,
    frame_watcher: RefCell<Option<FrameWatcher>>,
    cursor_hops: CursorHopFrames,
    /// Runs once a painted frame first showed a tab's program output.
    output_painted: OutputPaintedHook<Id>,
}

/// Receives the tab whose program output a painted frame first showed, and when it painted.
type OutputPaintedHook<Id> = Rc<RefCell<Option<Box<dyn FnOnce(Id, Instant)>>>>;

/// When the renderer started for the canvas's GL context, and how long that took.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RendererStart {
    pub(crate) finished: Instant,
    /// Starting the renderer, the custom shaders' compilation included.
    pub(crate) setup: Duration,
    /// Compiling and linking the custom shaders' programs.
    pub(crate) shader_compile: Duration,
}

impl<Id: Copy + Eq + Hash + 'static> TerminalSurface<Id> {
    /// Opens the configured fonts at the configuration's initial scale; without them the canvas
    /// draws only the background.
    pub(crate) fn new(config: TerminalConfig) -> Self {
        let canvas = TerminalCanvas::new();
        let font = match TerminalFont::new(&config.ghostty, config.initial_scale()) {
            Ok(font) => Some(font),
            Err(error) => {
                eprintln!("the terminal font did not load, so terminals draw no text: {error}");
                None
            }
        };
        let keybindings = config.keybindings.clone();
        let tab_swipes = config.ghostty.gtk_horizontal_tab_scroll;
        let state = Rc::new(RefCell::new(SurfaceState {
            config,
            font,
            font_size_adjusted: false,
            shaders_changed: false,
            links: ShaderLinks::new(&canvas),
            cursor_motion: None,
            start_column: StartColumn::default(),
            glass: None,
            top_band: None,
            panes_glass: PanesGlass::default(),
            focus_beside: false,
            tabs: HashMap::new(),
            shown: None,
            gpu: None,
            renderer_start: None,
        }));
        let cursor = Rc::new(SurfaceCursor::new(&canvas));
        let input = TerminalInput::attach(&canvas, keybindings, {
            let state = Rc::clone(&state);
            let canvas = canvas.downgrade();
            move || {
                let pixels = canvas.upgrade()?.pixels();
                // Input method and focus signals can arrive while the state is being changed; the
                // next report places the input method then.
                state.try_borrow().ok()?.ime_cursor(pixels)
            }
        });
        input.set_tab_swipes(tab_swipes);
        let rendered = Rc::new(Notify::new());
        let output_painted: OutputPaintedHook<Id> = Rc::default();
        canvas.connect_realize({
            let state = Rc::clone(&state);
            move |canvas| realize(canvas, &state)
        });
        canvas.connect_unrealize({
            let state = Rc::clone(&state);
            move |canvas| unrealize(canvas, &state)
        });
        canvas.connect_render({
            let state = Rc::clone(&state);
            let cursor = Rc::clone(&cursor);
            let input = Rc::clone(&input);
            let rendered = Rc::clone(&rendered);
            let output_painted = Rc::clone(&output_painted);
            let animation = ShaderAnimation::new(&canvas);
            move |canvas, pixels| {
                let view = cursor.view();
                let probe = canvas.frame_probe();
                let drawn = state.borrow_mut().render(
                    pixels,
                    view,
                    input.preedit().as_ref(),
                    probe.as_deref(),
                );
                cursor.set_blinking(drawn.cursor_blinks);
                report_output_painted(canvas, drawn.output_of, &output_painted);
                let animating = state.borrow().shader_animates(view.focused);
                let rate = state.borrow().config.ghostty.custom_shader_fps;
                animation.frame_drawn(animating, rate);
                // A drawn frame may have replaced the path under a resting pointer.
                input.repoint_paths();
                rendered.notify_waiters();
            }
        });
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_enter(focus_handler(&cursor, &input, true));
        focus.connect_leave(focus_handler(&cursor, &input, false));
        canvas.add_controller(focus);
        let cursor_hops = CursorHopFrames::new(&canvas);
        Self {
            canvas,
            state,
            cursor,
            input,
            rendered,
            frame_watcher: RefCell::new(None),
            cursor_hops,
            output_painted,
        }
    }

    /// Runs `hook` once, after the first painted frame that shows a tab's program output, with
    /// that tab and when the frame painted.
    pub(crate) fn on_first_output_painted(&self, hook: impl FnOnce(Id, Instant) + 'static) {
        self.output_painted.replace(Some(Box::new(hook)));
    }

    /// When the renderer started for the canvas's GL context; `None` before the canvas realized or
    /// when its renderer did not start.
    pub(crate) fn renderer_start(&self) -> Option<RendererStart> {
        self.state.borrow().renderer_start
    }

    pub(crate) const fn widget(&self) -> &TerminalCanvas {
        &self.canvas
    }

    /// The pixels the canvas covers; `None` before it lies on a surface.
    pub(crate) fn pixels(&self) -> Option<SurfacePixels> {
        self.canvas.pixels()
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
        state.grid_layout(cell, scale, pixels)
    }

    /// Keeps every tab's grid beside `column` from the next layout on; returns whether that
    /// changes anything, in which case the caller lays the shown terminal out again.
    pub(crate) fn set_start_column(&self, column: StartColumn) -> bool {
        let changed = self.state.borrow_mut().start_column != column;
        if changed {
            self.state.borrow_mut().start_column = column;
            self.canvas.queue_draw();
        }
        changed
    }

    /// Keeps every tab's grid below `band` from the next layout on and blurs the custom shader
    /// picture beneath it from the next frame on, or neither; returns whether that moves the
    /// grid, in which case the caller lays the shown terminal out again.
    pub(crate) fn set_top_band(&self, band: Option<BandGlass>) -> bool {
        let previous = std::mem::replace(&mut self.state.borrow_mut().top_band, band);
        if previous == band {
            return false;
        }
        self.canvas.queue_draw();
        previous.map(|band| band.height) != band.map(|band| band.height)
    }

    /// Blurs the custom shader picture beneath `glass` from the next frame on, or nothing.
    pub(crate) fn set_glass(&self, glass: Option<ColumnGlass>) {
        let changed = self.state.borrow().glass != glass;
        if changed {
            self.state.borrow_mut().glass = glass;
            self.canvas.queue_draw();
        }
    }

    /// Blurs the custom shader picture beneath a panel's `glass` from the next frame on, or
    /// nothing.
    pub(crate) fn set_panel_glass(&self, glass: Option<PanelGlass>) {
        // Bound first, since a borrow in the call's argument would outlive it.
        let panes = PanesGlass {
            panel: glass,
            ..self.state.borrow().panes_glass
        };
        self.set_panes_glass(panes);
    }

    /// Blurs the custom shader picture beneath `card`'s `glass` from the next frame on, or
    /// nothing.
    pub(crate) fn set_card_glass(&self, card: StageCard, glass: Option<PanelGlass>) {
        let mut panes = self.state.borrow().panes_glass;
        match card {
            StageCard::Palette => panes.palette = glass,
            StageCard::TaskPicker => panes.task_picker = glass,
            StageCard::ShaderStrip => panes.shader_strip = glass,
        }
        self.set_panes_glass(panes);
    }

    fn set_panes_glass(&self, panes: PanesGlass) {
        let changed = self.state.borrow().panes_glass != panes;
        if changed {
            self.state.borrow_mut().panes_glass = panes;
            self.canvas.queue_draw();
        }
    }

    /// Whether the canvas blurs what lies beneath glass over it: a tab shows, and its renderer runs
    /// custom shaders whose glass passes work.
    pub(crate) fn blurs_glass(&self) -> bool {
        let state = self.state.borrow();
        state.shown.is_some()
            && state
                .gpu
                .as_ref()
                .is_some_and(|gpu| gpu.renderer.draws_glass())
    }

    /// Follows whether the keyboard is within a widget beside the terminal, such as the Agents
    /// column, which counts as the terminal's focus for animating custom shaders.
    pub(crate) fn set_focus_beside(&self, focused: bool) {
        let changed =
            std::mem::replace(&mut self.state.borrow_mut().focus_beside, focused) != focused;
        if changed {
            self.canvas.queue_draw();
        }
    }

    /// Draws `shown` from now on, or the background without it; the canvas's input reaches it.
    /// Returns whether it shows a tab it did not show before, which the caller gives the keyboard
    /// unless something over the terminal holds it.
    pub(crate) fn show(&self, shown: Option<&ShownTerminal<Id>>) -> bool {
        self.input
            .set_target(shown.map(|shown| shown.input.clone()));
        let id = shown.map(|shown| shown.id);
        {
            let mut state = self.state.borrow_mut();
            if state.shown.as_ref().map(|frame| frame.id) == id {
                return false;
            }
            state.shown = shown.map(|shown| ShownFrame {
                id: shown.id,
                slot: shown.frame.clone(),
            });
        }
        self.frame_watcher.replace(shown.map(|shown| FrameWatcher {
            task: watch_frames(
                self.canvas.downgrade(),
                Rc::downgrade(&self.cursor),
                Rc::clone(&self.rendered),
                shown.frame.clone(),
                shown.frame_updates.clone(),
            ),
        }));
        self.canvas.queue_draw();
        shown.is_some()
    }

    /// Releases the cells of tabs the shell no longer lists.
    pub(crate) fn retain_tabs(&self, listed: impl Fn(Id) -> bool) {
        self.state.borrow_mut().tabs.retain(|id, _| listed(*id));
    }

    /// Follows the window becoming active or inactive.
    pub(crate) fn update_focus(&self) {
        let focused = has_input_focus(&self.canvas);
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
            canvas: self.canvas.downgrade(),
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
        !self.canvas.has_focus() && self.input.window_key(controller, keyval, keycode, state)
    }

    /// Changes the font size of every terminal the canvas draws, as a font size binding asks; the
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
        self.canvas.queue_draw();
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
        self.canvas.queue_draw();
    }

    /// Links the programs of new custom shaders in `workshop` from now on, so frames keep the
    /// shaders that ran while they link.
    pub(crate) fn set_shader_workshop(&self, workshop: Rc<ShaderWorkshop>) {
        self.state.borrow_mut().links.workshop = Some(workshop);
    }

    /// Draws every tab with a reloaded configuration from now on; the caller lays the shown
    /// terminal out again. A font that does not load keeps the previous one.
    pub(crate) fn apply_config(&self, config: TerminalConfig) {
        self.input.set_keybindings(config.keybindings.clone());
        self.input
            .set_tab_swipes(config.ghostty.gtk_horizontal_tab_scroll);
        {
            let mut state = self.state.borrow_mut();
            let state = &mut *state;
            let reloaded = match state.font.as_mut() {
                Some(font) => {
                    let adjusted_points = state.font_size_adjusted.then(|| font.points());
                    font.reconfigure(&config.ghostty, adjusted_points)
                }
                None => TerminalFont::new(&config.ghostty, config.initial_scale())
                    .map(|font| state.font = Some(font)),
            };
            if let Err(error) = reloaded {
                eprintln!("the reloaded terminal font did not load, so it stays: {error}");
            }
            state.shaders_changed |= state.config.custom_shaders != config.custom_shaders;
            state.config = config;
        }
        self.canvas.queue_draw();
    }
}

struct SurfaceState<Id> {
    config: TerminalConfig,
    /// Absent when the configured fonts did not load.
    font: Option<TerminalFont>,
    /// Whether a binding changed the font size, which a reloaded configuration keeps.
    font_size_adjusted: bool,
    /// Whether the configuration's custom shaders changed since the GPU was asked for them.
    shaders_changed: bool,
    /// Where the programs of asked shaders the GPU lacks link.
    links: ShaderLinks,
    /// Moves the cursor custom shaders read while a shader preview asks for motion.
    cursor_motion: Option<CursorMotion>,
    /// The column over the canvas's start edge that every grid lies beside.
    start_column: StartColumn,
    /// The glass beneath that column, whose picture the canvas blurs.
    glass: Option<ColumnGlass>,
    /// The band over the canvas's top edge that every grid lies below, whose picture the canvas
    /// blurs.
    top_band: Option<BandGlass>,
    /// The glass beneath a panel and the stage's cards over the canvas.
    panes_glass: PanesGlass,
    /// Whether the keyboard is within a widget beside the terminal.
    focus_beside: bool,
    tabs: HashMap<Id, TerminalCells>,
    shown: Option<ShownFrame<Id>>,
    /// Present while the canvas is realized with a usable context.
    gpu: Option<Gpu>,
    /// When the renderer first started.
    renderer_start: Option<RendererStart>,
}

/// The glass beneath the overlay layer's panel and each card over the stage, which blur in their
/// own panes after the top band's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PanesGlass {
    panel: Option<PanelGlass>,
    palette: Option<PanelGlass>,
    task_picker: Option<PanelGlass>,
    shader_strip: Option<PanelGlass>,
}

impl PanesGlass {
    /// The panes on a surface of `pixels`: `band`'s, then the panel's and each card's.
    fn panes(
        self,
        band: Option<BandGlass>,
        pixels: SurfacePixels,
    ) -> [Option<GlassPane>; GLASS_PANES_MAX] {
        let [panel, palette, task_picker, shader_strip] = [
            self.panel,
            self.palette,
            self.task_picker,
            self.shader_strip,
        ]
        .map(|glass| glass.map(|glass| glass.pane(pixels)));
        [
            band.map(|band| band.pane(pixels)),
            panel,
            palette,
            task_picker,
            shader_strip,
        ]
    }
}

/// What one render drew.
#[derive(Clone, Copy, Debug)]
struct Drawn<Id> {
    /// Whether the drawn cursor blinks.
    cursor_blinks: bool,
    /// The shown tab, when the frame drawn for it shows its program's output.
    output_of: Option<Id>,
}

impl<Id> Drawn<Id> {
    const NOTHING: Self = Self {
        cursor_blinks: false,
        output_of: None,
    };
}

struct ShownFrame<Id> {
    id: Id,
    slot: FrameSlot,
}

impl<Id: Copy + Eq + Hash> SurfaceState<Id> {
    /// Draws the shown tab with `preedit` at its cursor, or the configured background without a
    /// tab, telling `probe` as its stages end.
    fn render(
        &mut self,
        pixels: SurfacePixels,
        view: CursorView,
        preedit: Option<&Preedit>,
        probe: Option<&dyn FrameProbe>,
    ) -> Drawn<Id> {
        let Some(gpu) = self.gpu.as_mut() else {
            return Drawn::NOTHING;
        };
        // Tabs the shell stopped listing lost their cells; their image textures go with them.
        let tabs = &self.tabs;
        gpu.renderer.retain_images(&gpu.gl, |identity| {
            tabs.values().any(|cells| cells.identity() == identity)
        });
        if std::mem::take(&mut self.shaders_changed) {
            let missing = gpu.ask_custom_shaders(&self.config.custom_shaders);
            self.links.link(&self.config.custom_shaders, missing, gpu);
        }
        self.links.take_answers(gpu);
        gpu.advance_custom_shaders();
        frame_probe::mark(probe, &gpu.gl, FrameStage::Prepared);
        let background = premultiplied_background(&self.config.ghostty);
        let (Some(shown), Some(font)) = (&self.shown, self.font.as_mut()) else {
            gpu.clear(background);
            return Drawn::NOTHING;
        };
        let cells = self.tabs.entry(shown.id).or_default();
        let rebuilt = shown.slot.draw(|frame| {
            // The slot holds an empty frame until the terminal thread publishes one.
            if frame.columns() == 0 {
                return None;
            }
            font.rebuild(cells, frame, view, preedit);
            Some(Drawn {
                cursor_blinks: shows_blinking_cursor(frame),
                output_of: shown.slot.output_published().map(|_| shown.id),
            })
        });
        frame_probe::mark(probe, &gpu.gl, FrameStage::CellsRebuilt);
        let Some(drawn) = rebuilt else {
            gpu.clear(background);
            return Drawn::NOTHING;
        };
        let metrics = surface_metrics(
            &self.config,
            self.start_column,
            (font.cell(), font.scale()),
            pixels,
        );
        let layout = surface_layout_below(pixels, metrics, band_inset(self.top_band, pixels));
        let glass = self.glass.map(|glass| glass.strip(pixels));
        let panes = self.panes_glass.panes(self.top_band, pixels);
        gpu.draw(
            &font.cell_frame(cells, surface_geometry(pixels, layout), glass, panes),
            probe,
        );
        drawn
    }

    /// Whether an animated custom shader should keep the shown tab drawing; a cursor motion
    /// counts as focus, since the preview asking for it holds the window's focus, and so does
    /// focus within a widget beside the terminal.
    fn shader_animates(&self, focused: bool) -> bool {
        self.shown.is_some()
            && self
                .gpu
                .as_ref()
                .is_some_and(|gpu| gpu.renderer.has_animated_shaders())
            && animation_allowed(
                self.config.ghostty.custom_shader_animation,
                focused || self.focus_beside || self.cursor_motion.is_some(),
            )
    }
}

impl<Id> SurfaceState<Id> {
    /// The layout of a surface of `pixels` whose font measures `cell` at `scale`, beside the
    /// start column and below the top band.
    fn grid_layout(
        &self,
        cell: CellPixelSize,
        scale: ContentScale,
        pixels: SurfacePixels,
    ) -> SurfaceLayout {
        surface_layout_below(
            pixels,
            surface_metrics(&self.config, self.start_column, (cell, scale), pixels),
            band_inset(self.top_band, pixels),
        )
    }

    /// The shown terminal's cursor cell on a surface of `pixels`, in the canvas's logical pixels.
    fn ime_cursor(&self, pixels: Option<SurfacePixels>) -> Option<ImeCursor> {
        let (shown, font, pixels) = (self.shown.as_ref()?, self.font.as_ref()?, pixels?);
        let position = shown.slot.with_frame(|frame| frame.cursor().position)?;
        let layout = self.grid_layout(font.cell(), font.scale(), pixels);
        let (width, height) = (layout.cell.width(), layout.cell.height());
        let offset = |index: u16, size: u32, padding: u32| {
            f64::from(
                u32::from(index)
                    .saturating_mul(size)
                    .saturating_add(padding),
            )
        };
        let (x, y) = pixels.logical_point(
            offset(position.column, width, layout.padding.left),
            offset(position.row, height, layout.padding.top),
        );
        Some(ImeCursor {
            x,
            y,
            width: pixels.scale.logical_f64(f64::from(width)),
            height: pixels.scale.logical_f64(f64::from(height)),
        })
    }
}

/// The shown terminal's cells under surface points, and where they draw.
pub(crate) struct SurfaceCells<Id> {
    state: Rc<RefCell<SurfaceState<Id>>>,
    canvas: glib::WeakRef<TerminalCanvas>,
}

impl<Id> SurfaceCells<Id> {
    /// The cell drawn at `point`, in physical pixels, with its row; `None` over the padding or
    /// without a shown terminal.
    pub(crate) fn pointed_cell(&self, point: SurfacePoint) -> Option<PointedCell> {
        let pixels = self.canvas.upgrade()?.pixels()?;
        let cell = cell_at(&self.layout(pixels)?, point)?;
        let state = self.state.borrow();
        state
            .shown
            .as_ref()?
            .slot
            .with_frame(|frame| PointedCell::from_frame(frame, cell))
    }

    /// Where `columns` of `row` draw, in the canvas's logical pixels.
    pub(crate) fn bounds(&self, row: u16, columns: Range<u16>) -> Option<gdk::Rectangle> {
        let pixels = self.canvas.upgrade()?.pixels()?;
        Some(cell_bounds(&self.layout(pixels)?, pixels, row, columns))
    }

    fn layout(&self, pixels: SurfacePixels) -> Option<SurfaceLayout> {
        let state = self.state.borrow();
        let font = state.font.as_ref()?;
        Some(state.grid_layout(font.cell(), font.scale(), pixels))
    }
}

/// The logical rectangle that covers every framebuffer pixel `layout` draws `columns` of `row` on,
/// on a surface of `pixels`.
fn cell_bounds(
    layout: &SurfaceLayout,
    pixels: SurfacePixels,
    row: u16,
    columns: Range<u16>,
) -> gdk::Rectangle {
    let (width, height) = (layout.cell.width(), layout.cell.height());
    let start = u32::from(columns.start)
        .saturating_mul(width)
        .saturating_add(layout.padding.left);
    let top = u32::from(row)
        .saturating_mul(height)
        .saturating_add(layout.padding.top);
    let length = u32::from(columns.end.saturating_sub(columns.start)).saturating_mul(width);
    let (x, width) = pixels.logical_span_x(start, length);
    let (y, height) = pixels.logical_span_y(top, height);
    gdk::Rectangle::new(x, y, width, height)
}

/// The cell `layout` draws at `point`, in physical pixels; `None` over the padding before the
/// grid, which holds any column over the start edge. The frame bounds the cell beyond the grid.
fn cell_at(layout: &SurfaceLayout, point: SurfacePoint) -> Option<TerminalCell> {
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
    Some(TerminalCell {
        column: index(point.x, layout.padding.left, layout.cell.width())?,
        row: index(point.y, layout.padding.top, layout.cell.height())?,
    })
}

/// Queues a render whenever the shown tab's terminal publishes a frame, then waits for that
/// render, so a terminal publishing faster than the display draws costs one render per frame. An
/// update a render already drew, as when the terminal published again before the queued render,
/// queues none.
struct FrameWatcher {
    task: glib::JoinHandle<()>,
}

impl Drop for FrameWatcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn watch_frames(
    canvas: glib::WeakRef<TerminalCanvas>,
    cursor: Weak<SurfaceCursor>,
    rendered: Rc<Notify>,
    frame: FrameSlot,
    mut frame_updates: watch::Receiver<()>,
) -> glib::JoinHandle<()> {
    glib::spawn_future_local(async move {
        while frame_updates.changed().await.is_ok() {
            let (Some(canvas), Some(cursor)) = (canvas.upgrade(), cursor.upgrade()) else {
                return;
            };
            cursor.output_arrived();
            if !frame.undrawn() {
                continue;
            }
            // A waiter registers when created, so the render cannot slip in before it.
            let render_finished = rendered.notified();
            canvas.queue_draw();
            drop((canvas, cursor));
            render_finished.await;
        }
    })
}

/// The shown cursor's focus and blink phase, after Ghostty 1.4.0's renderer thread
/// (`src/renderer/Thread.zig`): a blinking cursor toggles every [`CURSOR_BLINK_INTERVAL`] while
/// the surface has focus, and gaining focus or receiving output shows it and restarts the
/// interval. Typing restarts it through the program's echo, as in Ghostty. The timer runs only
/// while the shown cursor blinks and the surface has focus.
struct SurfaceCursor {
    canvas: glib::WeakRef<TerminalCanvas>,
    focused: Cell<bool>,
    /// Whether the last drawn frame shows a blinking cursor.
    blinking: Cell<bool>,
    blink_visible: Cell<bool>,
    blink_timer: RefCell<Option<glib::SourceId>>,
    blink_reset_at: Cell<Option<Instant>>,
}

impl SurfaceCursor {
    fn new(canvas: &TerminalCanvas) -> Self {
        Self {
            canvas: canvas.downgrade(),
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
        if let Some(canvas) = self.canvas.upgrade() {
            canvas.queue_draw();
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
            if let Some(canvas) = cursor.canvas.upgrade() {
                canvas.queue_draw();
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

/// The renderer and the GL entry points of the canvas's context.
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
    #[error("loading the OpenGL entry points: {0}")]
    Epoxy(#[from] libloading::Error),
    #[error(transparent)]
    Renderer(#[from] CellRendererError),
}

impl Gpu {
    /// Requires the canvas's GL context to be current.
    fn new() -> Result<Self, GpuError> {
        let (gl, epoxy) = terminal_canvas::load_epoxy_gl()?;
        let renderer = CellRenderer::new(&gl)?;
        Ok(Self {
            gl,
            renderer,
            draw_failed: false,
            _epoxy: epoxy,
        })
    }

    /// Runs the translated custom shaders after the cells, linking here any program the renderer
    /// lacks; when the driver rejects one, the cells draw without any.
    fn set_custom_shaders(&mut self, shaders: &[CustomShader]) {
        if let Err(error) = self.renderer.set_custom_shaders(&self.gl, shaders) {
            eprintln!("custom shaders do not run: {error}");
        }
    }

    /// Asks for the translated custom shaders to run once the renderer holds their programs,
    /// keeping the ones that run until then; returns the shaders whose programs it lacks.
    fn ask_custom_shaders(&mut self, shaders: &[CustomShader]) -> Vec<CustomShader> {
        self.renderer
            .ask_custom_shaders(&self.gl, shaders)
            .unwrap_or_else(|error| {
                eprintln!("custom shaders do not run: {error}");
                Vec::new()
            })
    }

    /// Links the asked shaders' missing programs here, waiting for the driver.
    fn link_custom_programs(&mut self) {
        if let Err(error) = self.renderer.link_custom_programs(&self.gl) {
            eprintln!("custom shaders do not run: {error}");
        }
    }

    /// Runs the asked shaders once the renderer holds their programs.
    fn advance_custom_shaders(&mut self) {
        if let Err(error) = self.renderer.advance_custom_shaders(&self.gl) {
            eprintln!("custom shaders do not run: {error}");
        }
    }

    /// Draws into the framebuffer the canvas bound for the frame, telling `probe` as the
    /// renderer's stages end.
    fn draw(&mut self, frame: &CellFrame<'_>, probe: Option<&dyn FrameProbe>) {
        let drawn = match probe {
            Some(probe) => self
                .renderer
                .draw_probed(&self.gl, frame, &mut DrawRelay(probe)),
            None => self.renderer.draw(&self.gl, frame),
        };
        if let Err(error) = drawn
            && !std::mem::replace(&mut self.draw_failed, true)
        {
            eprintln!("drawing the terminal failed, and later failures go unreported: {error}");
        }
    }

    fn clear(&self, [red, green, blue, alpha]: [f32; 4]) {
        // SAFETY: the canvas makes its context current before running its render handlers.
        unsafe {
            self.gl.clear_color(red, green, blue, alpha);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    /// Frees the GPU objects; requires the canvas's GL context to be current.
    fn destroy(self) {
        self.renderer.destroy(&self.gl);
    }
}

/// A shader and what the workshop answered for it.
type WorkshopAnswer = (CustomShader, Result<CustomProgramBinary, WorkshopError>);

/// Keeps the workshop's `answer` for `shader` in `answers` once it arrives, and draws `canvas`'s
/// next frame, which takes it.
async fn hear_answer(
    shader: CustomShader,
    answer: tokio::sync::oneshot::Receiver<Result<CustomProgramBinary, WorkshopError>>,
    answers: Rc<RefCell<Vec<WorkshopAnswer>>>,
    canvas: glib::WeakRef<TerminalCanvas>,
) {
    let linked = answer.await.unwrap_or(Err(WorkshopError::Dropped));
    answers.borrow_mut().push((shader, linked));
    if let Some(canvas) = canvas.upgrade() {
        canvas.queue_draw();
    }
}

/// Links the programs of shaders the window asks for and the GPU lacks: in the
/// [workshop](ShaderWorkshop), whose binaries the GPU loads while frames keep the shaders that ran,
/// or on this thread without one, or once the GPU refused a workshop's binary.
struct ShaderLinks {
    workshop: Option<Rc<ShaderWorkshop>>,
    /// The GLSL of shaders the workshop links.
    linking: Vec<String>,
    /// The workshop's answers, which the next render takes.
    answers: Rc<RefCell<Vec<WorkshopAnswer>>>,
    /// Draws the next frame once an answer arrives.
    canvas: glib::WeakRef<TerminalCanvas>,
}

impl ShaderLinks {
    fn new(canvas: &TerminalCanvas) -> Self {
        Self {
            workshop: None,
            linking: Vec::new(),
            answers: Rc::default(),
            canvas: canvas.downgrade(),
        }
    }

    /// Links `missing`, the shaders of `asked` the GPU lacks, in the workshop, dropping links it
    /// has not reached for shaders no longer asked, or here, waiting for the driver, without one.
    fn link(&mut self, asked: &[CustomShader], missing: Vec<CustomShader>, gpu: &mut Gpu) {
        let Some(workshop) = self.workshop.as_ref() else {
            if !missing.is_empty() {
                gpu.link_custom_programs();
            }
            return;
        };
        let wanted: Vec<&str> = asked.iter().map(CustomShader::glsl).collect();
        workshop.keep_links(&wanted);
        for shader in missing {
            if self.linking.iter().any(|glsl| glsl == shader.glsl()) {
                continue;
            }
            self.linking.push(shader.glsl().to_owned());
            let answer = workshop.link(&shader);
            glib::spawn_future_local(hear_answer(
                shader,
                answer,
                Rc::clone(&self.answers),
                self.canvas.clone(),
            ));
        }
    }

    /// Hands the GPU the programs the workshop linked, and links here those it could not.
    fn take_answers(&mut self, gpu: &mut Gpu) {
        let answers = std::mem::take(&mut *self.answers.borrow_mut());
        let mut link_here = false;
        for (shader, linked) in answers {
            self.linking.retain(|glsl| glsl != shader.glsl());
            link_here |= self.take_answer(&shader, linked, gpu);
        }
        if link_here {
            gpu.link_custom_programs();
        }
    }

    /// Hands the GPU `shader`'s program the workshop `linked`; returns whether the window links
    /// it itself.
    fn take_answer(
        &mut self,
        shader: &CustomShader,
        linked: Result<CustomProgramBinary, WorkshopError>,
        gpu: &mut Gpu,
    ) -> bool {
        match linked {
            Ok(binary) => {
                match gpu
                    .renderer
                    .add_custom_program_binary(&gpu.gl, shader, &binary)
                {
                    Ok(true) => false,
                    Ok(false) => {
                        eprintln!(
                            "the GPU refused the shader workshop's programs, so custom shaders link on the window's thread"
                        );
                        self.workshop = None;
                        true
                    }
                    Err(error) => {
                        eprintln!("custom shaders do not run: {error}");
                        false
                    }
                }
            }
            Err(WorkshopError::Rejected(log)) => {
                gpu.renderer.add_rejected_custom_shader(shader, log);
                false
            }
            Err(WorkshopError::Unavailable(_)) => {
                self.workshop = None;
                true
            }
            // A newer ask left the shader out.
            Err(WorkshopError::Dropped) => false,
            Err(WorkshopError::Failed(_)) => true,
        }
    }
}

fn realize<Id>(canvas: &TerminalCanvas, state: &RefCell<SurfaceState<Id>>) {
    canvas.make_current();
    // The canvas keeps context creation failures and draws them in place of frames.
    if let Some(error) = canvas.error() {
        eprintln!("the terminal has no OpenGL context, so it draws nothing: {error}");
        return;
    }
    let started = Instant::now();
    match Gpu::new() {
        Ok(mut gpu) => {
            let mut state = state.borrow_mut();
            let compile_started = Instant::now();
            gpu.set_custom_shaders(&state.config.custom_shaders);
            let finished = Instant::now();
            state.renderer_start.get_or_insert(RendererStart {
                finished,
                setup: finished.saturating_duration_since(started),
                shader_compile: finished.saturating_duration_since(compile_started),
            });
            gpu.renderer.set_cursor_motion(state.cursor_motion);
            state.shaders_changed = false;
            state.gpu = Some(gpu);
        }
        Err(error) => {
            eprintln!("the terminal renderer did not start, so it draws nothing: {error}");
            canvas.set_error(Some(&glib::Error::new(
                gdk::GLError::NotAvailable,
                &error.to_string(),
            )));
        }
    }
}

/// Runs before the canvas's own unrealize handler destroys the context.
fn unrealize<Id>(canvas: &TerminalCanvas, state: &RefCell<SurfaceState<Id>>) {
    let Some(gpu) = state.borrow_mut().gpu.take() else {
        return;
    };
    if canvas.make_current() {
        gpu.destroy();
    } else {
        eprintln!("the terminal renderer's GPU objects leaked: its context is gone");
    }
}

/// Follows focus entering or leaving the canvas; entering counts only in an active window.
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
                .is_some_and(|canvas| window_is_active(&canvas));
        cursor.set_focused(focused);
        input.set_focused(focused);
    }
}

/// Keyboard input reaches the canvas only while it has its window's focus and the window is active.
fn has_input_focus(canvas: &TerminalCanvas) -> bool {
    canvas.has_focus() && window_is_active(canvas)
}

fn window_is_active(widget: &impl IsA<gtk4::Widget>) -> bool {
    widget
        .root()
        .and_downcast::<gtk4::Window>()
        .is_some_and(|window| window.is_active())
}

/// Hands the hook the tab `output_of`, when the frame just drawn first showed its output, once
/// that frame painted.
fn report_output_painted<Id: 'static>(
    canvas: &TerminalCanvas,
    output_of: Option<Id>,
    hook: &OutputPaintedHook<Id>,
) {
    let Some(id) = output_of else {
        return;
    };
    if let Some(hook) = hook.borrow_mut().take() {
        after_next_paint(canvas, move |painted| hook(id, painted));
    }
}

/// Runs `then` with the time once the canvas's frame clock finished painting its next frame, or at
/// once without a frame clock.
fn after_next_paint(canvas: &TerminalCanvas, then: impl FnOnce(Instant) + 'static) {
    let Some(clock) = canvas.frame_clock() else {
        then(Instant::now());
        return;
    };
    let then = RefCell::new(Some(then));
    let handler: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
    let id = clock.connect_after_paint({
        let handler = Rc::clone(&handler);
        move |clock| {
            if let Some(then) = then.take() {
                then(Instant::now());
            }
            if let Some(id) = handler.take() {
                clock.disconnect(id);
            }
        }
    });
    handler.set(Some(id));
}

/// Whether `frame` shows a cursor that blinks; one scrolled out of view or hidden does not.
fn shows_blinking_cursor(frame: &RenderFrame) -> bool {
    let cursor = frame.cursor();
    cursor.position.is_some() && cursor.visible && cursor.blinking
}

/// The configured metrics of a surface of `pixels` whose font measures `cell` at its scale,
/// inset to the framebuffer pixel edge nearest `column`'s edge there.
fn surface_metrics(
    config: &TerminalConfig,
    column: StartColumn,
    (cell, scale): (CellPixelSize, ContentScale),
    pixels: SurfacePixels,
) -> SurfaceMetrics {
    let width = column.width_beside(pixels.scale.logical_floor(pixels.width));
    SurfaceMetrics {
        inset_left: pixels.physical_edge_x(f64::from(width)),
        ..config.surface_metrics(cell, scale)
    }
}

/// The rows `band` covers on a surface of `pixels`; none without a band.
fn band_inset(band: Option<BandGlass>, pixels: SurfacePixels) -> u32 {
    band.map_or(0, |band| band.inset(pixels))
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
/// canvas.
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

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use mimux_models::ghostty::config::WindowPaddingBalance;
    use mimux_terminal_engine::Padding;

    use super::*;
    use crate::surface_layout::{FramebufferScale, SurfaceMetrics, surface_layout};

    fn framebuffer(scale: FramebufferScale) -> SurfacePixels {
        SurfacePixels::aligned(1600, 600, scale).unwrap()
    }

    fn layout_beside_column(scale: FramebufferScale, padding: u32) -> SurfaceLayout {
        surface_layout(
            framebuffer(scale),
            SurfaceMetrics {
                cell: CellPixelSize::new(
                    NonZeroU32::new(16).unwrap(),
                    NonZeroU32::new(32).unwrap(),
                ),
                padding: Padding {
                    top: padding,
                    right: padding,
                    bottom: padding,
                    left: padding,
                },
                padding_balance: WindowPaddingBalance::Disabled,
                inset_left: 800,
            },
        )
    }

    fn double() -> FramebufferScale {
        FramebufferScale::from_surface_scale(2.0).unwrap()
    }

    #[test]
    fn the_pointer_finds_the_cells_of_a_grid_beside_a_column() {
        let layout = layout_beside_column(double(), 4);
        assert_eq!(layout.grid.columns(), 49);
        let point = |x, y| SurfacePoint { x, y };
        assert_eq!(cell_at(&layout, point(400.0, 100.0)), None);
        assert_eq!(cell_at(&layout, point(803.0, 100.0)), None);
        assert_eq!(
            cell_at(&layout, point(804.0, 4.0)),
            Some(TerminalCell { column: 0, row: 0 })
        );
        assert_eq!(
            cell_at(&layout, point(804.0 + 16.0 * 3.5, 4.0 + 32.0 * 2.5)),
            Some(TerminalCell { column: 3, row: 2 })
        );
        // The pointer's logical position reaches the cell it lies over on the framebuffer.
        let pointer = framebuffer(double()).physical_point(402.0 + 8.0 * 3.5, 2.0 + 16.0 * 2.5);
        assert_eq!(
            cell_at(&layout, pointer),
            Some(TerminalCell { column: 3, row: 2 })
        );
    }

    #[test]
    fn cell_bounds_cover_the_cells_framebuffer_pixels_in_logical_pixels() {
        // An odd padding starts the cells mid logical pixel, at 426.5 by 34.5, and the bounds
        // take in both halves.
        let layout = layout_beside_column(double(), 5);
        assert_eq!(
            cell_bounds(&layout, framebuffer(double()), 2, 3..5),
            gdk::Rectangle::new(426, 34, 17, 17)
        );
        let even = layout_beside_column(double(), 4);
        assert_eq!(
            cell_bounds(&even, framebuffer(double()), 2, 3..5),
            gdk::Rectangle::new(426, 34, 16, 16)
        );
        let unscaled = layout_beside_column(FramebufferScale::UNSCALED, 5);
        assert_eq!(
            cell_bounds(&unscaled, framebuffer(FramebufferScale::UNSCALED), 2, 3..5),
            gdk::Rectangle::new(853, 69, 32, 32)
        );
    }

    #[test]
    fn at_a_fractional_scale_the_pointer_and_cell_bounds_meet_on_the_same_cells() {
        // At 150%, with the canvas's origin half a framebuffer pixel before its first pixel, as
        // on a canvas whose surface position lands mid pixel.
        let scale = FramebufferScale::from_surface_scale(1.5).unwrap();
        let span = scale.device_span(23.0, 1000.0);
        let pixels = SurfacePixels::from_device_spans(span, span, scale).unwrap();
        let layout = surface_layout(
            pixels,
            SurfaceMetrics {
                cell: CellPixelSize::new(
                    NonZeroU32::new(12).unwrap(),
                    NonZeroU32::new(25).unwrap(),
                ),
                padding: Padding {
                    top: 3,
                    right: 3,
                    bottom: 3,
                    left: 3,
                },
                padding_balance: WindowPaddingBalance::Disabled,
                inset_left: 0,
            },
        );
        let bounds = cell_bounds(&layout, pixels, 4, 10..11);
        // Each logical point inside the cell's bounds, shrunk by a pixel to leave its rounding,
        // finds that cell.
        for (x, y) in [
            (bounds.x() + 1, bounds.y() + 1),
            (
                bounds.x() + bounds.width() - 1,
                bounds.y() + bounds.height() - 1,
            ),
        ] {
            let point = pixels.physical_point(f64::from(x), f64::from(y));
            assert_eq!(
                cell_at(&layout, point),
                Some(TerminalCell { column: 10, row: 4 }),
                "{x}, {y}"
            );
        }
        // Framebuffer pixel 123 starts cell 10 at 3 + 10 * 12: logical (123 + 0.5) / 1.5 = 82.33.
        assert_eq!(bounds.x(), 82);
        assert_eq!(bounds.width(), 9);
    }
}
