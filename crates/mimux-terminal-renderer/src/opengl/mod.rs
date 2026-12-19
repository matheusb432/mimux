//! OpenGL drawing of [`TerminalCells`] through `glow`.
//!
//! Ported from Ghostty 1.4.0's `src/renderer/OpenGL.zig`, `src/renderer/opengl/`, and the render
//! passes of `drawFrame` in `src/renderer/generic.zig` (see `LICENSE-GHOSTTY`); the shaders are
//! Ghostty's GLSL. Like Ghostty, a frame draws the surface color, the cell backgrounds, and the
//! instanced text pass into an offscreen target with premultiplied blending, then copies it into
//! the framebuffer the caller bound, as Ghostty copies its target into the RGBA8 texture it
//! exports for GTK to show; mimux-gui binds such a texture, which it exports likewise. With [custom
//! shaders](CellRenderer::set_custom_shaders), the cell passes draw into a texture and the shaders
//! draw in turn, the last one into the frame's picture, and a frame's [glass strip](GlassStrip) and
//! its [glass panes](GlassPane) are blurred there after them; Mimux adds the glass, which Ghostty
//! lacks, and frames without it draw as Ghostty's do. While the glass moves, the shaders' output is
//! [held](held_output) between their frames, so a frame that changes only the glass copies it
//! instead of running them. The picture is the caller's framebuffer,
//! which takes the shaders' values as Ghostty's copy of its target would. When the cells blend
//! linearly, the picture must encode its colors to sRGB: a caller's framebuffer whose attachment
//! is sRGB-encoded, as an `SRGB8_ALPHA8` view of an RGBA8 texture is, serves as it is, and any
//! other draws through the offscreen target, copied afterwards.
//! Kitty graphics images draw between those passes by layer, as Ghostty draws them; background
//! images are not drawn. The cell passes' output stays until something they read changes, so a
//! frame that changes only what the shaders read runs only the shaders, and a frame without shaders
//! only copies the target. A custom shader that cannot discard a pixel draws without the clear and
//! blending Ghostty runs each pass with, since it writes every pixel either way.
//!
//! # Context and lifetime
//!
//! Every method needs one OpenGL 4.3 core context current on the calling thread, the same
//! context for the renderer's whole life. GPU objects are freed only by
//! [`CellRenderer::destroy`]; `Drop` cannot reach the context, so dropping a renderer leaks
//! them. The caller keeps the context alive and current until `destroy` ran, as mimux-gui's
//! render thread keeps its own context current for its whole life and destroys the renderer
//! before the context. [`TerminalCells`] and the [`FontGrid`] own no GPU objects; the renderer
//! uploads whichever tab it draws. It keeps each tab's image textures while that tab's last drawn
//! frame places them, until [`CellRenderer::retain_images`] drops the tab.

mod custom_programs;
mod custom_shaders;
mod draw_probe;
mod glass;
mod held_output;
mod images;
mod shaders;

use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glow::HasContext as _;
use thiserror::Error;

pub use self::{
    custom_programs::{CustomProgramBinary, link_custom_program_binary},
    draw_probe::{DrawProbe, DrawStage, GlassSlot, GlassStep},
    glass::{GLASS_PANES_MAX, GlassFilter, GlassPane, GlassRect, GlassStrip},
    held_output::{CustomShaderOutput, ShaderClock},
};
use self::{
    draw_probe::Unprobed,
    glass::GlassSource,
    held_output::{GlassMotion, HeldShaderOutput, ShaderInputs, ShaderOutputPlan},
};
use crate::{
    cells::{CellSettings, CellText, TerminalCells},
    font::{AtlasKind, FontGrid, FontGridId},
    images::ImageLayer,
    shadertoy::{CustomShader, cursor_motion::CursorMotion},
};

/// Ghostty requires OpenGL 4.3 for shader storage buffers and explicit bindings.
const VERSION_REQUIRED: (u32, u32) = (4, 3);
/// The binding point the shaders declare for the uniform block and the background cells.
const BINDING_GLOBALS: u32 = 1;
const BINDING_BACKGROUNDS: u32 = 1;
/// GL errors read after a frame; the queue holds one per error flag.
const GL_ERRORS_MAX: usize = 8;

const FLAG_CURSOR_WIDE: u32 = 1;
const FLAG_USE_LINEAR_BLENDING: u32 = 1 << 2;
const FLAG_USE_LINEAR_CORRECTION: u32 = 1 << 3;

/// Why GPU resources could not be created or a frame could not be drawn.
#[derive(Debug, Error)]
pub enum CellRendererError {
    /// The context is older than OpenGL 4.3 or is OpenGL ES.
    #[error(
        "the terminal renderer needs OpenGL {required_major}.{required_minor}, but the context provides {version}"
    )]
    Version {
        /// Context description.
        version: String,
        /// Required major version.
        required_major: u32,
        /// Required minor version.
        required_minor: u32,
    },
    /// A shader did not compile.
    #[error("compiling the {name} shader: {log}")]
    Compile {
        /// Shader file.
        name: &'static str,
        /// Driver log.
        log: String,
    },
    /// A program did not link.
    #[error("linking the {name} program: {log}")]
    Link {
        /// Program name.
        name: &'static str,
        /// Driver log.
        log: String,
    },
    /// The driver rejected a translated custom shader.
    #[error("the GL driver rejected custom shader {position}: {log}")]
    CustomShader {
        /// The shader's place among the configured ones, from 1.
        position: usize,
        /// Driver log.
        log: String,
    },
    /// The driver could not create an object.
    #[error("creating a GL object: {0}")]
    Create(String),
    /// The offscreen target is incomplete.
    #[error("the offscreen target is incomplete (status {status:#x})")]
    Framebuffer {
        /// `glCheckFramebufferStatus` result.
        status: u32,
    },
    /// The driver reported an error while drawing.
    #[error("OpenGL reported error {code:#x} while drawing")]
    Driver {
        /// `glGetError` result.
        code: u32,
    },
}

/// Whether the asked custom shaders run after [`CellRenderer::advance_custom_shaders`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustomShaderProgress {
    /// The asked shaders run.
    Running,
    /// The renderer lacks a program of the asked shaders, so frames keep the shaders that ran
    /// before.
    Waiting,
}

/// Space between the surface edges and the grid, in physical pixels.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct SurfacePadding {
    /// Above the first row.
    pub top: u32,
    /// Right of the last column.
    pub right: u32,
    /// Below the last row.
    pub bottom: u32,
    /// Left of the first column.
    pub left: u32,
}

/// The drawable's size in physical pixels and the padding around the grid.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SurfaceGeometry {
    /// Drawable width.
    pub width: u32,
    /// Drawable height.
    pub height: u32,
    /// Padding the grid starts after.
    pub padding: SurfacePadding,
}

/// Everything one frame reads.
#[derive(Clone, Copy)]
pub struct CellFrame<'a> {
    /// The shown tab's cells.
    pub cells: &'a TerminalCells,
    /// The grid the cells were built with, for its atlases and cell size.
    pub grid: &'a FontGrid,
    /// The settings the cells were built with.
    pub settings: &'a CellSettings,
    /// Where to draw.
    pub surface: SurfaceGeometry,
    /// A strip whose custom shader picture the frame blurs, for glass drawn over it; frames
    /// without custom shaders draw it unchanged.
    pub glass: Option<GlassStrip>,
    /// Panes whose custom shader picture the frame blurs beside the strip, each from the picture
    /// the shaders drew, for glass drawn over them; they draw back after the strip, in order. Each
    /// index keeps its own copies between frames, so a pane that keeps its index and size reuses
    /// them. Frames without custom shaders draw them unchanged.
    pub glass_panes: [Option<GlassPane>; GLASS_PANES_MAX],
    /// Whether the frame runs the custom shaders at its time or may show their held output.
    pub shader_clock: ShaderClock,
}

impl CellFrame<'_> {
    fn display_cell(&self) -> [u32; 2] {
        let metrics = self.grid.metrics();
        self.cells
            .display_cell()
            .unwrap_or([metrics.cell_width, metrics.cell_height])
    }

    fn glyph_scale(&self) -> [f32; 2] {
        let metrics = self.grid.metrics();
        let [width, height] = self.display_cell();
        [
            pixels(width) / pixels(metrics.cell_width),
            pixels(height) / pixels(metrics.cell_height),
        ]
    }
}

/// Everything the cell passes read that a frame can change.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CellPassInputs {
    cells: (u64, u64),
    atlases: [Option<(FontGridId, u64)>; 2],
    globals: Globals,
}

/// The `Globals` uniform block in std140 layout, Ghostty's `Uniforms`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Globals {
    projection_matrix: [[f32; 4]; 4],
    screen_size: [f32; 2],
    cell_size: [f32; 2],
    grid_size: [u16; 2],
    padding_0: [u32; 3],
    grid_padding: [f32; 4],
    padding_extend: u32,
    min_contrast: f32,
    cursor_position: [u16; 2],
    cursor_color: [u8; 4],
    background_color: [u8; 4],
    flags: u32,
    glyph_scale: [f32; 2],
}

const _: () = assert!(size_of::<Globals>() == 144);

impl PartialEq for Globals {
    fn eq(&self, other: &Self) -> bool {
        bytemuck::bytes_of(self) == bytemuck::bytes_of(other)
    }
}

/// A window's GPU state for drawing terminal cells; see the [module documentation](self) for
/// its context and lifetime rules.
pub struct CellRenderer {
    programs: shaders::Programs,
    full_screen_vertices: glow::VertexArray,
    text_vertices: glow::VertexArray,
    globals: glow::Buffer,
    backgrounds: GrowableBuffer,
    foregrounds: GrowableBuffer,
    grayscale: AtlasTexture,
    color: AtlasTexture,
    target: Option<Target>,
    uploaded: Option<UploadedCells>,
    /// What the output of the cell passes, kept in the target or the shaders' cells texture,
    /// shows.
    cell_passes_drawn: Option<CellPassInputs>,
    custom_shaders: Option<custom_shaders::CustomShaderPasses>,
    custom_programs: custom_programs::CustomPrograms,
    /// The shaders asked to run once the renderer holds their programs, which replace
    /// `custom_shaders` then.
    custom_shaders_asked: Option<Vec<CustomShader>>,
    cursor_motion: Option<CursorMotion>,
    images: images::ImagePass,
    glass: GlassState,
    held: HeldShaderOutput,
    /// The strip and panes of the frame drawn last, which tell whether the glass moves.
    glass_drawn: (Option<GlassStrip>, [Option<GlassPane>; GLASS_PANES_MAX]),
}

/// Whether the glass programs exist; they compile once a frame first asks for glass.
enum GlassState {
    Absent,
    Ready(Box<glass::GlassPasses>),
    /// Creating or drawing them failed, so frames draw without glass until the custom shaders
    /// change.
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct UploadedCells {
    key: (u64, u64),
    foreground_count: usize,
}

impl CellRenderer {
    /// Compiles the shaders and creates the GPU objects in the current context.
    pub fn new(gl: &glow::Context) -> Result<Self, CellRendererError> {
        let version = gl.version();
        if version.is_embedded || (version.major, version.minor) < VERSION_REQUIRED {
            return Err(CellRendererError::Version {
                version: format!("{version:?}"),
                required_major: VERSION_REQUIRED.0,
                required_minor: VERSION_REQUIRED.1,
            });
        }
        let programs = shaders::Programs::new(gl)?;
        let mut objects = PartialObjects::default();
        let result = Self::create_objects(gl, &mut objects).and_then(|renderer_objects| {
            // SAFETY: the caller made a GL 4.3 core context current.
            let images = unsafe { images::ImagePass::new(gl) }?;
            Ok((renderer_objects, images))
        });
        match result {
            Ok((renderer_objects, images)) => Ok(Self {
                programs,
                full_screen_vertices: renderer_objects.full_screen_vertices,
                text_vertices: renderer_objects.text_vertices,
                globals: renderer_objects.globals,
                backgrounds: GrowableBuffer::new(renderer_objects.backgrounds),
                foregrounds: GrowableBuffer::new(renderer_objects.foregrounds),
                grayscale: AtlasTexture::new(renderer_objects.grayscale, AtlasKind::Grayscale),
                color: AtlasTexture::new(renderer_objects.color, AtlasKind::Color),
                target: None,
                uploaded: None,
                cell_passes_drawn: None,
                custom_shaders: None,
                custom_programs: custom_programs::CustomPrograms::new(),
                custom_shaders_asked: None,
                cursor_motion: None,
                images,
                glass: GlassState::Absent,
                held: HeldShaderOutput::new(),
                glass_drawn: (None, [None; GLASS_PANES_MAX]),
            }),
            Err(error) => {
                objects.destroy(gl);
                programs.destroy(gl);
                Err(error)
            }
        }
    }

    fn create_objects(
        gl: &glow::Context,
        objects: &mut PartialObjects,
    ) -> Result<RendererObjects, CellRendererError> {
        // SAFETY: the caller made a GL 4.3 core context current; every object is created and
        // configured in it and recorded in `objects` so a failure can free it.
        unsafe {
            let full_screen_vertices = gl
                .create_vertex_array()
                .map_err(CellRendererError::Create)?;
            objects.vertex_arrays.push(full_screen_vertices);
            let text_vertices = gl
                .create_vertex_array()
                .map_err(CellRendererError::Create)?;
            objects.vertex_arrays.push(text_vertices);
            gl.bind_vertex_array(Some(text_vertices));
            describe_cell_text(gl);
            gl.bind_vertex_array(None);

            let mut buffer = || -> Result<glow::Buffer, CellRendererError> {
                let buffer = gl.create_buffer().map_err(CellRendererError::Create)?;
                objects.buffers.push(buffer);
                Ok(buffer)
            };
            let globals = buffer()?;
            let backgrounds = buffer()?;
            let foregrounds = buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(globals));
            gl.buffer_data_size(
                glow::ARRAY_BUFFER,
                gl_size(size_of::<Globals>()),
                glow::DYNAMIC_DRAW,
            );
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            let mut texture = || -> Result<glow::Texture, CellRendererError> {
                let texture = gl.create_texture().map_err(CellRendererError::Create)?;
                objects.textures.push(texture);
                Ok(texture)
            };
            let grayscale = texture()?;
            let color = texture()?;
            Ok(RendererObjects {
                full_screen_vertices,
                text_vertices,
                globals,
                backgrounds,
                foregrounds,
                grayscale,
                color,
            })
        }
    }

    /// Runs `shaders` in order over every later frame, each reading the previous one's output,
    /// or none when empty; replaces the shaders set before, linking any program the renderer
    /// does not hold and waiting for the driver.
    ///
    /// When the driver rejects one of them, no custom shader runs and frames draw the cells
    /// directly, as without any.
    pub fn set_custom_shaders(
        &mut self,
        gl: &glow::Context,
        shaders: &[CustomShader],
    ) -> Result<(), CellRendererError> {
        self.ask_custom_shaders(gl, shaders)?;
        self.link_custom_programs(gl)?;
        self.advance_custom_shaders(gl).map(|_| ())
    }

    /// Asks for `shaders` to run as [`Self::set_custom_shaders`] does once the renderer holds
    /// every program, running them at once when it does; until then frames keep the shaders that
    /// ran before. Returns the shaders whose programs it lacks, which
    /// [`Self::add_custom_program_binary`] or [`Self::link_custom_programs`] supply.
    pub fn ask_custom_shaders(
        &mut self,
        gl: &glow::Context,
        shaders: &[CustomShader],
    ) -> Result<Vec<CustomShader>, CellRendererError> {
        let missing: Vec<CustomShader> = shaders
            .iter()
            .filter(|shader| self.custom_programs.get(shader.glsl()).is_none())
            .cloned()
            .collect();
        self.custom_shaders_asked = Some(shaders.to_vec());
        self.advance_custom_shaders(gl)?;
        Ok(missing)
    }

    /// Takes `shader`'s program as `binary`, which [`link_custom_program_binary`] made in
    /// another context of the same driver; false when the driver refuses it, as after a driver
    /// update, which leaves the program to [`Self::link_custom_programs`].
    pub fn add_custom_program_binary(
        &mut self,
        gl: &glow::Context,
        shader: &CustomShader,
        binary: &CustomProgramBinary,
    ) -> Result<bool, CellRendererError> {
        self.custom_programs.load(gl, shader.glsl(), binary)
    }

    /// Records that the driver rejected `shader` with `log` in another context.
    pub fn add_rejected_custom_shader(&mut self, shader: &CustomShader, log: String) {
        self.custom_programs.reject(shader.glsl(), log);
    }

    /// Links every asked shader's program the renderer lacks here, waiting for the driver.
    pub fn link_custom_programs(&mut self, gl: &glow::Context) -> Result<(), CellRendererError> {
        let Some(asked) = self.custom_shaders_asked.as_ref() else {
            return Ok(());
        };
        for shader in asked {
            self.custom_programs.link(gl, shader.glsl())?;
        }
        Ok(())
    }

    /// Runs the asked shaders once the renderer holds every program; a rejected shader leaves no
    /// custom shader running, as [`Self::set_custom_shaders`] does.
    pub fn advance_custom_shaders(
        &mut self,
        gl: &glow::Context,
    ) -> Result<CustomShaderProgress, CellRendererError> {
        let Some(asked) = self.custom_shaders_asked.take() else {
            return Ok(CustomShaderProgress::Running);
        };
        let mut programs = Vec::with_capacity(asked.len());
        for (index, shader) in asked.iter().enumerate() {
            match self.custom_programs.get(shader.glsl()) {
                Some(custom_programs::ProgramState::Ready(program)) => programs.push(program),
                Some(custom_programs::ProgramState::Rejected(log)) => {
                    self.replace_custom_shaders(gl, None);
                    return Err(CellRendererError::CustomShader {
                        position: index + 1,
                        log,
                    });
                }
                None => {
                    self.custom_shaders_asked = Some(asked);
                    return Ok(CustomShaderProgress::Waiting);
                }
            }
        }
        let passes = if asked.is_empty() {
            None
        } else {
            match custom_shaders::CustomShaderPasses::new(gl, programs, &asked) {
                Ok(passes) => Some(passes),
                Err(error) => {
                    self.replace_custom_shaders(gl, None);
                    return Err(error);
                }
            }
        };
        self.replace_custom_shaders(gl, passes);
        let in_use: Vec<&str> = asked.iter().map(CustomShader::glsl).collect();
        self.custom_programs.evict(gl, &in_use);
        Ok(CustomShaderProgress::Running)
    }

    /// Runs `passes` from the next frame on, or no custom shader.
    fn replace_custom_shaders(
        &mut self,
        gl: &glow::Context,
        passes: Option<custom_shaders::CustomShaderPasses>,
    ) {
        self.cell_passes_drawn = None;
        // SAFETY: the caller keeps this renderer's context current (see the module docs).
        unsafe { self.held.release(gl) };
        if let Some(passes) = std::mem::replace(&mut self.custom_shaders, passes) {
            passes.destroy(gl);
        }
        if matches!(self.glass, GlassState::Failed) {
            self.glass = GlassState::Absent;
        }
    }

    /// Has custom shaders read the cursor `motion` moves in place of the drawn one from the next
    /// frame on, or the drawn one again with `None`; the caller draws the frames that show it.
    pub fn set_cursor_motion(&mut self, motion: Option<CursorMotion>) {
        self.cursor_motion = motion;
    }

    /// Whether a custom shader's output changes from frame to frame on its own, so the caller
    /// should keep drawing frames while it wants the shader animated.
    #[must_use]
    pub fn has_animated_shaders(&self) -> bool {
        self.custom_shaders
            .as_ref()
            .is_some_and(custom_shaders::CustomShaderPasses::is_animated)
    }

    /// Whether frames blur their glass: they run custom shaders, and the glass passes have not
    /// failed.
    #[must_use]
    pub const fn draws_glass(&self) -> bool {
        self.custom_shaders.is_some() && !matches!(self.glass, GlassState::Failed)
    }

    /// Releases offscreen pictures and intermediate textures while drawing is paused.
    /// The next frame redraws the cells using the existing uploads and shader state.
    pub fn release_frame_textures(&mut self, gl: &glow::Context) {
        self.cell_passes_drawn = None;
        // SAFETY: the caller keeps the renderer's context current. Releasing textures
        // binds internal framebuffers to detach them, so restore both caller bindings.
        unsafe {
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            self.drop_target(gl);
            self.held.release(gl);
            if let Some(passes) = &mut self.custom_shaders {
                passes.release_textures(gl);
            }
            if let GlassState::Ready(passes) = &mut self.glass {
                passes.release_textures(gl);
            }
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
        }
    }

    /// Run a compatible first shader's lighting separately at this minimum interval.
    /// Text and the rest of the shader stack still follow each draw.
    pub fn set_background_interval(&mut self, interval: Option<std::time::Duration>) {
        if let Some(passes) = self.custom_shaders.as_mut() {
            passes.background_interval = interval;
        }
    }

    /// Frees the image textures of every tab whose cells' [identity](TerminalCells::identity)
    /// `live` no longer names, as when a tab closes.
    pub fn retain_images(&mut self, gl: &glow::Context, live: impl Fn(u64) -> bool) {
        // SAFETY: the caller keeps this renderer's context current (see the module docs).
        unsafe { self.images.retain(gl, live) };
    }

    /// How many image textures the renderer holds across tabs.
    #[must_use]
    pub fn image_texture_count(&self) -> usize {
        self.images.texture_count()
    }

    /// Draws `frame` into the framebuffer bound for drawing when called, covering its
    /// `frame.surface` rectangle from the origin, and restores the bindings it changed; says
    /// whether the custom shaders ran. Glass reads that framebuffer back, so it is the default
    /// framebuffer or one with a color attachment.
    pub fn draw(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
    ) -> Result<CustomShaderOutput, CellRendererError> {
        self.draw_at(gl, frame, Instant::now())
    }

    /// Draws `frame` as [`Self::draw`] does, telling `probe` as each [`DrawStage`] ends.
    pub fn draw_probed(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        probe: &mut dyn DrawProbe,
    ) -> Result<CustomShaderOutput, CellRendererError> {
        self.draw_with(gl, frame, Instant::now(), probe)
    }

    /// Draws `frame` as [`Self::draw`] does, with the custom shaders' clock and the cursor's
    /// motion at `now` instead of the current time, as a picture of a shader's moment needs.
    pub fn draw_at(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        now: Instant,
    ) -> Result<CustomShaderOutput, CellRendererError> {
        self.draw_with(gl, frame, now, &mut Unprobed)
    }

    fn draw_with<P: DrawProbe + ?Sized>(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        now: Instant,
        probe: &mut P,
    ) -> Result<CustomShaderOutput, CellRendererError> {
        let SurfaceGeometry { width, height, .. } = frame.surface;
        if width == 0 || height == 0 {
            return Ok(CustomShaderOutput::Drawn);
        }
        let linear = frame.settings.alpha_blending.is_linear();
        // SAFETY: the caller keeps this renderer's context current (see the module docs);
        // every object used below was created in it, and sizes come from the uploaded data.
        unsafe {
            let saved = SavedState::read(gl);
            let result = self.draw_current(gl, frame, (linear, saved.draw_framebuffer), now, probe);
            saved.restore(gl);
            let result = result.and_then(|output| first_gl_error(gl).map(|()| output));
            probe.stage_ended(gl, DrawStage::Finished);
            if result.is_err() {
                self.cell_passes_drawn = None;
                self.held.forget();
            }
            result
        }
    }

    /// # Safety
    ///
    /// The renderer's context must be current.
    unsafe fn draw_current<P: DrawProbe + ?Sized>(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        (linear, destination): (bool, Option<glow::Framebuffer>),
        now: Instant,
        probe: &mut P,
    ) -> Result<CustomShaderOutput, CellRendererError> {
        let SurfaceGeometry { width, height, .. } = frame.surface;
        let glass_motion = self.glass_motion(&(frame.glass, frame.glass_panes));
        // SAFETY: guaranteed by the caller.
        unsafe {
            // Without custom shaders the target keeps the cell passes' picture between frames;
            // with them it holds the sRGB-encoded picture of cells that blend linearly, unless the
            // destination encodes to sRGB itself.
            let target = if self.custom_shaders.is_some()
                && (!linear
                    || DestinationEncoding::read(gl, destination) == DestinationEncoding::Srgb)
            {
                self.drop_target(gl);
                None
            } else {
                Some(self.target_for(gl, width, height, linear)?)
            };
            let picture = target.map_or(
                Picture {
                    framebuffer: destination,
                    width,
                    height,
                    linear,
                },
                Target::picture,
            );
            self.grayscale.sync(gl, frame.grid);
            self.color.sync(gl, frame.grid);
            probe.stage_ended(gl, DrawStage::AtlasesSynced);
            let foreground_count = self.upload_cells(gl, frame.cells);
            probe.stage_ended(gl, DrawStage::CellsUploaded);
            let inputs = CellPassInputs {
                cells: frame.cells.upload_key(),
                atlases: [self.grayscale.synced, self.color.synced],
                globals: globals(frame, linear),
            };
            gl.viewport(0, 0, gl_length(width), gl_length(height));
            // Clears keep to the surface within a larger destination.
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(0, 0, gl_length(width), gl_length(height));
            if self.cell_passes_drawn != Some(inputs) {
                self.cell_passes_drawn = None;
                self.draw_cell_passes(
                    gl,
                    frame,
                    &inputs.globals,
                    picture,
                    linear,
                    foreground_count,
                )?;
                self.cell_passes_drawn = Some(inputs);
            }
            probe.stage_ended(gl, DrawStage::CellPassesDrawn);

            let (output, source) = self.draw_custom_shaders(
                gl,
                frame,
                (&inputs, glass_motion),
                (picture, now),
                probe,
            )?;
            probe.stage_ended(gl, DrawStage::CustomShadersDrawn);
            let glass = if glass_motion == GlassMotion::Absent {
                if let GlassState::Ready(passes) = &mut self.glass {
                    passes.release_textures(gl);
                }
                Ok(())
            } else {
                self.draw_glass(
                    gl,
                    &(frame.glass, frame.glass_panes),
                    source,
                    picture,
                    probe,
                )
            };
            probe.stage_ended(gl, DrawStage::GlassDrawn);

            if let Some(target) = target {
                // The target holds sRGB-encoded values; copy them unchanged, as Ghostty presents.
                gl.disable(glow::FRAMEBUFFER_SRGB);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(target.framebuffer));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, destination);
                let (width, height) = (gl_length(width), gl_length(height));
                gl.blit_framebuffer(
                    0,
                    0,
                    width,
                    height,
                    0,
                    0,
                    width,
                    height,
                    glow::COLOR_BUFFER_BIT,
                    glow::NEAREST,
                );
            }
            probe.stage_ended(gl, DrawStage::Copied);
            glass.map(|()| output)
        }
    }

    /// Runs the custom shaders for `frame` at `now` into `picture`, or copies their held output
    /// there, as the frame's clock, `cells`, the cell passes' inputs, and `glass_motion` allow;
    /// says which, and what the frame's glass blurs.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current, with the frame's cell passes drawn.
    unsafe fn draw_custom_shaders<P: DrawProbe + ?Sized>(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        (cells, glass_motion): (&CellPassInputs, GlassMotion),
        (picture, now): (Picture, Instant),
        probe: &mut P,
    ) -> Result<(CustomShaderOutput, GlassSource), CellRendererError> {
        let Some(passes) = self.custom_shaders.as_mut() else {
            return Ok((CustomShaderOutput::Drawn, GlassSource::Picture));
        };
        let inputs = self.cursor_motion.is_none().then(|| ShaderInputs {
            cells: *cells,
            screen: frame.cells.shader_screen().map(|(_, key)| key),
            focused: frame.cells.focused(),
            surface: frame.surface,
        });
        let plan = self
            .held
            .plan(inputs.as_ref(), frame.shader_clock, glass_motion);
        // SAFETY: guaranteed by the caller.
        unsafe {
            let (output, held) = match (plan, self.held.current()) {
                (ShaderOutputPlan::CopyHeld, Some(held)) => (CustomShaderOutput::Held, held),
                (ShaderOutputPlan::CopyHeld | ShaderOutputPlan::RunIntoHeld, _) => {
                    let held = self.held.redraw(gl, picture, inputs.as_ref())?;
                    passes.draw(
                        gl,
                        frame,
                        (self.cursor_motion.as_mut(), now),
                        held.picture,
                        self.full_screen_vertices,
                        probe,
                    );
                    (CustomShaderOutput::Drawn, held)
                }
                (ShaderOutputPlan::RunIntoPicture, held) => {
                    // Adjacent animation frames can round to the same geometry. Keep the
                    // allocation across one such frame, but invalidate its pixels now.
                    if glass_motion == GlassMotion::Resting && held.is_some() {
                        self.held.forget();
                    } else {
                        self.held.release(gl);
                    }
                    passes.draw(
                        gl,
                        frame,
                        (self.cursor_motion.as_mut(), now),
                        picture,
                        self.full_screen_vertices,
                        probe,
                    );
                    return Ok((CustomShaderOutput::Drawn, GlassSource::Picture));
                }
            };
            HeldShaderOutput::copy_into(gl, held, picture);
            probe.stage_ended(gl, DrawStage::ShaderOutputCopied);
            Ok((output, GlassSource::Held(held)))
        }
    }

    /// How `glass`, the strip and panes of the frame about to draw, compares with the frame
    /// drawn before's, which it replaces; absent when the frame blurs no glass.
    fn glass_motion(
        &mut self,
        glass: &(Option<GlassStrip>, [Option<GlassPane>; GLASS_PANES_MAX]),
    ) -> GlassMotion {
        let before = std::mem::replace(&mut self.glass_drawn, *glass);
        let (strip, panes) = glass;
        if !self.draws_glass() || (strip.is_none() && panes.iter().all(Option::is_none)) {
            GlassMotion::Absent
        } else if before == *glass {
            GlassMotion::Resting
        } else {
            GlassMotion::Moving
        }
    }

    /// Blurs `glass`'s strip and panes of the shaders' output in `source` and draws them back
    /// over `picture`, creating the glass passes the first time, telling `probe` as each step
    /// ends. A failure is returned once; later frames draw without glass.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current, with the custom shaders' output in `picture` and
    /// `source`.
    unsafe fn draw_glass<P: DrawProbe + ?Sized>(
        &mut self,
        gl: &glow::Context,
        glass: &(Option<GlassStrip>, [Option<GlassPane>; GLASS_PANES_MAX]),
        source: GlassSource,
        picture: Picture,
        probe: &mut P,
    ) -> Result<(), CellRendererError> {
        if matches!(self.glass, GlassState::Absent) {
            self.glass = match glass::GlassPasses::new(gl) {
                Ok(passes) => GlassState::Ready(Box::new(passes)),
                Err(error) => {
                    self.glass = GlassState::Failed;
                    return Err(error);
                }
            };
        }
        let GlassState::Ready(passes) = &mut self.glass else {
            return Ok(());
        };
        // SAFETY: guaranteed by the caller.
        let drawn =
            unsafe { passes.draw(gl, glass, source, picture, self.full_screen_vertices, probe) };
        if drawn.is_err()
            && let GlassState::Ready(passes) =
                std::mem::replace(&mut self.glass, GlassState::Failed)
        {
            passes.destroy(gl);
        }
        drawn
    }

    /// Draws the surface color, images, backgrounds, and text into the custom shaders' cells
    /// texture, or into `picture` without shaders.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current, with this frame's cells uploaded.
    unsafe fn draw_cell_passes(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        globals: &Globals,
        picture: Picture,
        linear: bool,
        foreground_count: usize,
    ) -> Result<(), CellRendererError> {
        let SurfaceGeometry { width, height, .. } = frame.surface;
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.globals));
            gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytemuck::bytes_of(globals));
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            match self.custom_shaders.as_mut() {
                Some(passes) => passes.bind_cell_target(gl, width, height)?,
                None => gl.bind_framebuffer(glow::FRAMEBUFFER, picture.framebuffer),
            }
            // Ghostty keeps sRGB writes enabled throughout; here they are enabled only for the
            // sRGB attachments, the linear target and the custom shaders' textures.
            if linear || self.custom_shaders.is_some() {
                gl.enable(glow::FRAMEBUFFER_SRGB);
            } else {
                gl.disable(glow::FRAMEBUFFER_SRGB);
            }
            // The surface color's pass writes every pixel without blending, so nothing clears
            // first.
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, BINDING_GLOBALS, Some(self.globals));
            gl.bind_buffer_base(
                glow::SHADER_STORAGE_BUFFER,
                BINDING_BACKGROUNDS,
                Some(self.backgrounds.buffer),
            );

            gl.bind_vertex_array(Some(self.full_screen_vertices));
            gl.disable(glow::BLEND);
            gl.use_program(Some(self.programs.background_color));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            let [columns, rows] = frame.cells.grid_size();
            if columns > 0 && rows > 0 {
                gl.enable(glow::BLEND);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                self.images
                    .draw(gl, self.programs.image, ImageLayer::BelowBackground);
                gl.bind_vertex_array(Some(self.full_screen_vertices));
                gl.use_program(Some(self.programs.cell_background));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                self.images
                    .draw(gl, self.programs.image, ImageLayer::BelowText);

                if foreground_count > 0 {
                    gl.use_program(Some(self.programs.cell_text));
                    gl.bind_vertex_array(Some(self.text_vertices));
                    gl.bind_vertex_buffer(
                        0,
                        Some(self.foregrounds.buffer),
                        0,
                        gl_size(size_of::<CellText>()),
                    );
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_RECTANGLE, Some(self.grayscale.texture));
                    gl.active_texture(glow::TEXTURE1);
                    gl.bind_texture(glow::TEXTURE_RECTANGLE, Some(self.color.texture));
                    gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, gl_size(foreground_count));
                }
                self.images
                    .draw(gl, self.programs.image, ImageLayer::AboveText);
            }
        }
        Ok(())
    }

    /// The offscreen target for this size and blending, recreated when either changed.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current.
    unsafe fn target_for(
        &mut self,
        gl: &glow::Context,
        width: u32,
        height: u32,
        linear: bool,
    ) -> Result<Target, CellRendererError> {
        if let Some(target) = self.target
            && target.width == width
            && target.height == height
            && target.linear == linear
        {
            return Ok(target);
        }
        // SAFETY: guaranteed by the caller.
        unsafe {
            if let Some(target) = self.target.take() {
                target.destroy(gl);
            }
            let target = Target::new(gl, width, height, linear)?;
            self.target = Some(target);
            self.cell_passes_drawn = None;
            Ok(target)
        }
    }

    /// Frees the offscreen target while frames draw without it.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current.
    unsafe fn drop_target(&mut self, gl: &glow::Context) {
        if let Some(target) = self.target.take() {
            // SAFETY: guaranteed by the caller.
            unsafe { target.destroy(gl) };
        }
    }

    /// Uploads the cells and their images unless they are the ones uploaded last; returns the text
    /// instances.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current.
    unsafe fn upload_cells(&mut self, gl: &glow::Context, cells: &TerminalCells) -> usize {
        let key = cells.upload_key();
        if let Some(uploaded) = self.uploaded
            && uploaded.key == key
        {
            return uploaded.foreground_count;
        }
        let lists = cells.foreground_lists();
        let foreground_count = lists.iter().map(Vec::len).sum();
        // SAFETY: guaranteed by the caller.
        unsafe {
            self.backgrounds
                .sync(gl, [bytemuck::cast_slice(cells.backgrounds())].into_iter());
            self.foregrounds.sync(
                gl,
                lists
                    .iter()
                    .map(|list| bytemuck::cast_slice::<CellText, u8>(list)),
            );
            self.images.prepare(gl, cells);
        }
        self.uploaded = Some(UploadedCells {
            key,
            foreground_count,
        });
        foreground_count
    }

    /// Frees every GPU object; the context must be current, as for every other method.
    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the caller keeps this renderer's context current; each object was created in
        // it and is deleted exactly once because `self` is consumed.
        unsafe {
            self.programs.destroy(gl);
            gl.delete_vertex_array(self.full_screen_vertices);
            gl.delete_vertex_array(self.text_vertices);
            gl.delete_buffer(self.globals);
            gl.delete_buffer(self.backgrounds.buffer);
            gl.delete_buffer(self.foregrounds.buffer);
            gl.delete_texture(self.grayscale.texture);
            gl.delete_texture(self.color.texture);
            if let Some(target) = self.target {
                target.destroy(gl);
            }
            self.images.destroy(gl);
        }
        self.held.destroy(gl);
        if let Some(passes) = self.custom_shaders {
            passes.destroy(gl);
        }
        self.custom_programs.destroy(gl);
        if let GlassState::Ready(passes) = self.glass {
            passes.destroy(gl);
        }
    }
}

struct RendererObjects {
    full_screen_vertices: glow::VertexArray,
    text_vertices: glow::VertexArray,
    globals: glow::Buffer,
    backgrounds: glow::Buffer,
    foregrounds: glow::Buffer,
    grayscale: glow::Texture,
    color: glow::Texture,
}

/// Objects created so far, freed when a later creation fails.
#[derive(Default)]
struct PartialObjects {
    vertex_arrays: Vec<glow::VertexArray>,
    buffers: Vec<glow::Buffer>,
    textures: Vec<glow::Texture>,
}

impl PartialObjects {
    fn destroy(self, gl: &glow::Context) {
        // SAFETY: the objects were created in the current context and are deleted once.
        unsafe {
            for vertex_array in self.vertex_arrays {
                gl.delete_vertex_array(vertex_array);
            }
            for buffer in self.buffers {
                gl.delete_buffer(buffer);
            }
            for texture in self.textures {
                gl.delete_texture(texture);
            }
        }
    }
}

/// Declares the `cell_text` vertex attributes for [`CellText`] instances on binding 0.
///
/// # Safety
///
/// A context must be current with the text vertex array bound.
unsafe fn describe_cell_text(gl: &glow::Context) {
    let attributes: [(i32, u32, usize); 7] = [
        (
            2,
            glow::UNSIGNED_INT,
            std::mem::offset_of!(CellText, glyph_position),
        ),
        (
            2,
            glow::UNSIGNED_INT,
            std::mem::offset_of!(CellText, glyph_size),
        ),
        (2, glow::SHORT, std::mem::offset_of!(CellText, bearings)),
        (
            2,
            glow::UNSIGNED_SHORT,
            std::mem::offset_of!(CellText, grid_position),
        ),
        (
            4,
            glow::UNSIGNED_BYTE,
            std::mem::offset_of!(CellText, color),
        ),
        (
            1,
            glow::UNSIGNED_BYTE,
            std::mem::offset_of!(CellText, atlas),
        ),
        (
            1,
            glow::UNSIGNED_BYTE,
            std::mem::offset_of!(CellText, flags),
        ),
    ];
    // SAFETY: guaranteed by the caller.
    unsafe {
        for (index, (size, data_type, offset)) in (0_u32..).zip(attributes) {
            gl.enable_vertex_attrib_array(index);
            gl.vertex_attrib_binding(index, 0);
            gl.vertex_attrib_format_i32(index, size, data_type, u32::try_from(offset).unwrap_or(0));
        }
        gl.vertex_binding_divisor(0, 1);
    }
}

/// A buffer that grows to twice the data it must hold, as Ghostty's buffers do.
struct GrowableBuffer {
    buffer: glow::Buffer,
    capacity_bytes: usize,
}

impl GrowableBuffer {
    fn new(buffer: glow::Buffer) -> Self {
        Self {
            buffer,
            capacity_bytes: 0,
        }
    }

    /// Replaces the contents with `parts` in order.
    ///
    /// # Safety
    ///
    /// The buffer's context must be current.
    unsafe fn sync<'a>(
        &mut self,
        gl: &glow::Context,
        parts: impl Iterator<Item = &'a [u8]> + Clone,
    ) {
        let length: usize = parts.clone().map(<[u8]>::len).sum();
        // SAFETY: guaranteed by the caller; writes stay within the allocated capacity.
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.buffer));
            // A zero-sized storage buffer cannot be bound, so keep at least one word.
            if length > self.capacity_bytes || self.capacity_bytes == 0 {
                self.capacity_bytes = length.saturating_mul(2).max(size_of::<u32>());
                gl.buffer_data_size(
                    glow::ARRAY_BUFFER,
                    gl_size(self.capacity_bytes),
                    glow::DYNAMIC_DRAW,
                );
            }
            let mut offset = 0;
            for part in parts.filter(|part| !part.is_empty()) {
                gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, gl_size(offset), part);
                offset += part.len();
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
    }
}

/// A rectangle texture mirroring one of the grid's atlases.
struct AtlasTexture {
    texture: glow::Texture,
    kind: AtlasKind,
    dimensions: (u32, u32),
    synced: Option<(FontGridId, u64)>,
}

impl AtlasTexture {
    fn new(texture: glow::Texture, kind: AtlasKind) -> Self {
        Self {
            texture,
            kind,
            dimensions: (0, 0),
            synced: None,
        }
    }

    /// Upload occupied rows, growing the storage geometrically as glyphs fill the atlas.
    ///
    /// # Safety
    ///
    /// The texture's context must be current.
    unsafe fn sync(&mut self, gl: &glow::Context, grid: &FontGrid) {
        let atlas = grid.atlas(self.kind);
        let version = (grid.id(), atlas.revision());
        if self.synced == Some(version) {
            return;
        }
        let (internal_format, format) = match self.kind {
            AtlasKind::Grayscale => (glow::R8, glow::RED),
            AtlasKind::Color => (glow::SRGB8_ALPHA8, glow::RGBA),
        };
        let rows = atlas.upload_height();
        let height = rows.next_power_of_two().min(atlas.size());
        let width = gl_length(atlas.size());
        // SAFETY: the uploaded rows are a prefix of the square atlas of this format.
        unsafe {
            gl.bind_texture(glow::TEXTURE_RECTANGLE, Some(self.texture));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            if self.dimensions != (atlas.size(), height) {
                for (parameter, value) in [
                    (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                    (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_RECTANGLE, parameter, gl_enum(value));
                }
                gl.tex_image_2d(
                    glow::TEXTURE_RECTANGLE,
                    0,
                    gl_enum(internal_format),
                    width,
                    gl_length(height),
                    0,
                    format,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                self.dimensions = (atlas.size(), height);
            }
            gl.tex_sub_image_2d(
                glow::TEXTURE_RECTANGLE,
                0,
                0,
                0,
                width,
                gl_length(rows),
                format,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(atlas.pixels())),
            );
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.bind_texture(glow::TEXTURE_RECTANGLE, None);
        }
        self.synced = Some(version);
    }
}

/// The offscreen render target: a renderbuffer-backed framebuffer the size of the surface.
///
/// Its storage is sRGB only when the cells blend linearly. Ghostty 1.4.0's is sRGB for every
/// blending, which encodes native blending's gamma-encoded colors a second time; Mimux's
/// configuration does not select native blending.
#[derive(Clone, Copy, Debug)]
struct Target {
    framebuffer: glow::Framebuffer,
    renderbuffer: glow::Renderbuffer,
    width: u32,
    height: u32,
    linear: bool,
}

impl Target {
    /// # Safety
    ///
    /// A context must be current.
    unsafe fn new(
        gl: &glow::Context,
        width: u32,
        height: u32,
        linear: bool,
    ) -> Result<Self, CellRendererError> {
        // SAFETY: guaranteed by the caller; the objects are freed on failure.
        unsafe {
            let renderbuffer = gl
                .create_renderbuffer()
                .map_err(CellRendererError::Create)?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(renderbuffer));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                if linear {
                    glow::SRGB8_ALPHA8
                } else {
                    glow::RGBA8
                },
                gl_length(width),
                gl_length(height),
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            let framebuffer = match gl.create_framebuffer() {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    gl.delete_renderbuffer(renderbuffer);
                    return Err(CellRendererError::Create(error));
                }
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(renderbuffer),
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            let target = Self {
                framebuffer,
                renderbuffer,
                width,
                height,
                linear,
            };
            if status != glow::FRAMEBUFFER_COMPLETE {
                target.destroy(gl);
                return Err(CellRendererError::Framebuffer { status });
            }
            Ok(target)
        }
    }

    /// # Safety
    ///
    /// The target's context must be current.
    unsafe fn destroy(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_renderbuffer(self.renderbuffer);
        }
    }

    const fn picture(self) -> Picture {
        Picture {
            framebuffer: Some(self.framebuffer),
            width: self.width,
            height: self.height,
            linear: self.linear,
        }
    }
}

/// The framebuffer a frame's custom shaders draw their picture into and its glass blurs, covering
/// the surface from its origin.
#[derive(Clone, Copy, Debug)]
struct Picture {
    framebuffer: Option<glow::Framebuffer>,
    width: u32,
    height: u32,
    /// Whether the cells blend linearly, so the picture's colors are linear and stored
    /// sRGB-encoded.
    linear: bool,
}

impl Picture {
    /// Binds the picture for drawing, with writes encoded to sRGB when its colors are linear and
    /// stored unchanged otherwise, whatever encoding the framebuffer declares.
    ///
    /// # Safety
    ///
    /// The picture's context must be current.
    unsafe fn bind_for_drawing(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, self.framebuffer);
            if self.linear {
                gl.enable(glow::FRAMEBUFFER_SRGB);
            } else {
                gl.disable(glow::FRAMEBUFFER_SRGB);
            }
        }
    }
}

/// How the framebuffer a frame draws into stores its colors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DestinationEncoding {
    /// Writes store their values unchanged, as into an RGBA8 attachment.
    Linear,
    /// Writes with `GL_FRAMEBUFFER_SRGB` enabled encode to sRGB, as into an `SRGB8_ALPHA8`
    /// attachment or view.
    Srgb,
}

impl DestinationEncoding {
    /// The encoding of `destination`'s first color attachment, bound for drawing; the default
    /// framebuffer and a missing attachment count as linear.
    ///
    /// # Safety
    ///
    /// A context must be current, with `destination` bound for drawing.
    unsafe fn read(gl: &glow::Context, destination: Option<glow::Framebuffer>) -> Self {
        if destination.is_none() {
            return Self::Linear;
        }
        // SAFETY: guaranteed by the caller; the encoding is asked only of an attachment that
        // exists, since asking it of none is an error.
        unsafe {
            let attached = gl.get_framebuffer_attachment_parameter_i32(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
            );
            if attached == gl_enum(glow::NONE) {
                return Self::Linear;
            }
            let encoding = gl.get_framebuffer_attachment_parameter_i32(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING,
            );
            if encoding == gl_enum(glow::SRGB) {
                Self::Srgb
            } else {
                Self::Linear
            }
        }
    }
}

/// Bindings a frame changes, restored afterwards so the caller's state survives.
struct SavedState {
    draw_framebuffer: Option<glow::Framebuffer>,
    read_framebuffer: Option<glow::Framebuffer>,
    viewport: [i32; 4],
}

impl SavedState {
    /// # Safety
    ///
    /// A context must be current.
    unsafe fn read(gl: &glow::Context) -> Self {
        let mut viewport = [0; 4];
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            Self {
                draw_framebuffer: gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING),
                read_framebuffer: gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING),
                viewport,
            }
        }
    }
}

impl SavedState {
    /// # Safety
    ///
    /// The context the state was read from must be current.
    unsafe fn restore(&self, gl: &glow::Context) {
        let [x, y, width, height] = self.viewport;
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.use_program(None);
            gl.bind_vertex_array(None);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_RECTANGLE, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_RECTANGLE, None);
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, BINDING_GLOBALS, None);
            gl.bind_buffer_base(glow::SHADER_STORAGE_BUFFER, BINDING_BACKGROUNDS, None);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, self.draw_framebuffer);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, self.read_framebuffer);
            gl.viewport(x, y, width, height);
        }
    }
}

/// The first error the driver recorded, draining the queue.
///
/// # Safety
///
/// A context must be current.
unsafe fn first_gl_error(gl: &glow::Context) -> Result<(), CellRendererError> {
    let mut first = None;
    for _ in 0..GL_ERRORS_MAX {
        // SAFETY: guaranteed by the caller.
        let code = unsafe { gl.get_error() };
        if code == glow::NO_ERROR {
            break;
        }
        first.get_or_insert(code);
    }
    match first {
        None => Ok(()),
        Some(code) => Err(CellRendererError::Driver { code }),
    }
}

/// The uniform block for a frame: Ghostty's `updateScreenSizeUniforms` plus the cells' grid,
/// cursor, and surface color.
fn globals(frame: &CellFrame<'_>, linear: bool) -> Globals {
    let SurfaceGeometry {
        width,
        height,
        padding,
    } = frame.surface;
    let [cell_width, cell_height] = frame.display_cell();
    let [columns, rows] = frame.cells.grid_size();
    let terminal_width = width.saturating_sub(padding.left.saturating_add(padding.right));
    let terminal_height = height.saturating_sub(padding.top.saturating_add(padding.bottom));
    let blank = |surface: u32, cells: u16, cell: u32, before: u32, after: u32| {
        let padded = u32::from(cells)
            .saturating_mul(cell)
            .saturating_add(before)
            .saturating_add(after);
        surface.saturating_sub(padded)
    };
    let blank_right = blank(width, columns, cell_width, padding.left, padding.right);
    let blank_bottom = blank(height, rows, cell_height, padding.top, padding.bottom);
    let cursor = frame.cells.cursor();
    let mut flags = 0;
    if cursor.wide {
        flags |= FLAG_CURSOR_WIDE;
    }
    if linear {
        flags |= FLAG_USE_LINEAR_BLENDING;
    }
    if frame.settings.alpha_blending == crate::cells::AlphaBlending::LinearCorrected {
        flags |= FLAG_USE_LINEAR_CORRECTION;
    }
    Globals {
        projection_matrix: orthographic(
            -pixels(padding.left),
            pixels(terminal_width.saturating_add(padding.right)),
            pixels(terminal_height.saturating_add(padding.bottom)),
            -pixels(padding.top),
        ),
        screen_size: [pixels(width), pixels(height)],
        cell_size: [pixels(cell_width), pixels(cell_height)],
        grid_size: [columns, rows],
        padding_0: [0; 3],
        grid_padding: [
            pixels(padding.top),
            pixels(blank_right.saturating_add(padding.right)),
            pixels(blank_bottom.saturating_add(padding.bottom)),
            pixels(padding.left),
        ],
        padding_extend: frame.cells.padding_extend().bits(),
        min_contrast: frame.settings.minimum_contrast,
        cursor_position: cursor.position,
        cursor_color: cursor.color,
        background_color: frame.cells.background(),
        flags,
        glyph_scale: frame.glyph_scale(),
    }
}

/// Ghostty's `ortho2d`, column by column.
fn orthographic(left: f32, right: f32, bottom: f32, top: f32) -> [[f32; 4]; 4] {
    let width = right - left;
    let height = top - bottom;
    [
        [2.0 / width, 0.0, 0.0, 0.0],
        [0.0, 2.0 / height, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [-(right + left) / width, -(top + bottom) / height, 0.0, 1.0],
    ]
}

#[expect(
    clippy::cast_precision_loss,
    reason = "surface lengths are far below 2^24 pixels"
)]
fn pixels(length: u32) -> f32 {
    length as f32
}

fn gl_length(length: u32) -> i32 {
    i32::try_from(length).unwrap_or(i32::MAX)
}

fn gl_size(bytes: usize) -> i32 {
    i32::try_from(bytes).unwrap_or(i32::MAX)
}

fn gl_enum(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}
