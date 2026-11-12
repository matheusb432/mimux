//! The Mimux side of the oracle: an engine frame drawn into pixels without a window.
//!
//! [`render_offscreen`] draws with the passes mimux-gui's terminal surface uses: mimux-gui's
//! [`rebuild_cells`] turns the frame into the renderer's cells, and the renderer's
//! [`CellRenderer`] draws them, then any custom shaders, into an offscreen framebuffer of a
//! [`HeadlessGl`] context on Mesa's surfaceless EGL platform, which needs no display. The structure
//! gate keeps the renderer crate independent of the engine, so this harness composes the two the
//! way mimux-gui does.

use std::ffi::c_void;

use anyhow::{Context as _, Result};
use glow::HasContext as _;
use mimux_gui::terminal_cells::{CursorView, rebuild_cells, terminal_defaults};
use mimux_models::ghostty::config::GhosttyConfig;
use mimux_terminal_engine::{
    EngineOptions, RenderFrame, SelectionShape, SurfaceLayout, TerminalEngine,
};
use mimux_terminal_renderer::{
    cells::{CellBuilder, CellSettings, TerminalCells},
    font::{ContentScale, FontGrid, FontGridConfig, FontGridError},
    opengl::{
        CellFrame, CellRenderer, CellRendererError, GLASS_PANES_MAX, SurfaceGeometry,
        SurfacePadding,
    },
    shadertoy::CustomShader,
    shape::{FontFeature, Shaper},
};
use thiserror::Error;

use crate::{
    appearance::{Appearance, surface_size},
    fixture::Fixture,
    image::RgbaImage,
};

/// `EGL_PLATFORM_SURFACELESS_MESA` from `EGL_MESA_platform_surfaceless`.
const PLATFORM_SURFACELESS_MESA: khronos_egl::Enum = 0x31DD;
const EGL_LIBRARY: &str = "libEGL.so.1";

/// Everything one offscreen frame depends on.
#[derive(Clone, Copy, Debug)]
pub struct OffscreenScene<'a> {
    /// The decoded configuration: fonts, colors, cursor, selection colors, padding, and
    /// background opacity.
    pub config: &'a GhosttyConfig,
    /// The grid, cell size, and padding in physical pixels at [`crate::appearance::DPI`].
    pub layout: SurfaceLayout,
    pub frame: &'a RenderFrame,
    /// Whether the surface draws as focused; the oracle's Ghostty window has focus.
    pub focused: bool,
    /// Translated custom shaders run after the cells, in order.
    pub custom_shaders: &'a [CustomShader],
}

#[derive(Debug, Error)]
pub enum OffscreenRenderError {
    /// No headless OpenGL 4.3 context: libEGL, Mesa's surfaceless platform, or a capable
    /// driver is missing.
    #[error("no headless OpenGL context: {0}")]
    ContextUnavailable(String),
    #[error("the configured font size is invalid: {0}")]
    FontSize(String),
    #[error("loading the configured fonts: {0}")]
    Fonts(#[from] FontGridError),
    #[error(transparent)]
    Renderer(#[from] CellRendererError),
    #[error("reading back the frame: {0:#}")]
    Readback(anyhow::Error),
}

/// Draws `scene` into a premultiplied RGBA image of exactly the surface size, the grid plus
/// padding, with rows from top to bottom.
pub fn render_offscreen(scene: &OffscreenScene<'_>) -> Result<RgbaImage, OffscreenRenderError> {
    let headless = HeadlessGl::new()?;
    let gl = headless.gl();
    let mut grid = FontGrid::new(&font_grid_config(scene.config)?)?;
    let mut builder = CellBuilder::new(
        CellSettings::from_ghostty_config(scene.config),
        Shaper::new(&font_features(scene.config)),
    );
    let mut cells = TerminalCells::new();
    rebuild_cells(
        &mut cells,
        &mut builder,
        &mut grid,
        scene.frame,
        CursorView {
            focused: scene.focused,
            blink_visible: true,
        },
    );

    let (width, height) = surface_size(scene.layout);
    let padding = scene.layout.padding;
    let surface = SurfaceGeometry {
        width,
        height,
        padding: SurfacePadding {
            top: padding.top,
            right: padding.right,
            bottom: padding.bottom,
            left: padding.left,
        },
    };
    let mut renderer = CellRenderer::new(gl)?;
    if let Err(error) = renderer.set_custom_shaders(gl, scene.custom_shaders) {
        renderer.destroy(gl);
        return Err(error.into());
    }
    let target = match OffscreenTarget::new(gl, width, height) {
        Ok(target) => target,
        Err(error) => {
            renderer.destroy(gl);
            return Err(error);
        }
    };
    target.bind(gl);
    let drawn = renderer.draw(
        gl,
        &CellFrame {
            cells: &cells,
            grid: &grid,
            settings: builder.settings(),
            surface,
            glass: None,
            glass_panes: [None; GLASS_PANES_MAX],
        },
    );
    let image = drawn
        .map_err(OffscreenRenderError::from)
        .and_then(|()| target.read(gl).map_err(OffscreenRenderError::Readback));
    target.destroy(gl);
    renderer.destroy(gl);
    image
}

/// The font grid the configuration selects at the oracle's unscaled resolution.
pub fn font_grid_config(config: &GhosttyConfig) -> Result<FontGridConfig, OffscreenRenderError> {
    FontGridConfig::from_ghostty_config(config, ContentScale::UNSCALED)
        .map_err(|error| OffscreenRenderError::FontSize(error.to_string()))
}

/// The configured OpenType features, applied after Ghostty's defaults.
#[must_use]
pub fn font_features(config: &GhosttyConfig) -> Vec<FontFeature> {
    config
        .font_features
        .iter()
        .copied()
        .map(FontFeature::from)
        .collect()
}

/// An OpenGL 4.3 core context with no window or surface, on Mesa's surfaceless EGL platform.
///
/// libEGL is loaded at run time, so a host without it reports
/// [`OffscreenRenderError::ContextUnavailable`] instead of failing to start. The context is
/// current on the creating thread for the value's lifetime.
pub struct HeadlessGl {
    egl: khronos_egl::DynamicInstance<khronos_egl::EGL1_5>,
    display: khronos_egl::Display,
    context: khronos_egl::Context,
    gl: glow::Context,
}

impl HeadlessGl {
    /// Creates the context and makes it current on this thread.
    pub fn new() -> Result<Self, OffscreenRenderError> {
        let unavailable = |what: &str, error: &dyn std::fmt::Display| {
            OffscreenRenderError::ContextUnavailable(format!("{what}: {error}"))
        };
        // SAFETY: libEGL.so.1 is the system's EGL loader, whose entry points match the EGL
        // 1.5 API the instance declares.
        let egl = unsafe {
            khronos_egl::DynamicInstance::<khronos_egl::EGL1_5>::load_required_from_filename(
                EGL_LIBRARY,
            )
        }
        .map_err(|error| unavailable(&format!("loading {EGL_LIBRARY}"), &error))?;
        // SAFETY: the surfaceless platform takes no native display.
        let display = unsafe {
            egl.get_platform_display(
                PLATFORM_SURFACELESS_MESA,
                khronos_egl::DEFAULT_DISPLAY,
                &[khronos_egl::ATTRIB_NONE],
            )
        }
        .map_err(|error| unavailable("opening the surfaceless EGL display", &error))?;
        let created = Self::create_context(&egl, display);
        match created {
            Ok(context) => {
                // SAFETY: the context is current on this thread, and every pointer comes from
                // eglGetProcAddress for that name or is null.
                let gl = unsafe {
                    glow::Context::from_loader_function(|name| {
                        egl.get_proc_address(name)
                            .map_or(std::ptr::null(), |function| function as *const c_void)
                    })
                };
                Ok(Self {
                    egl,
                    display,
                    context,
                    gl,
                })
            }
            Err(error) => {
                let _ = egl.terminate(display);
                Err(error)
            }
        }
    }

    fn create_context(
        egl: &khronos_egl::DynamicInstance<khronos_egl::EGL1_5>,
        display: khronos_egl::Display,
    ) -> Result<khronos_egl::Context, OffscreenRenderError> {
        let unavailable = |what: &str, error: khronos_egl::Error| {
            OffscreenRenderError::ContextUnavailable(format!("{what}: {error}"))
        };
        egl.initialize(display)
            .map_err(|error| unavailable("initializing EGL", error))?;
        egl.bind_api(khronos_egl::OPENGL_API)
            .map_err(|error| unavailable("selecting desktop OpenGL", error))?;
        let config = egl
            .choose_first_config(
                display,
                &[
                    khronos_egl::RENDERABLE_TYPE,
                    khronos_egl::OPENGL_BIT,
                    khronos_egl::SURFACE_TYPE,
                    khronos_egl::PBUFFER_BIT,
                    khronos_egl::NONE,
                ],
            )
            .map_err(|error| unavailable("choosing an EGL configuration", error))?
            .ok_or_else(|| {
                OffscreenRenderError::ContextUnavailable(
                    "no EGL configuration renders desktop OpenGL".to_owned(),
                )
            })?;
        let context = egl
            .create_context(
                display,
                config,
                None,
                &[
                    khronos_egl::CONTEXT_MAJOR_VERSION,
                    4,
                    khronos_egl::CONTEXT_MINOR_VERSION,
                    3,
                    khronos_egl::CONTEXT_OPENGL_PROFILE_MASK,
                    khronos_egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
                    khronos_egl::NONE,
                ],
            )
            .map_err(|error| unavailable("creating an OpenGL 4.3 core context", error))?;
        if let Err(error) = egl.make_current(display, None, None, Some(context)) {
            let _ = egl.destroy_context(display, context);
            return Err(unavailable("making the context current", error));
        }
        Ok(context)
    }

    #[must_use]
    pub fn gl(&self) -> &glow::Context {
        &self.gl
    }
}

impl Drop for HeadlessGl {
    fn drop(&mut self) {
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
        let _ = self.egl.terminate(self.display);
    }
}

/// An RGBA8 framebuffer standing in for a window's drawable.
pub struct OffscreenTarget {
    framebuffer: glow::Framebuffer,
    renderbuffer: glow::Renderbuffer,
    width: u32,
    height: u32,
}

impl OffscreenTarget {
    /// Creates the framebuffer in the current context.
    pub fn new(gl: &glow::Context, width: u32, height: u32) -> Result<Self, OffscreenRenderError> {
        let length = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        // SAFETY: a context is current; the objects are freed on failure or by `destroy`.
        unsafe {
            let renderbuffer = gl
                .create_renderbuffer()
                .map_err(OffscreenRenderError::ContextUnavailable)?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(renderbuffer));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::RGBA8,
                length(width),
                length(height),
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            let framebuffer = match gl.create_framebuffer() {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    gl.delete_renderbuffer(renderbuffer);
                    return Err(OffscreenRenderError::ContextUnavailable(error));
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
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            let target = Self {
                framebuffer,
                renderbuffer,
                width,
                height,
            };
            if status != glow::FRAMEBUFFER_COMPLETE {
                target.destroy(gl);
                return Err(OffscreenRenderError::ContextUnavailable(format!(
                    "the offscreen framebuffer is incomplete (status {status:#x})"
                )));
            }
            Ok(target)
        }
    }

    /// Binds the framebuffer for drawing and reading, as a GL area binds its own.
    pub fn bind(&self, gl: &glow::Context) {
        let length = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        // SAFETY: the framebuffer was created in the current context.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.viewport(0, 0, length(self.width), length(self.height));
        }
    }

    /// Reads the framebuffer into an image with rows from top to bottom.
    ///
    /// The sRGB encoding of a premultiplied linear color can exceed its alpha, which a
    /// premultiplied image cannot hold, so such channels are clamped to the alpha.
    pub fn read(&self, gl: &glow::Context) -> Result<RgbaImage> {
        let row_bytes = usize::try_from(self.width)? * 4;
        let mut pixels = vec![0; row_bytes * usize::try_from(self.height)?];
        let length = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        // SAFETY: the framebuffer was created in the current context and the buffer holds
        // exactly `width × height` RGBA pixels with rows packed to four bytes.
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(
                0,
                0,
                length(self.width),
                length(self.height),
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixels)),
            );
        }
        let mut flipped = Vec::with_capacity(pixels.len());
        for row in pixels.chunks_exact(row_bytes).rev() {
            flipped.extend_from_slice(row);
        }
        for pixel in flipped.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            for channel in &mut pixel[..3] {
                *channel = (*channel).min(alpha);
            }
        }
        RgbaImage::new(self.width, self.height, flipped).context("wrapping the offscreen pixels")
    }

    /// Frees the framebuffer; the context must be current.
    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the objects were created in the current context and are deleted once.
        unsafe {
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_renderbuffer(self.renderbuffer);
        }
    }
}

/// Feeds a fixture's stream to a fresh engine sized like its surface, with the appearance's
/// configured defaults, and returns the frame.
pub fn fixture_frame(fixture: &Fixture, appearance: &Appearance) -> Result<RenderFrame> {
    let mut engine = TerminalEngine::new(EngineOptions {
        layout: appearance.layout,
        scrollback_bytes_max: 0,
    })
    .context("creating the terminal engine")?;
    engine
        .set_defaults(&terminal_defaults(&appearance.config))
        .context("applying the configured terminal defaults")?;
    engine.feed(&fixture.stream);
    if let Some(selection) = fixture.selection {
        engine
            .select_viewport_range(selection.start, selection.end, SelectionShape::Linear)
            .context("selecting the fixture's cells")?;
    }
    let mut frame = RenderFrame::default();
    engine
        .update_frame(&mut frame)
        .context("copying the engine's frame")?;
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use std::{
        num::{NonZeroU16, NonZeroU32},
        sync::Arc,
    };

    use mimux_terminal_engine::{CellPixelSize, GridSize, Padding, Rgb};
    use mimux_terminal_renderer::images::{ImagePixels, TerminalImages};

    use super::*;

    const PADDING: u32 = 2;

    struct Rendered {
        image: RgbaImage,
        frame: RenderFrame,
        cell: (u32, u32),
    }

    impl Rendered {
        fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
            let start = ((y * self.image.width() + x) * 4) as usize;
            let mut pixel = [0; 4];
            pixel.copy_from_slice(&self.image.pixels()[start..start + 4]);
            pixel
        }

        fn cell_center(&self, column: u32, row: u32) -> [u8; 4] {
            let (width, height) = self.cell;
            self.pixel(
                PADDING + column * width + width / 2,
                PADDING + row * height + height / 2,
            )
        }

        fn cell_pixels(&self, column: u32, row: u32) -> Vec<[u8; 4]> {
            let (width, height) = self.cell;
            (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .map(|(x, y)| self.pixel(PADDING + column * width + x, PADDING + row * height + y))
                .collect()
        }
    }

    fn assert_near(pixel: [u8; 4], color: Rgb) {
        let expected = [color.red, color.green, color.blue, u8::MAX];
        let near = pixel
            .iter()
            .zip(expected)
            .all(|(actual, expected)| actual.abs_diff(expected) <= 1);
        assert!(near, "{pixel:?} is not {expected:?}");
    }

    /// Renders `stream` on a 4×2 grid with Ghostty's default configuration and `shaders`, or
    /// `None` when the host has no headless OpenGL.
    fn render(stream: &[u8], shaders: &[&str]) -> Option<Rendered> {
        let custom_shaders: Vec<_> = shaders
            .iter()
            .map(|source| CustomShader::from_source(source.as_bytes()).unwrap())
            .collect();
        let custom_shaders = custom_shaders.as_slice();
        let config = GhosttyConfig::default();
        let grid = FontGrid::new(&font_grid_config(&config).unwrap()).unwrap();
        let metrics = *grid.metrics();
        let layout = SurfaceLayout {
            grid: GridSize::new(NonZeroU16::new(4).unwrap(), NonZeroU16::new(2).unwrap()),
            cell: CellPixelSize::new(
                NonZeroU32::new(metrics.cell_width).unwrap(),
                NonZeroU32::new(metrics.cell_height).unwrap(),
            ),
            padding: Padding {
                top: PADDING,
                right: PADDING,
                bottom: PADDING,
                left: PADDING,
            },
        };
        let mut engine = TerminalEngine::new(EngineOptions {
            layout,
            scrollback_bytes_max: 0,
        })
        .unwrap();
        engine.set_defaults(&terminal_defaults(&config)).unwrap();
        engine.feed(stream);
        let mut frame = RenderFrame::default();
        engine.update_frame(&mut frame).unwrap();
        let scene = OffscreenScene {
            config: &config,
            layout,
            frame: &frame,
            focused: true,
            custom_shaders,
        };
        let image = match render_offscreen(&scene) {
            Err(OffscreenRenderError::ContextUnavailable(reason)) => {
                eprintln!("skipping: {reason}");
                return None;
            }
            rendered => rendered.unwrap(),
        };
        Some(Rendered {
            image,
            frame,
            cell: (metrics.cell_width, metrics.cell_height),
        })
    }

    #[test]
    fn draws_backgrounds_text_and_the_cursor_into_the_surface() {
        let Some(rendered) = render(b"\x1b[41m  \x1b[0m\r\nab", &[]) else {
            return;
        };
        let (width, height) = rendered.cell;
        assert_eq!(
            (rendered.image.width(), rendered.image.height()),
            (4 * width + 2 * PADDING, 2 * height + 2 * PADDING)
        );
        let background = rendered.frame.background();
        assert_near(rendered.pixel(0, 0), background);
        assert_near(rendered.cell_center(3, 0), background);
        assert_near(rendered.cell_center(1, 0), rendered.frame.palette()[1]);
        // The glyph covers part of its cell in the foreground color.
        assert!(
            rendered
                .cell_pixels(0, 1)
                .iter()
                .any(|pixel| pixel[0] > 0xc0 && pixel[1] > 0xc0)
        );
        // The focused block cursor after "ab" fills its cell with the foreground color.
        assert_near(rendered.cell_center(2, 1), rendered.frame.foreground());
    }

    /// Paints the left half green and passes the right half through.
    const LEFT_GREEN: &str = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
        vec4 cells = texture(iChannel0, fragCoord / iResolution.xy);\n\
        fragColor = fragCoord.x < iResolution.x / 2.0 ? vec4(0.0, 1.0, 0.0, 1.0) : cells;\n\
    }\n";
    /// Moves the green channel into red.
    const GREEN_TO_RED: &str = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
        fragColor = vec4(texture2D(iChannel0, fragCoord / iResolution.xy).g, 0.0, 0.0, 1.0);\n\
    }\n";
    /// Paints the cursor rectangle blue.
    const CURSOR_BLUE: &str = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
        vec4 cursor = iCurrentCursor;\n\
        bool inside = fragCoord.x >= cursor.x && fragCoord.x < cursor.x + cursor.z\n\
            && fragCoord.y <= cursor.y && fragCoord.y > cursor.y - cursor.w;\n\
        vec4 cells = texture(iChannel0, fragCoord / iResolution.xy);\n\
        fragColor = inside ? vec4(0.0, 0.0, 1.0, 1.0) : cells;\n\
    }\n";

    #[test]
    fn custom_shaders_draw_over_the_cells_in_order() {
        let Some(rendered) = render(b"", &[LEFT_GREEN, GREEN_TO_RED]) else {
            return;
        };
        let (width, height) = (rendered.image.width(), rendered.image.height());
        assert_eq!(rendered.pixel(1, height / 2), [255, 0, 0, 255]);
        // The second shader reads the cells' background through the sRGB chain textures.
        let right = rendered.pixel(width - 2, height / 2);
        let background = rendered.frame.background();
        assert!(
            right[0].abs_diff(background.green) <= 1 && right[1..] == [0, 0, 255],
            "{right:?}"
        );
    }

    /// One opaque red pixel in kitty's 24-bit RGB format.
    const RED_RGB: &str = "/wAA";

    /// Places a red pixel stretched over cell (`column`, 0) at `z` without moving the cursor.
    fn red_cell(column: u32, image: u32, z: i32) -> String {
        format!(
            "\x1b[1;{}H\x1b_Ga=T,i={image},f=24,s=1,v=1,c=1,r=1,z={z},C=1,q=2;{RED_RGB}\x1b\\",
            column + 1
        )
    }

    #[test]
    fn kitty_images_draw_in_their_layers() {
        let blue = "\x1b[1;2H\x1b[44m  \x1b[0m";
        let stream = format!(
            "{blue}{}{}{}\x1b[2;1H",
            red_cell(0, 1, 0),
            red_cell(1, 2, -1),
            red_cell(2, 3, i32::MIN / 2 - 1),
        );
        let Some(rendered) = render(stream.as_bytes(), &[]) else {
            return;
        };
        let red = Rgb {
            red: 255,
            green: 0,
            blue: 0,
        };
        // Above the default background, above a cell background, and beneath one.
        assert_near(rendered.cell_center(0, 0), red);
        assert_near(rendered.cell_center(1, 0), red);
        assert_near(rendered.cell_center(2, 0), rendered.frame.palette()[4]);
        assert_near(rendered.cell_center(3, 0), rendered.frame.background());
    }

    #[test]
    fn image_textures_last_while_their_tab_places_them() {
        let headless = match HeadlessGl::new() {
            Err(OffscreenRenderError::ContextUnavailable(reason)) => {
                eprintln!("skipping: {reason}");
                return;
            }
            headless => headless.unwrap(),
        };
        let gl = headless.gl();
        let config = GhosttyConfig::default();
        let grid = FontGrid::new(&font_grid_config(&config).unwrap()).unwrap();
        let builder = CellBuilder::new(
            CellSettings::from_ghostty_config(&config),
            Shaper::new(&font_features(&config)),
        );
        let images = |ids: &[u32]| TerminalImages {
            placements: Vec::new(),
            pixels: ids
                .iter()
                .map(|&id| {
                    (
                        id,
                        ImagePixels {
                            generation: u64::from(id),
                            width: 1,
                            height: 1,
                            rgba: Arc::from([255, 0, 0, 255].as_slice()),
                        },
                    )
                })
                .collect(),
        };
        let mut renderer = CellRenderer::new(gl).unwrap();
        let target = OffscreenTarget::new(gl, 8, 8).unwrap();
        target.bind(gl);
        let draw = |renderer: &mut CellRenderer, cells: &TerminalCells| {
            let surface = SurfaceGeometry {
                width: 8,
                height: 8,
                padding: SurfacePadding::default(),
            };
            renderer
                .draw(
                    gl,
                    &CellFrame {
                        cells,
                        grid: &grid,
                        settings: builder.settings(),
                        surface,
                        glass: None,
                        glass_panes: [None; GLASS_PANES_MAX],
                    },
                )
                .unwrap();
        };
        let (mut first, mut second) = (TerminalCells::new(), TerminalCells::new());
        first.set_images(images(&[1, 2]));
        second.set_images(images(&[1]));
        draw(&mut renderer, &first);
        draw(&mut renderer, &second);
        assert_eq!(renderer.image_texture_count(), 3);

        // A hidden tab keeps its textures; a frame that stops placing an image frees it.
        first.set_images(images(&[2]));
        draw(&mut renderer, &first);
        assert_eq!(renderer.image_texture_count(), 2);

        let open = first.identity();
        renderer.retain_images(gl, |identity| identity == open);
        assert_eq!(renderer.image_texture_count(), 1);
        target.destroy(gl);
        renderer.destroy(gl);
    }

    #[test]
    fn the_cursor_uniform_covers_the_drawn_cursor() {
        let Some(rendered) = render(b"ab\r\ncd", &[CURSOR_BLUE]) else {
            return;
        };
        // The cursor after "cd" sits in the third cell of the second row.
        assert!(
            rendered
                .cell_pixels(2, 1)
                .iter()
                .all(|pixel| *pixel == [0, 0, 255, 255])
        );
        assert_near(rendered.cell_center(3, 1), rendered.frame.background());
        assert_near(rendered.cell_center(2, 0), rendered.frame.background());
    }
}
