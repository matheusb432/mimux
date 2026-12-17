//! The workshop's own process, `mimux-gui shader-workshop`: a GPU context with no window that
//! answers the window's requests on standard input until it closes, one at a time, linking
//! translated shaders into program binaries and drawing pictures of shader files over invented
//! terminal text in the window's configuration.

use std::{
    io::{self, Write as _},
    num::{NonZeroU16, NonZeroU32},
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use mimux_gui::{
    custom_shaders::{TranslatedShaders, read_shader_file},
    headless_gl::{DrmNode, HeadlessGl, HeadlessGlError, OffscreenPixels, OffscreenTarget},
    terminal_cells::{CursorView, rebuild_cells, terminal_defaults},
};
use mimux_models::ghostty::config::GhosttyConfig;
use mimux_terminal_engine::{
    CellPixelSize, EngineOptions, GridSize, Padding, RenderFrame, SurfaceLayout, TerminalEngine,
};
use mimux_terminal_renderer::{
    cells::{CellBuilder, CellSettings, TerminalCells},
    font::{ContentScale, FontGrid, FontGridConfig},
    opengl::{
        CellFrame, CellRenderer, CellRendererError, GLASS_PANES_MAX, ShaderClock, SurfaceGeometry,
        SurfacePadding, link_custom_program_binary,
    },
    shadertoy::{CustomShader, cursor_motion::CursorMotion},
    shape::{FontFeature, Shaper},
};

use super::protocol::{self, Request, Response};
use crate::{invocation::ShaderWorkshopArguments, terminal_config::ConfigSource};

/// The invented terminal a picture shows, in cells.
const PICTURE_COLUMNS: u16 = 64;
const PICTURE_ROWS: u16 = 17;
/// Around the picture's grid, in pixels.
const PICTURE_PADDING_PX: u32 = 8;
/// The moments a picture draws, from the shader's start: the last is the picture, just after the
/// cursor's [motion](CursorMotion) jumps, so cursor and trail shaders show their jump; the frames
/// before it give shaders the cursor they compare with.
const PICTURE_MOMENTS: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(4_500),
    Duration::from_millis(4_820),
    Duration::from_millis(4_950),
];
/// Invented shell output, ending at a prompt where the cursor rests.
const PICTURE_TEXT: &[u8] = b"\x1b[1;32m~/projects/atlas\x1b[0m \x1b[36m(main)\x1b[0m $ ls\r\n\
Cargo.toml  README.md  crates  docs  justfile  src  target\r\n\
\x1b[1;32m~/projects/atlas\x1b[0m \x1b[36m(main)\x1b[0m $ cargo test -q\r\n\
running 42 tests\r\n\
..........................................\r\n\
test result: \x1b[32mok\x1b[0m. 42 passed; 0 failed; finished in 0.31s\r\n\r\n\
\x1b[1;32m~/projects/atlas\x1b[0m \x1b[36m(main)\x1b[0m $ git status";

/// Answers requests until the window closes the workshop's input, with a context on the GPU the
/// arguments name, when they name one; pictures read the window's configuration they name.
pub(crate) fn run(arguments: ShaderWorkshopArguments) -> anyhow::Result<ExitCode> {
    let source = &ConfigSource::from_workshop_arguments(
        arguments.source.appearance,
        arguments.source.config,
    )
    .context("the shader workshop needs --appearance or --config")?;
    let drm_node = arguments
        .drm_node
        .filter(|_| !mimux_gui::gdk_environment::uses_software_rendering())
        .map(DrmNode::from_path);
    let context = open_context(drm_node.as_ref()).map_err(|error| error.to_string());
    let mut output = io::stdout().lock();
    protocol::write_response(
        &mut output,
        &match &context {
            Ok(context) => Response::Ready {
                renderer: renderer_name(context),
            },
            Err(error) => Response::Unavailable(error.clone()),
        },
    )?;
    let mut input = io::stdin().lock();
    let translations = TranslatedShaders::default();
    let mut studio: Option<Studio> = None;
    while let Some(request) = protocol::read_request(&mut input)? {
        let response = match &context {
            Err(error) => Response::Unavailable(error.clone()),
            Ok(context) => answer(context, source, &translations, &mut studio, request),
        };
        protocol::write_response(&mut output, &response)?;
        output.flush()?;
    }
    if let (Ok(context), Some(studio)) = (&context, studio) {
        studio.destroy(context);
    }
    Ok(ExitCode::SUCCESS)
}

/// A context on the GPU of `drm_node`, or on the surfaceless platform's when there is none or
/// it does not open.
fn open_context(drm_node: Option<&DrmNode>) -> Result<HeadlessGl, HeadlessGlError> {
    if let Some(node) = drm_node {
        match HeadlessGl::on_device(node) {
            Ok(context) => return Ok(context),
            Err(error) => eprintln!(
                "the shader workshop links on the default GPU, since {} did not open: {error}",
                node.path().display()
            ),
        }
    }
    HeadlessGl::new()
}

fn renderer_name(context: &HeadlessGl) -> String {
    use glow::HasContext as _;
    // SAFETY: the context is current on this thread.
    unsafe { context.gl().get_parameter_string(glow::RENDERER) }
}

fn answer(
    context: &HeadlessGl,
    source: &ConfigSource,
    translations: &TranslatedShaders,
    studio: &mut Option<Studio>,
    request: Request,
) -> Response {
    let answered = match request {
        Request::Link { glsl } => link_custom_program_binary(context.gl(), &glsl)
            .map(Response::Linked)
            .map_err(failure),
        Request::Picture { path, generation } => {
            draw_picture(context, source, translations, studio, &path, generation)
                .map(Response::Drawn)
        }
    };
    answered.unwrap_or_else(|response| response)
}

fn failure(error: CellRendererError) -> Response {
    match error {
        CellRendererError::CustomShader { log, .. } => Response::Rejected(log),
        other => Response::Failed(other.to_string()),
    }
}

fn draw_picture(
    context: &HeadlessGl,
    source: &ConfigSource,
    translations: &TranslatedShaders,
    studio: &mut Option<Studio>,
    path: &Path,
    generation: u64,
) -> Result<OffscreenPixels, Response> {
    let source_bytes = read_shader_file(path)
        .map_err(|error| Response::Failed(format!("reading the shader: {error}")))?;
    let shader = translations
        .translated(source_bytes)
        .map_err(|error| Response::Rejected(error.to_string()))?;
    if studio
        .as_ref()
        .is_none_or(|studio| studio.generation != generation)
    {
        if let Some(previous) = studio.take() {
            previous.destroy(context);
        }
        let config = source
            .load(ContentScale::UNSCALED)
            .map_err(|error| Response::Failed(format!("loading the configuration: {error}")))?
            .config
            .ghostty;
        *studio = Some(Studio::new(context, &config, generation)?);
    }
    let Some(studio) = studio.as_mut() else {
        return Err(Response::Failed(
            "the picture's renderer did not start".to_owned(),
        ));
    };
    studio.draw(context, &shader)
}

/// The renderer, font, and invented terminal pictures of one configuration draw with.
struct Studio {
    generation: u64,
    renderer: CellRenderer,
    grid: FontGrid,
    builder: CellBuilder,
    cells: TerminalCells,
    target: OffscreenTarget,
    surface: SurfaceGeometry,
}

impl Studio {
    fn new(
        context: &HeadlessGl,
        config: &GhosttyConfig,
        generation: u64,
    ) -> Result<Self, Response> {
        let failed = |error: &dyn std::fmt::Display| Response::Failed(error.to_string());
        let gl = context.gl();
        let mut grid = FontGridConfig::from_ghostty_config(config, ContentScale::UNSCALED)
            .map_err(|error| failed(&error))
            .and_then(|grid_config| FontGrid::new(&grid_config).map_err(|error| failed(&error)))?;
        let features: Vec<FontFeature> = config
            .font_features
            .iter()
            .copied()
            .map(FontFeature::from)
            .collect();
        let mut builder = CellBuilder::new(
            CellSettings::from_ghostty_config(config),
            Shaper::new(&features),
        );
        let frame = picture_frame(config, &grid)?;
        let mut cells = TerminalCells::new();
        rebuild_cells(
            &mut cells,
            &mut builder,
            &mut grid,
            &frame,
            CursorView {
                focused: true,
                blink_visible: true,
            },
        );
        let metrics = grid.metrics();
        let surface = SurfaceGeometry {
            width: metrics.cell_width * u32::from(PICTURE_COLUMNS) + 2 * PICTURE_PADDING_PX,
            height: metrics.cell_height * u32::from(PICTURE_ROWS) + 2 * PICTURE_PADDING_PX,
            padding: SurfacePadding {
                top: PICTURE_PADDING_PX,
                right: PICTURE_PADDING_PX,
                bottom: PICTURE_PADDING_PX,
                left: PICTURE_PADDING_PX,
            },
        };
        let renderer = CellRenderer::new(gl).map_err(|error| failed(&error))?;
        let target = match OffscreenTarget::new(gl, surface.width, surface.height) {
            Ok(target) => target,
            Err(error) => {
                renderer.destroy(gl);
                return Err(failed(&error));
            }
        };
        Ok(Self {
            generation,
            renderer,
            grid,
            builder,
            cells,
            target,
            surface,
        })
    }

    /// Draws `shader` at each of [`PICTURE_MOMENTS`] with the cursor moving, and reads the last.
    fn draw(
        &mut self,
        context: &HeadlessGl,
        shader: &CustomShader,
    ) -> Result<OffscreenPixels, Response> {
        let gl = context.gl();
        self.renderer
            .set_custom_shaders(gl, std::slice::from_ref(shader))
            .map_err(failure)?;
        let start = Instant::now();
        self.renderer
            .set_cursor_motion(Some(CursorMotion::new(start)));
        self.target.bind(gl);
        let frame = CellFrame {
            cells: &self.cells,
            grid: &self.grid,
            settings: self.builder.settings(),
            surface: self.surface,
            glass: None,
            glass_panes: [None; GLASS_PANES_MAX],
            shader_clock: ShaderClock::Advance,
        };
        for moment in PICTURE_MOMENTS {
            self.renderer
                .draw_at(gl, &frame, start + moment)
                .map_err(failure)?;
        }
        self.renderer.set_cursor_motion(None);
        self.target
            .read(gl)
            .map_err(|error| Response::Failed(error.to_string()))
    }

    fn destroy(self, context: &HeadlessGl) {
        let gl = context.gl();
        self.target.destroy(gl);
        self.renderer.destroy(gl);
    }
}

/// The invented terminal's frame, in a grid of [`PICTURE_COLUMNS`] by [`PICTURE_ROWS`] cells of
/// `grid`'s size.
fn picture_frame(config: &GhosttyConfig, grid: &FontGrid) -> Result<RenderFrame, Response> {
    let failed = |error: &dyn std::fmt::Display| Response::Failed(error.to_string());
    let metrics = grid.metrics();
    let (Some(columns), Some(rows), Some(width), Some(height)) = (
        NonZeroU16::new(PICTURE_COLUMNS),
        NonZeroU16::new(PICTURE_ROWS),
        NonZeroU32::new(metrics.cell_width),
        NonZeroU32::new(metrics.cell_height),
    ) else {
        return Err(Response::Failed(
            "the font measures an empty cell".to_owned(),
        ));
    };
    let padding = Padding {
        top: PICTURE_PADDING_PX,
        right: PICTURE_PADDING_PX,
        bottom: PICTURE_PADDING_PX,
        left: PICTURE_PADDING_PX,
    };
    let mut engine = TerminalEngine::new(EngineOptions {
        layout: SurfaceLayout {
            grid: GridSize::new(columns, rows),
            cell: CellPixelSize::new(width, height),
            padding,
        },
        scrollback_bytes_max: 0,
    })
    .map_err(|error| failed(&error))?;
    engine
        .set_defaults(&terminal_defaults(config))
        .map_err(|error| failed(&error))?;
    engine.feed(PICTURE_TEXT);
    let mut frame = RenderFrame::default();
    engine
        .update_frame(&mut frame)
        .map_err(|error| failed(&error))?;
    Ok(frame)
}
