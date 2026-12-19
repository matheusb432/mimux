//! The window's one [`TerminalCanvas`], which shows whichever tab the window shows, and the main
//! thread's side of the [render thread](crate::render_thread) that draws it.
//!
//! The canvas covers its surface's device pixels at the surface's scale, fractional ones included,
//! so every conversion between the widget's logical pixels and the terminal's framebuffer goes
//! through the [`SurfacePixels`] it covers.
//!
//! A render thread, which starts with the surface and runs while the canvas is realized, draws its
//! frames from the [`RenderView`] the surface keeps current: the canvas's pixels, the configuration
//! and font size, the shown tab, focus, the input method's preedit, the glass over the terminal,
//! and whether the window shows it. Each snapshot of the canvas takes the newest frame. When the
//! canvas's pixels, the font, the column or band over the canvas, the glass beneath them, or the
//! shown tab change, or the canvas shows again, the snapshot first waits, for one refresh at most,
//! for a frame drawn since, so the terminal keeps the window's geometry while it resizes and its
//! glass fades; without one in time it shows the newest frame. While such frames keep coming late,
//! the snapshot skips the wait, as [the geometry wait](crate::render_thread) decides, and the
//! terminal trails the window's geometry by about a frame. [`TerminalInput`] sends the canvas's
//! keyboard, pointer, and focus input to the shown tab's terminal, after the window's keybindings.
//!
//! The render thread measures the font and publishes its cell after each font or scale change;
//! laying a terminal out after such a change waits for it, at most [`FONT_WAIT_MAX`].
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
    collections::{HashSet, VecDeque},
    future::Future,
    hash::Hash,
    ops::Range,
    pin::Pin,
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, Instant},
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    keybindings::FontSizeChange,
    path_hover::PointedCell,
    tab_terminal::{FrameSlot, UserInputSender},
};
use mimux_models::terminal::TerminalCell;
use mimux_terminal_engine::{SurfaceLayout, SurfacePoint};
use mimux_terminal_renderer::{font::ContentScale, shadertoy::cursor_motion::CursorMotion};
use tokio::sync::watch;

pub(crate) use crate::render_thread::RendererStart;
use crate::{
    frame_probe::{self, FrameProbe, SnapshotStage},
    gdk_egl,
    glass_look::{BandGlass, ColumnGlass, PanelGlass},
    render_thread::{
        CycleWork, FrameHandoff, GdkEglDisplay, GeometryGeneration, PanesGlass, RenderLink,
        RenderThread, RenderView, ShownTab, TakenFrame,
    },
    shader_animation::{MonitorRefresh, PowerProfileWatch, refresh_interval},
    shader_workshop::ShaderWorkshop,
    stage_card_glass::StageCard,
    surface_layout::{StartColumn, SurfacePixels},
    terminal_canvas::{FrameSource, TerminalCanvas},
    terminal_config::TerminalConfig,
    terminal_input::{BindingWindow, ImeCursor, PathPointer, TerminalInput},
};

/// Bounds the wait for the render thread's font metrics after a font or scale change, the first
/// font a render thread opens included.
const FONT_WAIT_MAX: Duration = Duration::from_secs(2);
/// Bounds how many snapshots [`TerminalSurface::frame_trail`] counts.
const TRAIL_COUNTED_MAX: usize = 16;

/// The shown tab's terminal, which the terminal surface draws.
pub(crate) struct ShownTerminal<Id> {
    pub(crate) id: Id,
    pub(crate) frame: FrameSlot,
    pub(crate) frame_updates: watch::Receiver<()>,
    pub(crate) input: UserInputSender,
}

pub(crate) struct TerminalSurface<Id> {
    canvas: TerminalCanvas,
    shared: Rc<SurfaceShared<Id>>,
    input: Rc<TerminalInput>,
}

/// Receives the tab whose program output a painted frame first showed, and when it painted.
type OutputPaintedHook<Id> = Rc<RefCell<Option<Box<dyn FnOnce(Id, Instant)>>>>;

impl<Id: Copy + Eq + Hash + Send + Sync + 'static> TerminalSurface<Id> {
    /// A surface drawing with `config`, whose render thread starts at once on the default
    /// display's GPU, so its font and context are ready by the window's first frame.
    pub(crate) fn new(config: TerminalConfig) -> Self {
        let canvas = TerminalCanvas::new();
        let keybindings = config.keybindings.clone();
        let tab_swipes = config.ghostty.gtk_horizontal_tab_scroll;
        let link = RenderLink::new(RenderView::new(config, FrameHandoff::from_environment()));
        let shared = Rc::new(SurfaceShared {
            link: Arc::clone(&link),
            canvas: canvas.downgrade(),
            thread: RefCell::new(None),
            main_wakes: RefCell::new(None),
            monitors: RefCell::new(None),
            power_profile: RefCell::new(None),
            mapped: Cell::new(false),
            window_shown: Cell::new(true),
            listed: RefCell::default(),
            output_painted: Rc::default(),
            input: RefCell::new(Weak::new()),
            workshop: RefCell::new(None),
            shown_generation: Cell::default(),
            wanted_generations: RefCell::default(),
            snapshot_trail: Cell::new(0),
            cycle_watch: RefCell::new(None),
            cycle_started: Cell::new(None),
            cycle_work: Cell::default(),
        });
        let input = TerminalInput::attach(
            &canvas,
            keybindings,
            {
                let link = Arc::clone(&link);
                let canvas = canvas.downgrade();
                move || ime_cursor(&link, canvas.upgrade()?.pixels()?)
            },
            {
                let link = Arc::clone(&link);
                move |preedit| link.update(|view| view.preedit = preedit)
            },
        );
        input.set_tab_swipes(tab_swipes);
        shared.input.replace(Rc::downgrade(&input));
        canvas.set_frame_source(Some(Rc::clone(&shared) as Rc<dyn FrameSource>));
        canvas.connect_realize(with_shared(&shared, SurfaceShared::realize));
        canvas.connect_unrealize(with_shared(&shared, |shared, _| shared.unrealize()));
        canvas.connect_map(with_shared(&shared, |shared, _| shared.set_mapped(true)));
        // Realizing the canvas starts the thread again and shows why it did not start.
        if shared.start_thread().is_ok()
            && let Some(display) = gdk::Display::default()
        {
            // The thread opens the font while GDK sets up its own OpenGL here.
            let _ = shared.hand_display(gdk_egl::egl_display(&display).map(GdkEglDisplay::new));
        }
        canvas.connect_unmap(with_shared(&shared, |shared, _| shared.set_mapped(false)));
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_enter(focus_handler(&shared, &input, true));
        focus.connect_leave(focus_handler(&shared, &input, false));
        canvas.add_controller(focus);
        Self {
            canvas,
            shared,
            input,
        }
    }

    /// Runs `hook` once, after the first painted frame that shows a tab's program output, with
    /// that tab and when the frame painted.
    pub(crate) fn on_first_output_painted(&self, hook: impl FnOnce(Id, Instant) + 'static) {
        self.shared.output_painted.replace(Some(Box::new(hook)));
    }

    /// When the first renderer started; `None` before the canvas realized or when its renderer
    /// did not start.
    pub(crate) fn renderer_start(&self) -> Option<RendererStart> {
        self.shared.link.status().renderer_start
    }

    pub(crate) const fn widget(&self) -> &TerminalCanvas {
        &self.canvas
    }

    /// How many snapshots in a row, up to the last, asked for a geometry newer than the frame
    /// the last one showed: the canvas's pixels, font, glass, or shown tab. 0 when it showed a
    /// frame drawn at the window's geometry, 1 when the frame trails the window by one snapshot.
    pub(crate) fn frame_trail(&self) -> u32 {
        self.shared.snapshot_trail.get()
    }

    /// The pixels the canvas covers; `None` before it lies on a surface.
    pub(crate) fn pixels(&self) -> Option<SurfacePixels> {
        self.canvas.pixels()
    }

    /// Lays out a terminal shown on `pixels` at `scale`, first sizing the window's font for it.
    pub(crate) fn layout(&self, pixels: SurfacePixels, scale: ContentScale) -> SurfaceLayout {
        let link = &self.shared.link;
        let scaled = link.read(|view| view.font.scale != scale);
        if scaled {
            link.update(|view| {
                view.font.scale = scale;
                view.font.revision = view.font.revision.next();
                view.change_generation();
            });
        }
        let (revision, initial) =
            link.read(|view| (view.font.revision, view.config.initial_metrics()));
        let published = if self.shared.thread.borrow().is_some() {
            link.font().wait_for(revision, FONT_WAIT_MAX)
        } else {
            link.font().get()
        };
        let cell = published
            .and_then(|font| font.cell)
            .map_or(initial.cell, |(cell, _)| cell);
        link.read(|view| view.grid_layout(cell, scale, pixels))
    }

    /// Keeps every tab's grid beside `column` from the next layout on; returns whether that
    /// changes anything, in which case the caller lays the shown terminal out again.
    pub(crate) fn set_start_column(&self, column: StartColumn) -> bool {
        let changed = self.shared.link.read(|view| view.start_column != column);
        if changed {
            self.shared
                .change_geometry(|view| view.start_column = column);
        }
        changed
    }

    /// Keeps every tab's grid below `band` from the next layout on and blurs the custom shader
    /// picture beneath it from the next frame on, or neither; returns whether that moves the
    /// grid, in which case the caller lays the shown terminal out again.
    pub(crate) fn set_top_band(&self, band: Option<BandGlass>) -> bool {
        let previous = self.shared.link.read(|view| view.top_band);
        if previous == band {
            return false;
        }
        self.shared.change_geometry(|view| view.top_band = band);
        previous.map(|band| band.height) != band.map(|band| band.height)
    }

    /// Blurs the custom shader picture beneath `glass` from the next frame on, or nothing.
    pub(crate) fn set_glass(&self, glass: Option<ColumnGlass>) {
        if self.shared.link.read(|view| view.glass != glass) {
            self.shared.change_geometry(|view| view.glass = glass);
        }
    }

    /// Blurs the custom shader picture beneath a panel's `glass` from the next frame on, or
    /// nothing.
    pub(crate) fn set_panel_glass(&self, glass: Option<PanelGlass>) {
        let panes = PanesGlass {
            panel: glass,
            ..self.shared.link.read(|view| view.panes_glass)
        };
        self.set_panes_glass(&panes);
    }

    /// Blurs the custom shader picture beneath `card`'s `glass` from the next frame on, or
    /// nothing.
    pub(crate) fn set_card_glass(&self, card: StageCard, glass: Option<PanelGlass>) {
        let mut panes = self.shared.link.read(|view| view.panes_glass);
        match card {
            StageCard::Palette => panes.palette = glass,
            StageCard::TaskPicker => panes.task_picker = glass,
            StageCard::CatalogEditor => panes.catalog_editor = glass,
            StageCard::ShaderStrip => panes.shader_strip = glass,
        }
        self.set_panes_glass(&panes);
    }

    fn set_panes_glass(&self, panes: &PanesGlass) {
        if self.shared.link.read(|view| view.panes_glass != *panes) {
            self.shared
                .change_geometry(|view| view.panes_glass = *panes);
        }
    }

    /// Whether the canvas blurs what lies beneath glass over it: a tab shows, and its renderer runs
    /// custom shaders whose glass passes work, or, before the render thread started one, the
    /// configuration has custom shaders.
    pub(crate) fn blurs_glass(&self) -> bool {
        let link = &self.shared.link;
        let draws_glass = link.status().draws_glass;
        link.read(|view| {
            view.shown.is_some()
                && draws_glass.unwrap_or_else(|| !view.config.custom_shaders.is_empty())
        })
    }

    /// Follows whether the keyboard is within a widget beside the terminal, such as the Agents
    /// column, which counts as the terminal's focus for animating custom shaders.
    pub(crate) fn set_focus_beside(&self, focused: bool) {
        let link = &self.shared.link;
        if link.read(|view| view.focus_beside != focused) {
            link.update(|view| view.focus_beside = focused);
        }
    }

    /// Follows whether the window shows, as minimizing or the compositor hiding it changes it; a
    /// window that does not show draws no frames, and draws one at once when it shows again.
    pub(crate) fn set_window_shown(&self, shown: bool) {
        if self.shared.window_shown.replace(shown) != shown {
            self.shared.update_visibility();
        }
    }

    /// Draws `shown` from now on, or the background without it; the canvas's input reaches it.
    /// Returns whether it shows a tab it did not show before, which the caller gives the keyboard
    /// unless something over the terminal holds it.
    pub(crate) fn show(&self, shown: Option<&ShownTerminal<Id>>) -> bool {
        self.input
            .set_target(shown.map(|shown| shown.input.clone()));
        let id = shown.map(|shown| shown.id);
        let link = &self.shared.link;
        if link.read(|view| view.shown.as_ref().map(|shown| shown.id)) == id {
            return false;
        }
        let listed = {
            let mut listed = self.shared.listed.borrow_mut();
            if let Some(id) = id {
                listed.insert(id);
            }
            Arc::new(listed.clone())
        };
        let tab = shown.map(|shown| ShownTab {
            id: shown.id,
            slot: shown.frame.clone(),
            updates: shown.frame_updates.clone(),
        });
        self.shared.change_geometry(|view| {
            view.shown = tab;
            view.listed_tabs = listed;
        });
        shown.is_some()
    }

    /// Releases the cells of tabs the shell no longer lists.
    pub(crate) fn retain_tabs(&self, listed: impl Fn(Id) -> bool) {
        let kept = {
            let mut kept = self.shared.listed.borrow_mut();
            let before = kept.len();
            kept.retain(|id| listed(*id));
            (kept.len() != before).then(|| Arc::new(kept.clone()))
        };
        if let Some(kept) = kept {
            self.shared.link.update(|view| view.listed_tabs = kept);
        }
    }

    /// Follows the window becoming active or inactive.
    pub(crate) fn update_focus(&self) {
        let focused = has_input_focus(&self.canvas);
        self.shared.set_focused(focused);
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
            link: Arc::clone(&self.shared.link),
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
        let link = &self.shared.link;
        let has_font = link.font().get().is_some_and(|font| font.cell.is_some());
        if !has_font {
            return false;
        }
        link.update(|view| {
            let configured = view.config.ghostty.font_size.points();
            let current = view.font.adjusted_points.unwrap_or(configured);
            let points = change.apply(current, configured);
            view.font.adjusted_points = (change != FontSizeChange::Reset).then_some(points);
            view.font.revision = view.font.revision.next();
            view.change_generation();
        });
        self.canvas.queue_draw();
        true
    }

    /// Moves the cursor custom shaders read near the shown terminal's cursor while `moving`, so
    /// a previewed cursor or trail shader has motion to draw, and draws the frames that show
    /// it, animating as if the terminal had focus. The terminal's own cursor, its input, and
    /// its program stay as they are; stopping returns the shaders to the drawn cursor.
    pub(crate) fn set_cursor_motion(&self, moving: bool) {
        let link = &self.shared.link;
        if link.read(|view| view.cursor_motion.is_some()) == moving {
            return;
        }
        let motion = moving.then(|| CursorMotion::new(Instant::now()));
        link.update(|view| view.cursor_motion = motion);
    }

    /// Links the programs of new custom shaders in `workshop` from now on, so frames keep the
    /// shaders that ran while they link.
    pub(crate) fn set_shader_workshop(&self, workshop: Rc<ShaderWorkshop>) {
        let linker = workshop.linker();
        self.shared.workshop.replace(Some(workshop));
        self.shared.link.update(|view| view.workshop = Some(linker));
    }

    /// Draws every tab with a reloaded configuration from now on; the caller lays the shown
    /// terminal out again. A font that does not load keeps the previous one.
    pub(crate) fn apply_config(&self, config: TerminalConfig) {
        self.input.set_keybindings(config.keybindings.clone());
        self.input
            .set_tab_swipes(config.ghostty.gtk_horizontal_tab_scroll);
        let config = Arc::new(config);
        self.shared.change_geometry(|view| {
            view.config = config;
            view.font.revision = view.font.revision.next();
        });
    }
}

/// The surface's state on the main thread, which the canvas takes its frames through.
struct SurfaceShared<Id> {
    link: Arc<RenderLink<Id>>,
    canvas: glib::WeakRef<TerminalCanvas>,
    /// Draws while the canvas is realized.
    thread: RefCell<Option<RenderThread>>,
    /// Draws the canvas when the render thread hands it a frame or a failure.
    main_wakes: RefCell<Option<glib::JoinHandle<()>>>,
    /// Keeps the render view's refresh at the monitor's showing the canvas.
    monitors: RefCell<Option<MonitorRefresh>>,
    power_profile: RefCell<Option<PowerProfileWatch>>,
    mapped: Cell<bool>,
    /// Whether the window shows, which only the window can tell.
    window_shown: Cell<bool>,
    /// The tabs the canvas showed that the shell still lists.
    listed: RefCell<HashSet<Id>>,
    /// Runs once a painted frame first showed a tab's program output.
    output_painted: OutputPaintedHook<Id>,
    input: RefCell<Weak<TerminalInput>>,
    /// Keeps the window's shader workshop running for the render thread's links.
    workshop: RefCell<Option<Rc<ShaderWorkshop>>>,
    /// The geometry the frame the canvas shows was drawn at.
    shown_generation: Cell<GeometryGeneration>,
    /// The generations the last snapshots asked for, oldest first, at most [`TRAIL_COUNTED_MAX`].
    wanted_generations: RefCell<VecDeque<GeometryGeneration>>,
    /// How many snapshots the frame the last one showed trails the window's geometry by.
    snapshot_trail: Cell<u32>,
    /// Times the canvas's frame clock cycles while the canvas is realized.
    cycle_watch: RefCell<Option<CycleWatch>>,
    /// When the frame clock cycle in progress started, and how long its snapshots took frames.
    cycle_started: Cell<Option<(Instant, Duration)>>,
    cycle_work: Cell<CycleWork>,
}

impl<Id> Drop for SurfaceShared<Id> {
    /// Stops the render thread, as for a canvas that never realized.
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            thread.stop();
        }
    }
}

/// A surface's handlers on its canvas's frame clock.
struct CycleWatch {
    clock: gdk::FrameClock,
    handlers: [glib::SignalHandlerId; 2],
}

impl<Id: Copy + Eq + Hash + Send + Sync + 'static> SurfaceShared<Id> {
    /// Changes what a frame covers and asks for the canvas's next snapshot to wait for a frame
    /// drawn at it.
    fn change_geometry(&self, change: impl FnOnce(&mut RenderView<Id>)) {
        self.link.update(|view| {
            change(view);
            view.change_generation();
        });
        if let Some(canvas) = self.canvas.upgrade() {
            canvas.queue_draw();
        }
    }

    fn set_focused(&self, focused: bool) {
        if self.link.read(|view| view.focused != focused) {
            self.link.update(|view| view.focused = focused);
        }
    }

    fn set_mapped(&self, mapped: bool) {
        self.mapped.set(mapped);
        self.update_visibility();
    }

    /// Draws while the canvas is mapped in a window that shows; a canvas shown again waits for a
    /// frame drawn since, rather than showing the one from before it hid.
    fn update_visibility(&self) {
        let visible = self.mapped.get() && self.window_shown.get();
        if self.link.read(|view| view.visible == visible) {
            return;
        }
        if visible {
            self.change_geometry(|view| view.visible = true);
        } else {
            self.link.update(|view| view.visible = false);
        }
    }

    /// Starts a render thread, which waits for [`Self::hand_display`], unless one runs; the reason
    /// when it did not start.
    fn start_thread(&self) -> Result<(), String> {
        if self.thread.borrow().is_some() {
            return Ok(());
        }
        if let Some(handoff) = self.link.status().handoff {
            self.link.update(|view| view.handoff = handoff);
        }
        let thread = RenderThread::start(&self.link)
            .map_err(|error| format!("the terminal's render thread did not start: {error}"))?;
        self.thread.replace(Some(thread));
        Ok(())
    }

    /// Hands the render thread `display`, GDK's EGL display or none, unless it has one; false
    /// when it draws on another.
    fn hand_display(&self, display: Option<GdkEglDisplay>) -> bool {
        self.thread
            .borrow_mut()
            .as_mut()
            .is_none_or(|thread| thread.draw_on(display))
    }

    /// Draws with a render thread on the canvas's GDK EGL display, starting one unless the thread
    /// the surface started draws there, follows the monitor's refresh, and draws the canvas
    /// whenever the thread hands it a frame.
    fn realize(self: &Rc<Self>, canvas: &TerminalCanvas) {
        let display = gdk_egl::egl_display(&canvas.display()).map(GdkEglDisplay::new);
        if !self.hand_display(display)
            && let Some(thread) = self.thread.take()
        {
            thread.stop();
        }
        let link = Arc::clone(&self.link);
        self.power_profile
            .replace(Some(PowerProfileWatch::follow(move |power| {
                link.update(|view| view.shader_power = power);
            })));
        if let Some(surface) = canvas.native().and_then(|native| native.surface()) {
            let link = Arc::clone(&self.link);
            self.monitors
                .replace(Some(MonitorRefresh::follow(&surface, move |refresh| {
                    link.update(|view| view.refresh_millihertz = refresh);
                })));
        }
        if let Err(message) = self.start_thread() {
            eprintln!("{message}");
            canvas.set_error(Some(&glib::Error::new(
                gdk::GLError::NotAvailable,
                &message,
            )));
            return;
        }
        let _ = self.hand_display(display);
        self.main_wakes
            .replace(Some(glib::spawn_future_local(follow_render_thread(
                Rc::downgrade(self),
                self.link.main_wakes(),
            ))));
        self.watch_cycles(canvas);
    }

    /// Follows how long each of the canvas's frame clock cycles works besides taking frames, which
    /// bounds how long a snapshot can wait for a frame without the cycle overrunning the refresh,
    /// and tells the render thread when each cycle began, which paces an animated shader.
    fn watch_cycles(self: &Rc<Self>, canvas: &TerminalCanvas) {
        let Some(clock) = canvas.frame_clock() else {
            return;
        };
        let started = clock.connect_before_paint(on_cycle(self, Self::cycle_began));
        let ended = clock.connect_after_paint(on_cycle(self, Self::cycle_finished));
        self.cycle_watch.replace(Some(CycleWatch {
            clock,
            handlers: [started, ended],
        }));
    }

    fn cycle_began(&self) {
        self.cycle_started
            .set(Some((Instant::now(), Duration::ZERO)));
    }

    fn cycle_finished(&self) {
        if let Some((started, taking)) = self.cycle_started.take() {
            let mut work = self.cycle_work.get();
            work.cycle_ended(started.elapsed().saturating_sub(taking));
            self.cycle_work.set(work);
            self.link.frame_clock_cycled(started);
        }
    }

    /// Stops the render thread, which frees its GPU objects first.
    fn unrealize(&self) {
        if let Some(task) = self.main_wakes.take() {
            task.abort();
        }
        self.monitors.replace(None);
        self.power_profile.replace(None);
        if let Some(watch) = self.cycle_watch.take() {
            for handler in watch.handlers {
                watch.clock.disconnect(handler);
            }
        }
        self.cycle_started.set(None);
        if let Some(thread) = self.thread.take() {
            thread.stop();
        }
    }

    /// Notes that a snapshot asked for `wanted` and showed a frame of the `shown` generation,
    /// and returns how many snapshots in a row that frame trails.
    fn follow_trail(&self, wanted: GeometryGeneration, shown: GeometryGeneration) -> u32 {
        let mut recent = self.wanted_generations.borrow_mut();
        if recent.len() >= TRAIL_COUNTED_MAX {
            recent.pop_front();
        }
        recent.push_back(wanted);
        let trail = recent
            .iter()
            .rev()
            .take_while(|wanted| **wanted > shown)
            .count();
        u32::try_from(trail).unwrap_or(u32::MAX)
    }
}

impl<Id: Copy + Eq + Hash + Send + Sync + 'static> FrameSource for SurfaceShared<Id> {
    fn pixels_changed(&self, pixels: SurfacePixels) {
        if self.link.read(|view| view.pixels != Some(pixels)) {
            self.link.update(|view| {
                view.pixels = Some(pixels);
                view.change_generation();
            });
        }
    }

    fn take_frame(&self, canvas: &TerminalCanvas) -> Option<gdk::Texture> {
        let (probe, wanted, refresh) = self
            .link
            .read(|view| (view.probe.clone(), view.generation, view.refresh_millihertz));
        let probe = probe.as_deref();
        frame_probe::mark_snapshot(probe, SnapshotStage::Started);
        let refresh = refresh_interval(refresh);
        let taking = Instant::now();
        let TakenFrame { frame, wait } =
            self.link
                .frames()
                .take(wanted, refresh, self.cycle_work.get().wait_budget(refresh));
        if let Some((started, taken)) = self.cycle_started.get() {
            self.cycle_started
                .set(Some((started, taken + taking.elapsed())));
        }
        if let Some(frame) = frame.as_ref() {
            self.shown_generation.set(frame.generation);
        }
        let trail = self.follow_trail(wanted, self.shown_generation.get());
        self.snapshot_trail.set(trail);
        frame_probe::mark_snapshot(
            probe,
            SnapshotStage::Taken {
                trail,
                wanted,
                wait,
                output_sequence: frame.as_ref().map(|frame| frame.output_sequence),
            },
        );
        let Some(frame) = frame else {
            frame_probe::mark_snapshot(probe, SnapshotStage::Kept);
            return None;
        };
        let texture = match frame.pixels.into_texture(&canvas.display(), frame.opacity) {
            Ok(texture) => texture,
            Err(reason) => {
                eprintln!(
                    "the terminal's frames reach GTK through a CPU readback from now on: {reason}"
                );
                self.link
                    .update(|view| view.handoff = FrameHandoff::Readback);
                frame_probe::mark_snapshot(probe, SnapshotStage::Kept);
                return None;
            }
        };
        if let Some(id) = frame.output_of {
            report_output_painted(canvas, id, &self.output_painted);
        }
        frame_probe::mark_snapshot(probe, SnapshotStage::Built);
        Some(texture)
    }

    fn frame_drawn(&self) -> Pin<Box<dyn Future<Output = ()>>> {
        let mut wanted = None;
        self.link.update(|view| {
            view.change_generation();
            wanted = Some(view.generation);
        });
        let link = Arc::clone(&self.link);
        let mut wakes = link.main_wakes();
        Box::pin(async move {
            while wanted.is_some_and(|wanted| link.frames().drawn() < wanted)
                && wakes.changed().await.is_ok()
            {}
        })
    }

    fn set_probe(&self, probe: Option<Arc<dyn FrameProbe>>) {
        self.link.update(|view| view.probe = probe);
    }
}

/// Draws the canvas whenever its render thread hands over a frame, and shows a failure in its
/// place, until the canvas unrealizes; the first round takes what the thread handed over before.
async fn follow_render_thread<Id: Copy + Eq + Hash + Send + Sync + 'static>(
    shared: Weak<SurfaceShared<Id>>,
    mut wakes: watch::Receiver<()>,
) {
    wakes.mark_changed();
    while wakes.changed().await.is_ok() {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let Some(canvas) = shared.canvas.upgrade() else {
            return;
        };
        if let Some(failure) = shared.link.take_failure() {
            canvas.set_error(Some(&glib::Error::new(
                gdk::GLError::NotAvailable,
                &failure,
            )));
        }
        if shared.link.frames().holds_frame() {
            canvas.queue_draw();
            // A drawn frame may have replaced the path under a resting pointer.
            if let Some(input) = shared.input.borrow().upgrade() {
                input.repoint_paths();
            }
        }
    }
}

/// A frame clock signal handler that runs `handle` while the surface lives.
fn on_cycle<Id: 'static>(
    shared: &Rc<SurfaceShared<Id>>,
    handle: fn(&SurfaceShared<Id>),
) -> impl Fn(&gdk::FrameClock) + 'static {
    let shared = Rc::downgrade(shared);
    move |_| {
        if let Some(shared) = shared.upgrade() {
            handle(&shared);
        }
    }
}

/// A canvas signal handler that runs `handle` while the surface lives.
fn with_shared<Id: 'static>(
    shared: &Rc<SurfaceShared<Id>>,
    handle: impl Fn(&Rc<SurfaceShared<Id>>, &TerminalCanvas) + 'static,
) -> impl Fn(&TerminalCanvas) + 'static {
    let shared = Rc::downgrade(shared);
    move |canvas| {
        if let Some(shared) = shared.upgrade() {
            handle(&shared, canvas);
        }
    }
}

/// Follows focus entering or leaving the canvas; entering counts only in an active window.
fn focus_handler<Id: Copy + Eq + Hash + Send + Sync + 'static>(
    shared: &Rc<SurfaceShared<Id>>,
    input: &Rc<TerminalInput>,
    entered: bool,
) -> impl Fn(&gtk4::EventControllerFocus) + 'static {
    let shared = Rc::downgrade(shared);
    let input = Rc::downgrade(input);
    move |controller| {
        let (Some(shared), Some(input)) = (shared.upgrade(), input.upgrade()) else {
            return;
        };
        let focused = entered
            && controller
                .widget()
                .is_some_and(|canvas| window_is_active(&canvas));
        shared.set_focused(focused);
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

/// Hands the hook the tab `id`, whose output the frame being shown shows, once that frame
/// painted.
fn report_output_painted<Id: 'static>(
    canvas: &TerminalCanvas,
    id: Id,
    hook: &OutputPaintedHook<Id>,
) {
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

/// The shown terminal's cursor cell, as the last drawn frame shows it, on a surface of `pixels`,
/// in the canvas's logical pixels.
fn ime_cursor<Id: Copy>(link: &RenderLink<Id>, pixels: SurfacePixels) -> Option<ImeCursor> {
    let status = link.status();
    let position = status.cursor?;
    let (cell, scale) = link.font().get()?.cell?;
    let layout = link.read(|view| view.grid_layout(cell, scale, pixels));
    let displayed = status.shared_cell.unwrap_or(cell);
    let (width, height) = (displayed.width(), displayed.height());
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

/// The shown terminal's cells under surface points, and where they draw.
pub(crate) struct SurfaceCells<Id> {
    link: Arc<RenderLink<Id>>,
    canvas: glib::WeakRef<TerminalCanvas>,
}

impl<Id: Copy> SurfaceCells<Id> {
    /// The cell drawn at `point`, in physical pixels, with its row; `None` over the padding or
    /// without a shown terminal.
    pub(crate) fn pointed_cell(&self, point: SurfacePoint) -> Option<PointedCell> {
        let pixels = self.canvas.upgrade()?.pixels()?;
        let cell = cell_at(&self.layout(pixels)?, point)?;
        let slot = self
            .link
            .read(|view| view.shown.as_ref().map(|shown| shown.slot.clone()))?;
        slot.with_frame(|frame| PointedCell::from_frame(frame, cell))
    }

    /// Where `columns` of `row` draw, in the canvas's logical pixels.
    pub(crate) fn bounds(&self, row: u16, columns: Range<u16>) -> Option<gdk::Rectangle> {
        let pixels = self.canvas.upgrade()?.pixels()?;
        Some(cell_bounds(&self.layout(pixels)?, pixels, row, columns))
    }

    fn layout(&self, pixels: SurfacePixels) -> Option<SurfaceLayout> {
        let (cell, scale) = self.link.font().get()?.cell?;
        let mut layout = self.link.read(|view| view.grid_layout(cell, scale, pixels));
        layout.cell = self.link.status().shared_cell.unwrap_or(cell);
        Some(layout)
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

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use mimux_models::ghostty::config::WindowPaddingBalance;
    use mimux_terminal_engine::{CellPixelSize, Padding};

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
