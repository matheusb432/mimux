//! What the render thread draws with: the window's [`TerminalFont`], which builds every tab's
//! cells, each tab's [`TerminalCells`], and the renderer with its images, custom shaders, and
//! glass, whose GPU objects belong to the render thread's context.
//!
//! Recently drawn tabs keep CPU cells and a copy of their terminal frame. The render thread
//! copies changed rows out of the [frame slot](mimux_gui::tab_terminal::FrameSlot) under lock,
//! then rebuilds the damaged rows outside the lock. Older tabs keep their image texture ownership
//! and rebuild from the complete slot when shown. A tab's textures go on the first draw after
//! the main thread stops listing it.
//!
//! A reloaded configuration replaces the font, colors, padding, cursor settings, and custom
//! shaders at once; a font size a binding chose survives it, as in Ghostty. It opens the font's
//! faces anew only when it chooses other faces, and compiles the custom shaders anew only when
//! they changed.

use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    pin::Pin,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use futures_util::{StreamExt as _, stream::FuturesUnordered};
use glow::HasContext as _;
use mimux_gui::{
    headless_gl::Egl,
    tab_terminal::{CopiedFrame, OutputSequence},
    terminal_cells::CursorView,
};
use mimux_models::ghostty::config::GhosttyConfig;
use mimux_terminal_engine::{CellPixelSize, RenderFrame};
use mimux_terminal_renderer::{
    cells::{Preedit, TerminalCells},
    opengl::{
        CellFrame, CellRenderer, CellRendererError, CustomProgramBinary, CustomShaderOutput,
        ShaderClock, SurfaceGeometry, SurfacePadding,
    },
    shadertoy::{CustomShader, cursor_motion::CursorMotion},
};

use super::{
    exchange::{DrawnCursor, RendererStart},
    view::{FontRequest, FontRevision, RenderView, ShownTab},
};
use crate::{
    frame_probe::{self, DrawRelay, FrameProbe, RenderStage},
    shader_animation::animation_allowed,
    shader_workshop::{ShaderLinker, WorkshopError},
    surface_layout::SurfacePixels,
    terminal_config::{MeasureCellError, TerminalConfig},
    terminal_font::TerminalFont,
};

/// What one draw drew.
#[derive(Clone, Copy, Debug)]
pub(super) struct Drawn<Id> {
    /// Whether the drawn cursor blinks.
    pub(super) cursor_blinks: bool,
    /// The shown tab, when the frame drawn for it shows its program's output.
    pub(super) output_of: Option<Id>,
    /// The program's output the frame drawn for the shown tab shows.
    pub(super) output_sequence: OutputSequence,
    pub(super) shared_cell: Option<CellPixelSize>,
    /// The cursor's cell in the drawn frame.
    pub(super) cursor: Option<DrawnCursor>,
    /// Whether the custom shaders ran in the frame or it showed their held output.
    pub(super) shader_output: CustomShaderOutput,
}

impl<Id> Drawn<Id> {
    const NOTHING: Self = Self {
        cursor_blinks: false,
        output_of: None,
        output_sequence: OutputSequence::new(0),
        shared_cell: None,
        cursor: None,
        shader_output: CustomShaderOutput::Drawn,
    };
}

pub(super) struct SurfaceDrawing<Id> {
    /// Absent when the configured fonts did not load.
    font: Option<TerminalFont>,
    /// The configuration and size the font follows.
    font_config: Arc<TerminalConfig>,
    font_request: FontRequest,
    tabs: TabCache<Id>,
    /// Present while the render thread has a context whose renderer started.
    gpu: Option<Gpu>,
    links: ShaderLinks,
    /// Whether the configuration's custom shaders changed since the GPU was asked for them.
    shaders_changed: bool,
    cursor_motion: Option<CursorMotion>,
    /// What the shown tab's cells were last rebuilt for.
    built: Option<BuiltCells<Id>>,
}

/// Whether a draw rebuilds the shown tab's cells from its terminal's newest frame, or draws the
/// cells built before.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Cells {
    Rebuilt,
    /// The cells built before, when the tab, the font, and the configuration are theirs; a frame
    /// of a new geometry shows sooner without waiting for a rebuild.
    Reused,
}

/// A tab's cells and the copy of its terminal's frame they were last rebuilt from.
#[derive(Default)]
struct TabCells {
    cells: TerminalCells,
    /// Keeps the rows copied since the last rebuild as damage.
    frame: RenderFrame,
}

/// Keep quick switches between a few tabs incremental without retaining a window-sized
/// copy of the screen and its glyphs for each visited tab.
const RECENT_TABS_MAX: usize = 4;

struct TabCache<Id> {
    entries: HashMap<Id, TabCells>,
    recent: Vec<Id>,
}

impl<Id: Copy + Eq + Hash> TabCache<Id> {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            recent: Vec::with_capacity(RECENT_TABS_MAX),
        }
    }

    fn show(&mut self, id: Id) -> &mut TabCells {
        if self.recent.first() != Some(&id) {
            self.recent.retain(|&other| other != id);
            if self.recent.len() == RECENT_TABS_MAX
                && let Some(oldest) = self.recent.pop()
                && let Some(tab) = self.entries.get_mut(&oldest)
            {
                tab.cells.discard_frame();
                tab.frame = RenderFrame::default();
            }
            self.recent.insert(0, id);
        }
        self.entries.entry(id).or_default()
    }

    fn retain(&mut self, listed: &HashSet<Id>) {
        self.entries.retain(|id, _| listed.contains(id));
        self.recent.retain(|id| listed.contains(id));
    }
}

/// What the shown tab's cells were last rebuilt for, and what drawing them showed.
struct BuiltCells<Id> {
    id: Id,
    font: FontRevision,
    config: Arc<TerminalConfig>,
    drawn: Drawn<Id>,
}

impl<Id: Copy + Eq + Hash> SurfaceDrawing<Id> {
    /// Opens the configured fonts for `view`; without them frames show only the background.
    pub(super) fn new(view: &RenderView<Id>) -> Self {
        let font = open_font(&view.config.ghostty, view.font)
            .inspect_err(|error| {
                eprintln!("the terminal font did not load, so terminals draw no text: {error}");
            })
            .ok();
        Self {
            font,
            font_config: Arc::clone(&view.config),
            font_request: view.font,
            tabs: TabCache::new(),
            gpu: None,
            links: ShaderLinks::default(),
            shaders_changed: false,
            cursor_motion: None,
            built: None,
        }
    }

    /// The font's cell and the scale it was measured at; `None` without a font.
    pub(super) fn cell(
        &self,
    ) -> Option<(CellPixelSize, mimux_terminal_renderer::font::ContentScale)> {
        self.font.as_ref().map(|font| (font.cell(), font.scale()))
    }

    /// Starts the renderer in the render thread's context, whose GL entry points `entry_points`
    /// are, running `view`'s custom shaders; how long that took, or why it failed.
    pub(super) fn start_gpu(
        &mut self,
        entry_points: (glow::Context, Rc<Egl>),
        view: &RenderView<Id>,
    ) -> Result<RendererStart, CellRendererError> {
        let started = Instant::now();
        let mut gpu = Gpu::new(entry_points)?;
        let compile_started = Instant::now();
        gpu.set_custom_shaders(&view.config.custom_shaders);
        let finished = Instant::now();
        gpu.renderer.set_cursor_motion(view.cursor_motion);
        self.cursor_motion = view.cursor_motion;
        self.shaders_changed = false;
        self.gpu = Some(gpu);
        Ok(RendererStart {
            finished,
            setup: finished.saturating_duration_since(started),
            shader_compile: finished.saturating_duration_since(compile_started),
        })
    }

    /// Whether `view` can draw the shown tab's cells as they were last rebuilt: for its tab,
    /// font, and configuration, with the tab's cells kept.
    pub(super) fn reuses_cells(&self, view: &RenderView<Id>) -> bool {
        self.built.as_ref().is_some_and(|built| {
            view.shown.as_ref().map(|shown| shown.id) == Some(built.id)
                && built.font == view.font.revision
                && Arc::ptr_eq(&built.config, &view.config)
                && self.tabs.recent.first() == Some(&built.id)
        })
    }

    /// Whether the renderer runs custom shaders whose glass passes work.
    pub(super) fn draws_glass(&self) -> bool {
        self.gpu
            .as_ref()
            .is_some_and(|gpu| gpu.renderer.draws_glass())
    }

    pub(super) fn release_frame_textures(&mut self) {
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.renderer.release_frame_textures(&gpu.gl);
            // SAFETY: the render context is current. No new frames may follow this cleanup.
            unsafe { gpu.gl.flush() };
        }
    }

    /// Frees the renderer's GPU objects; the render thread's context must be current.
    pub(super) fn stop_gpu(&mut self) {
        if let Some(gpu) = self.gpu.take() {
            gpu.destroy();
        }
    }

    /// Takes `view`'s configuration, font size, scale, workshop, cursor motion, and listed tabs;
    /// returns whether the font's cell may have changed.
    pub(super) fn follow(&mut self, view: &RenderView<Id>) -> bool {
        self.tabs.retain(&view.listed_tabs);
        self.links.set_linker(view.workshop.as_ref());
        if self.cursor_motion.is_some() != view.cursor_motion.is_some() {
            self.cursor_motion = view.cursor_motion;
            if let Some(gpu) = self.gpu.as_mut() {
                gpu.renderer.set_cursor_motion(view.cursor_motion);
            }
        }
        if !Arc::ptr_eq(&self.font_config, &view.config) {
            self.shaders_changed |= self.font_config.custom_shaders != view.config.custom_shaders;
        }
        if self.font_request == view.font && Arc::ptr_eq(&self.font_config, &view.config) {
            return false;
        }
        self.follow_font(view);
        true
    }

    fn follow_font(&mut self, view: &RenderView<Id>) {
        let request = view.font;
        if !Arc::ptr_eq(&self.font_config, &view.config) {
            let reloaded = match self.font.as_mut() {
                Some(font) => font.reconfigure(&view.config.ghostty, request.adjusted_points),
                None => open_font(&view.config.ghostty, request).map(|font| {
                    self.font = Some(font);
                }),
            };
            if let Err(error) = reloaded {
                eprintln!("the reloaded terminal font did not load, so it stays: {error}");
            }
        } else if request.adjusted_points != self.font_request.adjusted_points
            && let Some(font) = self.font.as_mut()
        {
            font.set_points(
                request
                    .adjusted_points
                    .unwrap_or_else(|| view.config.ghostty.font_size.points()),
            );
        }
        if let Some(font) = self.font.as_mut()
            && font.scale() != request.scale
        {
            font.set_scale(request.scale);
        }
        self.font_config = Arc::clone(&view.config);
        self.font_request = request;
    }

    /// Whether an animated custom shader keeps the shown tab drawing; a cursor motion counts as
    /// focus, since the preview asking for it holds the window's focus, and so does focus within a
    /// widget beside the terminal.
    pub(super) fn shader_animates(&self, view: &RenderView<Id>) -> bool {
        view.shown.is_some()
            && self
                .gpu
                .as_ref()
                .is_some_and(|gpu| gpu.renderer.has_animated_shaders())
            && animation_allowed(
                view.config.ghostty.custom_shader_animation,
                view.focused || view.focus_beside || view.cursor_motion.is_some(),
            )
    }

    /// The next answer the workshop gives, once one is pending; never resolves without.
    pub(super) fn links(&mut self) -> &mut ShaderLinks {
        &mut self.links
    }

    /// Draws the shown tab of `view` into the bound framebuffer of `pixels`, its cursor as
    /// `cursor` shows it and the input method's text at it, with the custom shaders' clock
    /// `shader_clock`, or the configured background without a tab, telling `probe` as its
    /// stages end.
    pub(super) fn render(
        &mut self,
        view: &RenderView<Id>,
        pixels: SurfacePixels,
        (cursor, cells_wanted, shader_clock): (CursorView, Cells, ShaderClock),
        probe: Option<&dyn FrameProbe>,
    ) -> Drawn<Id> {
        let reused = (cells_wanted == Cells::Reused)
            .then(|| self.built.as_ref().filter(|_| self.reuses_cells(view)))
            .flatten()
            .map(|built| Drawn {
                output_of: None,
                ..built.drawn
            });
        let Some(gpu) = self.gpu.as_mut() else {
            return Drawn::NOTHING;
        };
        // Tabs the main thread stopped listing lost their cells; their image textures go too.
        let tabs = &self.tabs;
        gpu.renderer.retain_images(&gpu.gl, |identity| {
            tabs.entries
                .values()
                .any(|tab| tab.cells.identity() == identity)
        });
        if std::mem::take(&mut self.shaders_changed) {
            let missing = gpu.ask_custom_shaders(&view.config.custom_shaders);
            self.links.link(&view.config.custom_shaders, missing, gpu);
        }
        self.links.take_answers(gpu);
        gpu.advance_custom_shaders();
        frame_probe::mark_render(probe, &gpu.gl, RenderStage::Prepared);
        let background = premultiplied_background(&view.config.ghostty);
        let (Some(shown), Some(font)) = (&view.shown, self.font.as_mut()) else {
            gpu.clear(background);
            return Drawn::NOTHING;
        };
        let tab = self.tabs.show(shown.id);
        let preedit = view.preedit.as_ref();
        let drawn = if reused.is_some() {
            reused
        } else {
            let rebuilt = rebuild_shown(shown, font, tab, (cursor, preedit));
            self.built = rebuilt.map(|drawn| BuiltCells {
                id: shown.id,
                font: view.font.revision,
                config: Arc::clone(&view.config),
                drawn,
            });
            rebuilt
        };
        frame_probe::mark_render(probe, &gpu.gl, RenderStage::CellsRebuilt);
        let Some(drawn) = drawn else {
            gpu.clear(background);
            return Drawn::NOTHING;
        };
        let layout = view.grid_layout(font.cell(), font.scale(), pixels);
        let glass = view.glass.map(|glass| glass.strip(pixels));
        let panes = view.panes_glass.panes(view.top_band, pixels);
        let padding = layout.padding;
        let surface = SurfaceGeometry {
            width: pixels.width,
            height: pixels.height,
            padding: SurfacePadding {
                top: padding.top,
                right: padding.right,
                bottom: padding.bottom,
                left: padding.left,
            },
        };
        gpu.renderer
            .set_background_interval(view.shader_power.background_interval(shader_clock));
        let shader_output = gpu.draw(
            &font.cell_frame(&tab.cells, surface, (glass, panes), shader_clock),
            probe,
        );
        Drawn {
            shader_output,
            ..drawn
        }
    }
}

/// Opens `config`'s fonts as `request` asks.
fn open_font(
    config: &GhosttyConfig,
    request: FontRequest,
) -> Result<TerminalFont, MeasureCellError> {
    let mut font = TerminalFont::new(config, request.scale)?;
    if let Some(points) = request.adjusted_points {
        font.set_points(points);
    }
    Ok(font)
}

/// Copies `shown`'s newest frame into `tab` and rebuilds its cells with `cursor` and `preedit`;
/// `None` before its terminal published a frame.
fn rebuild_shown<Id: Copy>(
    shown: &ShownTab<Id>,
    font: &mut TerminalFont,
    tab: &mut TabCells,
    (cursor, preedit): (CursorView, Option<&Preedit>),
) -> Option<Drawn<Id>> {
    let copied = shown.slot.copy_changes_into(&mut tab.frame);
    // The slot holds an empty frame until the terminal thread publishes one.
    if tab.frame.columns() == 0 {
        return None;
    }
    tab.cells.set_display_cell(copied.shared_cell.map(|cell| {
        [cell.width(), cell.height()]
            .map(|length| std::num::NonZeroU32::new(length).unwrap_or(std::num::NonZeroU32::MIN))
    }));
    font.rebuild(&mut tab.cells, &tab.frame, cursor, preedit);
    tab.frame.clear_damage();
    Some(drawn_from(&tab.frame, shown.id, copied))
}

/// What drawing `frame` of tab `id` shows, `copied` saying which of the program's output it
/// shows.
fn drawn_from<Id>(frame: &RenderFrame, id: Id, copied: CopiedFrame) -> Drawn<Id> {
    Drawn {
        shared_cell: copied.shared_cell,
        cursor_blinks: shows_blinking_cursor(frame),
        output_of: copied.shows_output.then_some(id),
        output_sequence: copied.output_sequence,
        cursor: frame.cursor().position.map(|position| DrawnCursor {
            column: position.column,
            row: position.row,
        }),
        shader_output: CustomShaderOutput::Drawn,
    }
}

/// Whether `frame` shows a cursor that blinks; one scrolled out of view or hidden does not.
fn shows_blinking_cursor(frame: &RenderFrame) -> bool {
    let cursor = frame.cursor();
    cursor.position.is_some() && cursor.visible && cursor.blinking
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

/// The renderer and the GL entry points of the render thread's context.
struct Gpu {
    gl: glow::Context,
    renderer: CellRenderer,
    /// Only the first failed draw is logged, since a broken driver fails every frame.
    draw_failed: bool,
    /// Keeps the resolved function pointers valid for the context's lifetime.
    _egl: Rc<Egl>,
}

impl Gpu {
    /// Requires the render thread's context to be current.
    fn new((gl, egl): (glow::Context, Rc<Egl>)) -> Result<Self, CellRendererError> {
        let renderer = CellRenderer::new(&gl)?;
        Ok(Self {
            gl,
            renderer,
            draw_failed: false,
            _egl: egl,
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

    /// Draws into the bound framebuffer, telling `probe` as the renderer's stages end; whether
    /// the custom shaders ran, which a failed draw counts as.
    fn draw(
        &mut self,
        frame: &CellFrame<'_>,
        probe: Option<&dyn FrameProbe>,
    ) -> CustomShaderOutput {
        let drawn = match probe {
            Some(probe) => self
                .renderer
                .draw_probed(&self.gl, frame, &mut DrawRelay(probe)),
            None => self.renderer.draw(&self.gl, frame),
        };
        drawn.unwrap_or_else(|error| {
            if !std::mem::replace(&mut self.draw_failed, true) {
                eprintln!("drawing the terminal failed, and later failures go unreported: {error}");
            }
            CustomShaderOutput::Drawn
        })
    }

    fn clear(&self, [red, green, blue, alpha]: [f32; 4]) {
        // SAFETY: the render thread's context is current for the renderer's life.
        unsafe {
            // The frame's attachment may be an sRGB view, which would encode the color again.
            self.gl.disable(glow::FRAMEBUFFER_SRGB);
            self.gl.clear_color(red, green, blue, alpha);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    /// Frees the GPU objects; requires the render thread's context to be current.
    fn destroy(self) {
        self.renderer.destroy(&self.gl);
    }
}

/// A shader and what the workshop answered for it.
pub(super) type WorkshopAnswer = (CustomShader, Result<CustomProgramBinary, WorkshopError>);

/// Links the programs of shaders the window asks for and the GPU lacks: in the window's [shader
/// workshop](crate::shader_workshop), whose binaries the GPU loads while frames keep the shaders
/// that ran, or on the render thread without one, or once the GPU refused a workshop's binary.
#[derive(Default)]
pub(super) struct ShaderLinks {
    linker: Option<ShaderLinker>,
    /// Whether the GPU refused a workshop's binary, after which shaders link here.
    refused: bool,
    /// The GLSL of shaders the workshop links.
    linking: Vec<String>,
    /// The workshop's answers to come, one per shader it links.
    pending: FuturesUnordered<Pin<Box<dyn Future<Output = WorkshopAnswer> + Send>>>,
    /// The workshop's answers, which the next draw takes.
    answers: Vec<WorkshopAnswer>,
}

impl ShaderLinks {
    fn set_linker(&mut self, linker: Option<&ShaderLinker>) {
        let same = match (&self.linker, linker) {
            (Some(current), Some(next)) => current.same_workshop(next),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.linker = linker.cloned();
        }
    }

    /// Whether the workshop has answers to give.
    pub(super) fn awaiting(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Waits for the workshop's next answer and keeps it for the next draw; returns at once
    /// without pending answers.
    pub(super) async fn hear_answer(&mut self) {
        if let Some(answer) = self.pending.next().await {
            self.answers.push(answer);
        }
    }

    /// Links `missing`, the shaders of `asked` the GPU lacks, in the workshop, dropping links it
    /// has not reached for shaders no longer asked, or here, waiting for the driver, without one.
    fn link(&mut self, asked: &[CustomShader], missing: Vec<CustomShader>, gpu: &mut Gpu) {
        let Some(linker) = self.linker.as_ref().filter(|_| !self.refused) else {
            if !missing.is_empty() {
                gpu.link_custom_programs();
            }
            return;
        };
        let wanted: Vec<&str> = asked.iter().map(CustomShader::glsl).collect();
        linker.keep_links(&wanted);
        for shader in missing {
            if self.linking.iter().any(|glsl| glsl == shader.glsl()) {
                continue;
            }
            self.linking.push(shader.glsl().to_owned());
            let answer = linker.link(&shader);
            self.pending.push(Box::pin(async move {
                let outcome = answer.await.unwrap_or(Err(WorkshopError::Dropped));
                (shader, outcome)
            }));
        }
    }

    /// Hands the GPU the programs the workshop linked, and links here those it could not.
    fn take_answers(&mut self, gpu: &mut Gpu) {
        let mut link_here = false;
        for (shader, linked) in std::mem::take(&mut self.answers) {
            self.linking.retain(|glsl| glsl != shader.glsl());
            link_here |= self.take_answer(&shader, linked, gpu);
        }
        if link_here {
            gpu.link_custom_programs();
        }
    }

    /// Hands the GPU `shader`'s program the workshop `linked`; returns whether the render thread
    /// links it itself.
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
                            "the GPU refused the shader workshop's programs, so custom shaders link on the render thread"
                        );
                        self.refused = true;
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
                self.refused = true;
                true
            }
            // A newer ask left the shader out.
            Err(WorkshopError::Dropped) => false,
            Err(WorkshopError::Failed(_)) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisiting_a_tab_keeps_it_hot_and_eviction_preserves_image_ownership() {
        let mut tabs = TabCache::new();
        for id in 0..RECENT_TABS_MAX {
            tabs.show(id);
        }
        let owner = tabs.entries[&1].cells.identity();
        tabs.show(0);
        tabs.show(RECENT_TABS_MAX);
        assert!(tabs.recent.contains(&0));
        assert!(!tabs.recent.contains(&1));
        assert_eq!(tabs.show(1).cells.identity(), owner);
        tabs.retain(&HashSet::from([0]));
        assert_eq!(tabs.recent, [0]);
        assert_eq!(tabs.entries.len(), 1);
    }
}
