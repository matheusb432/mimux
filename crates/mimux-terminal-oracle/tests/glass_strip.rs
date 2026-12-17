#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a missing context or a failed draw must abort the test"
)]

//! The renderer's grid, glass strip and panes on a headless context. Each pane blurs its own pixels
//! of the custom shaders' picture, and every frame without custom shaders, or without glass, stays
//! as it was, so the terminal oracle's frames do not change.

use std::{
    num::{NonZeroU16, NonZeroU32},
    ops::Range,
    time::Instant,
};

use glow::HasContext as _;
use mimux_gui::{
    headless_gl::{HeadlessGl, HeadlessGlError, OffscreenTarget},
    terminal_cells::{CursorView, rebuild_cells},
};
use mimux_terminal_engine::{
    CellPixelSize, EngineOptions, GridSize, Padding, RenderFrame, SurfaceLayout, TerminalDefaults,
    TerminalEngine,
};
use mimux_terminal_oracle::{image::RgbaImage, offscreen::read_image};
use mimux_terminal_renderer::{
    cells::{AlphaBlending, CellBuilder, CellSettings, TerminalCells},
    font::{FontGrid, FontGridConfig, FontSize},
    opengl::{
        CellFrame, CellRenderer, GLASS_PANES_MAX, GlassFilter, GlassPane, GlassRect, GlassStrip,
        ShaderClock, SurfaceGeometry, SurfacePadding,
    },
    shadertoy::CustomShader,
    shape::Shaper,
};

const FAMILY: &str = "DejaVu Sans Mono";
const COLUMNS: u16 = 60;
const ROWS: u16 = 16;
/// The grid starts past the strip, as mimux-gui insets it beside a column.
const PADDING_LEFT: u32 = 160;
const PADDING: u32 = 4;
pub(super) const STRIP_WIDTH: u32 = 120;
/// Black and white stripes eight pixels wide over the whole surface, which the strip's blur
/// turns into an even gray.
pub(super) const STRIPES: &str = "void mainImage(out vec4 color, in vec2 position) {
    vec4 cells = texture(iChannel0, position / iResolution.xy);
    float stripe = step(0.5, fract(position.x / 16.0));
    color = vec4(mix(vec3(stripe), cells.rgb, 0.25), 1.0);
}";
/// Red over the surface's right half and green over its top half, whose blurred edges stay where
/// the sharp ones lie.
pub(super) const QUADRANTS: &str = "void mainImage(out vec4 color, in vec2 position) {
    color = vec4(step(iResolution.xy / 2.0, position), 0.0, 1.0);
}";
/// The pane tests' pane, below the text, where the picture is only the stripes.
pub(super) const PANE: GlassRect = GlassRect {
    x: 200,
    y: 120,
    width: 240,
    height: 120,
};
pub(super) const PANE_CORNER_RADIUS: u32 = 24;
const VIEW: CursorView = CursorView {
    focused: true,
    blink_visible: true,
};

/// A headless renderer drawing one generated screen.
pub(super) struct Scene<'gl> {
    gl: &'gl glow::Context,
    renderer: CellRenderer,
    target: OffscreenTarget,
    grid: FontGrid,
    builder: CellBuilder,
    cells: TerminalCells,
    pub(super) surface: SurfaceGeometry,
}

impl<'gl> Scene<'gl> {
    pub(super) fn new(
        gl: &'gl glow::Context,
        shaders: &[&str],
        blending: AlphaBlending,
    ) -> Option<Self> {
        let mut config = FontGridConfig::new(FontSize::new(12.0, 96, 96).expect("valid size"));
        config.regular.families = vec![FAMILY.to_owned()];
        let mut grid = match FontGrid::new(&config) {
            Ok(grid) => grid,
            Err(error) => {
                eprintln!("skipping: {FAMILY} did not load: {error}");
                return None;
            }
        };
        let metrics = grid.metrics();
        let surface = SurfaceGeometry {
            width: u32::from(COLUMNS) * metrics.cell_width + PADDING_LEFT + PADDING,
            height: u32::from(ROWS) * metrics.cell_height + 2 * PADDING,
            padding: SurfacePadding {
                top: PADDING,
                right: PADDING,
                bottom: PADDING,
                left: PADDING_LEFT,
            },
        };
        let mut renderer = CellRenderer::new(gl).expect("the shaders compile");
        let shaders: Vec<CustomShader> = shaders
            .iter()
            .map(|source| CustomShader::from_source(source.as_bytes()).expect("shader translates"))
            .collect();
        renderer
            .set_custom_shaders(gl, &shaders)
            .expect("the driver accepts the shaders");
        let target = OffscreenTarget::new(gl, surface.width, surface.height).unwrap();
        target.bind(gl);
        let mut builder = CellBuilder::new(
            CellSettings {
                alpha_blending: blending,
                ..CellSettings::default()
            },
            Shaper::new(&[]),
        );
        let mut cells = TerminalCells::new();
        let frame = generated_frame(&grid, b"", None);
        rebuild_cells(&mut cells, &mut builder, &mut grid, &frame, VIEW);
        Some(Self {
            gl,
            renderer,
            target,
            grid,
            builder,
            cells,
            surface,
        })
    }

    fn draw(&mut self, strip: Option<GlassStrip>) -> RgbaImage {
        self.draw_glass(strip, None)
    }

    fn draw_glass(&mut self, strip: Option<GlassStrip>, pane: Option<GlassPane>) -> RgbaImage {
        let mut panes = [None; GLASS_PANES_MAX];
        panes[0] = pane;
        self.draw_panes(strip, &panes)
    }

    fn draw_panes(
        &mut self,
        strip: Option<GlassStrip>,
        panes: &[Option<GlassPane>; GLASS_PANES_MAX],
    ) -> RgbaImage {
        self.render(strip, panes);
        read_image(&self.target, self.gl).expect("the frame reads back")
    }

    /// Draws `strip` and `panes` into this scene's target with the custom shaders' clock at `now`
    /// and `clock`, and reads the frame back.
    pub(super) fn draw_at(
        &mut self,
        (strip, panes): (Option<GlassStrip>, [Option<GlassPane>; GLASS_PANES_MAX]),
        clock: ShaderClock,
        now: Instant,
    ) -> RgbaImage {
        self.target.bind(self.gl);
        self.renderer
            .draw_at(
                self.gl,
                &CellFrame {
                    cells: &self.cells,
                    grid: &self.grid,
                    settings: self.builder.settings(),
                    surface: self.surface,
                    glass: strip,
                    glass_panes: panes,
                    shader_clock: clock,
                },
                now,
            )
            .expect("the frame draws");
        read_image(&self.target, self.gl).expect("the frame reads back")
    }

    /// Shows the generated screen followed by `more`, as after the program wrote it.
    pub(super) fn show_output(&mut self, more: &[u8]) {
        self.show(&generated_frame(&self.grid, more, None));
    }

    /// Shows the generated screen in the colors `defaults` give it, as after a theme change.
    pub(super) fn show_theme(&mut self, defaults: &TerminalDefaults) {
        self.show(&generated_frame(&self.grid, b"", Some(defaults)));
    }

    fn show(&mut self, frame: &RenderFrame) {
        rebuild_cells(
            &mut self.cells,
            &mut self.builder,
            &mut self.grid,
            frame,
            VIEW,
        );
    }

    /// Runs `shaders` from the next frame on.
    pub(super) fn set_shaders(&mut self, shaders: &[&str]) {
        let shaders: Vec<CustomShader> = shaders
            .iter()
            .map(|source| CustomShader::from_source(source.as_bytes()).expect("shader translates"))
            .collect();
        self.renderer
            .set_custom_shaders(self.gl, &shaders)
            .expect("the driver accepts the shaders");
    }

    /// Draws into the framebuffer bound for drawing.
    pub(super) fn render(
        &mut self,
        strip: Option<GlassStrip>,
        panes: &[Option<GlassPane>; GLASS_PANES_MAX],
    ) {
        self.renderer
            .draw(
                self.gl,
                &CellFrame {
                    cells: &self.cells,
                    grid: &self.grid,
                    settings: self.builder.settings(),
                    surface: self.surface,
                    glass: strip,
                    glass_panes: *panes,
                    shader_clock: ShaderClock::Advance,
                },
            )
            .expect("the frame draws");
    }

    pub(super) fn destroy(self) {
        self.target.destroy(self.gl);
        self.renderer.destroy(self.gl);
    }
}

/// The generated screen, followed by `more`, in the colors `defaults` give it or the built-in
/// ones.
fn generated_frame(
    grid: &FontGrid,
    more: &[u8],
    defaults: Option<&TerminalDefaults>,
) -> RenderFrame {
    let metrics = grid.metrics();
    let mut engine = TerminalEngine::new(EngineOptions {
        layout: SurfaceLayout {
            grid: GridSize::new(
                NonZeroU16::new(COLUMNS).unwrap(),
                NonZeroU16::new(ROWS).unwrap(),
            ),
            cell: CellPixelSize::new(
                NonZeroU32::new(metrics.cell_width).unwrap(),
                NonZeroU32::new(metrics.cell_height).unwrap(),
            ),
            padding: Padding {
                top: PADDING,
                right: PADDING,
                bottom: PADDING,
                left: PADDING_LEFT,
            },
        },
        scrollback_bytes_max: 0,
    })
    .unwrap();
    if let Some(defaults) = defaults {
        engine.set_defaults(defaults).unwrap();
    }
    engine.feed(b"\x1b[32mglass\x1b[0m strip over a generated screen\r\n\x1b[44m  \x1b[0m blue");
    engine.feed(more);
    let mut frame = RenderFrame::default();
    engine.update_frame(&mut frame).unwrap();
    frame
}

/// A blur that reaches 36 pixels.
fn filter() -> GlassFilter {
    GlassFilter::new(12.0, 4, 1.0, 1.0)
}

pub(super) fn strip(width: u32, strength: f32) -> GlassStrip {
    GlassStrip::new(width, filter(), strength)
}

pub(super) fn pane(rect: GlassRect, corner_radius: u32, strength: f32) -> GlassPane {
    GlassPane::new(rect, corner_radius, filter(), strength)
}

/// The headless context, or `None` with a message on a host without EGL.
pub(super) fn headless() -> Option<HeadlessGl> {
    match HeadlessGl::new() {
        Err(HeadlessGlError::ContextUnavailable(reason)) => {
            eprintln!("skipping: {reason}");
            None
        }
        headless => Some(headless.unwrap()),
    }
}

/// The pixels of columns `columns` in every row.
fn columns(image: &RgbaImage, columns: Range<u32>) -> Vec<u8> {
    let row_bytes = image.width() as usize * 4;
    image
        .pixels()
        .chunks(row_bytes)
        .flat_map(|row| &row[columns.start as usize * 4..columns.end as usize * 4])
        .copied()
        .collect()
}

/// The pixels of rows `rows`, counted from the top.
fn rows(image: &RgbaImage, rows: Range<u32>) -> &[u8] {
    let row_bytes = image.width() as usize * 4;
    &image.pixels()[rows.start as usize * row_bytes..rows.end as usize * row_bytes]
}

/// The pixel `x` columns from the left and `y` rows from the top.
fn pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let start = (y as usize * image.width() as usize + x as usize) * 4;
    image.pixels()[start..start + 4].try_into().unwrap()
}

fn contains(rect: GlassRect, x: u32, y: u32) -> bool {
    (rect.x..rect.x + rect.width).contains(&x) && (rect.y..rect.y + rect.height).contains(&y)
}

/// Every pixel at a column `x` and a row `y` for which `keep(x, y)` holds, in order.
fn pixels_where(image: &RgbaImage, keep: impl Fn(u32, u32) -> bool) -> Vec<[u8; 4]> {
    let width = image.width();
    image
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(0_u32..)
        .filter(|(_, index)| keep(index % width, index / width))
        .map(|(pixel, _)| *pixel)
        .collect()
}

fn pixels_within(image: &RgbaImage, rect: GlassRect) -> Vec<[u8; 4]> {
    pixels_where(image, |x, y| contains(rect, x, y))
}

fn pixels_outside(image: &RgbaImage, rects: &[GlassRect]) -> Vec<[u8; 4]> {
    pixels_where(image, |x, y| {
        !rects.iter().any(|&rect| contains(rect, x, y))
    })
}

/// The columns and rows of `rect` at least `margin` pixels from its edges.
fn inside(rect: GlassRect, margin: u32) -> (Range<u32>, Range<u32>) {
    (
        rect.x + margin..rect.x + rect.width - margin,
        rect.y + margin..rect.y + rect.height - margin,
    )
}

/// The pixel in each corner of `rect`.
fn corners(rect: GlassRect) -> [(u32, u32); 4] {
    let (right, bottom) = (rect.x + rect.width - 1, rect.y + rect.height - 1);
    [
        (rect.x, rect.y),
        (right, rect.y),
        (rect.x, bottom),
        (right, bottom),
    ]
}

/// The widest spread of red within each row of `columns`, the largest across rows.
fn red_spread(image: &RgbaImage, columns: Range<u32>) -> u8 {
    red_spread_within(image, columns, 0..image.height())
}

/// The widest spread of red within each of `rows` across `columns`, the largest across them.
fn red_spread_within(image: &RgbaImage, columns: Range<u32>, rows: Range<u32>) -> u8 {
    let row_bytes = image.width() as usize * 4;
    image
        .pixels()
        .chunks(row_bytes)
        .skip(rows.start as usize)
        .take((rows.end - rows.start) as usize)
        .map(|row| {
            let reds = row[columns.start as usize * 4..columns.end as usize * 4]
                .iter()
                .step_by(4);
            reds.clone().max().unwrap() - reds.min().unwrap()
        })
        .max()
        .unwrap()
}

#[test]
fn the_last_cell_of_a_shared_grid_shrinks_its_glyph_and_background_together() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[], AlphaBlending::default()) else {
        return;
    };
    let metrics = scene.grid.metrics();
    let width = metrics.cell_width / 2;
    let height = metrics.cell_height / 2;
    let right = PADDING_LEFT + u32::from(COLUMNS) * width;
    let bottom = PADDING + u32::from(ROWS) * height;
    scene
        .cells
        .set_display_cell(Some([width, height].map(|n| NonZeroU32::new(n).unwrap())));
    scene.show_output(
        format!(
            "\x1b[?25l\x1b[{ROWS};{}H\x1b[48;2;0;0;255m \x1b[0;38;2;255;0;0m█",
            COLUMNS - 1
        )
        .as_bytes(),
    );
    let image = scene.draw(None);
    let middle = bottom - height / 2;
    let blue = pixel(&image, right - width * 2 + 1, middle);
    let red = pixel(&image, right - width + 1, middle);
    let beyond = pixel(&image, right + 1, middle);
    scene.destroy();
    assert!(blue[2] > blue[0]);
    assert!(red[0] > red[2]);
    assert!(beyond[0] < red[0]);
}

#[test]
fn a_strip_without_custom_shaders_leaves_the_frame_unchanged() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[], AlphaBlending::default()) else {
        return;
    };
    let plain = scene.draw(None);
    assert_eq!(scene.draw(Some(strip(STRIP_WIDTH, 1.0))), plain);
    assert_eq!(scene.draw(None), plain);
    scene.destroy();
}

#[test]
fn a_strip_blurs_its_own_pixels_and_no_others() {
    let Some(headless) = headless() else {
        return;
    };
    for blending in [AlphaBlending::Native, AlphaBlending::LinearCorrected] {
        let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], blending) else {
            return;
        };
        let width = scene.surface.width;
        let sharp = scene.draw(None);
        let glass = scene.draw(Some(strip(STRIP_WIDTH, 1.0)));
        assert_eq!(
            columns(&glass, STRIP_WIDTH..width),
            columns(&sharp, STRIP_WIDTH..width),
            "{blending:?}: the strip's blur reached past it"
        );
        let strip_inside = 16..STRIP_WIDTH - 16;
        assert!(red_spread(&sharp, strip_inside.clone()) > 150);
        let blurred = red_spread(&glass, strip_inside);
        assert!(
            blurred < 24,
            "{blending:?}: the strip's stripes still differ by {blurred}"
        );
        assert_eq!(
            scene.draw(None),
            sharp,
            "{blending:?}: a later frame without the strip kept its blur"
        );
        scene.destroy();
    }
}

#[test]
fn a_strip_at_no_strength_leaves_the_frame_unchanged_and_one_beyond_the_surface_covers_it() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], AlphaBlending::default()) else {
        return;
    };
    let width = scene.surface.width;
    let sharp = scene.draw(None);
    assert_eq!(scene.draw(Some(strip(STRIP_WIDTH, 0.0))), sharp);
    let covering = scene.draw(Some(strip(width * 4, 1.0)));
    assert!(red_spread(&covering, 16..width - 16) < 24);
    let strip_inside = 16..STRIP_WIDTH - 16;
    let full = f32::from(red_spread(&sharp, strip_inside.clone()));
    let faded = scene.draw(Some(strip(STRIP_WIDTH, 0.5)));
    let half = f32::from(red_spread(&faded, strip_inside));
    assert!(
        (0.35..0.65).contains(&(half / full)),
        "a half-strength strip's stripes differ by {half} of {full}"
    );
    scene.destroy();
}

#[test]
fn a_pane_without_custom_shaders_leaves_the_frame_unchanged() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[], AlphaBlending::default()) else {
        return;
    };
    let plain = scene.draw(None);
    let pane = pane(PANE, PANE_CORNER_RADIUS, 1.0);
    assert_eq!(scene.draw_glass(None, Some(pane)), plain);
    assert_eq!(
        scene.draw_glass(Some(strip(STRIP_WIDTH, 1.0)), Some(pane)),
        plain
    );
    scene.destroy();
}

#[test]
fn a_pane_blurs_its_own_pixels_and_no_others() {
    let Some(headless) = headless() else {
        return;
    };
    for blending in [AlphaBlending::Native, AlphaBlending::LinearCorrected] {
        let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], blending) else {
            return;
        };
        let sharp = scene.draw(None);
        let glass = scene.draw_glass(None, Some(pane(PANE, PANE_CORNER_RADIUS, 1.0)));
        assert_eq!(
            pixels_outside(&glass, &[PANE]),
            pixels_outside(&sharp, &[PANE]),
            "{blending:?}: the pane's blur reached past it"
        );
        let (columns, rows) = inside(PANE, 16);
        assert!(red_spread_within(&sharp, columns.clone(), rows.clone()) > 150);
        let blurred = red_spread_within(&glass, columns, rows);
        assert!(
            blurred < 24,
            "{blending:?}: the pane's stripes still differ by {blurred}"
        );
        let square = scene.draw_glass(None, Some(pane(PANE, 0, 1.0)));
        for (x, y) in corners(PANE) {
            assert_eq!(
                pixel(&glass, x, y),
                pixel(&sharp, x, y),
                "{blending:?}: the pane blurred its corner pixel ({x}, {y}) beyond its rounding"
            );
            assert_ne!(
                pixel(&square, x, y),
                pixel(&sharp, x, y),
                "{blending:?}: a square pane left its corner pixel ({x}, {y}) sharp"
            );
        }
        assert_eq!(
            scene.draw(None),
            sharp,
            "{blending:?}: a later frame without the pane kept its blur"
        );
        scene.destroy();
    }
}

#[test]
fn a_pane_measures_its_rectangle_from_the_surfaces_top_left_corner() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], AlphaBlending::default()) else {
        return;
    };
    let SurfaceGeometry { width, height, .. } = scene.surface;
    let middle = height / 2;
    let bottom_half = GlassRect {
        x: 0,
        y: middle,
        width,
        height: height - middle,
    };
    let sharp = scene.draw(None);
    let glass = scene.draw_glass(None, Some(pane(bottom_half, 0, 1.0)));
    assert_eq!(
        rows(&glass, 0..middle),
        rows(&sharp, 0..middle),
        "a pane over the bottom half blurred the top half"
    );
    assert_ne!(
        rows(&glass, middle..middle + 1),
        rows(&sharp, middle..middle + 1),
        "a pane over the bottom half left its top row sharp"
    );
    let blurred = red_spread_within(&glass, 16..width - 16, middle..height);
    assert!(
        blurred < 24,
        "the bottom half's stripes still differ by {blurred}"
    );
    scene.destroy();
}

#[test]
fn a_panes_blur_shows_what_lay_beneath_each_of_its_pixels() {
    let Some(headless) = headless() else {
        return;
    };
    for blending in [AlphaBlending::Native, AlphaBlending::LinearCorrected] {
        let Some(mut scene) = Scene::new(headless.gl(), &[QUADRANTS], blending) else {
            return;
        };
        let SurfaceGeometry { width, height, .. } = scene.surface;
        let (center_x, center_y) = (width / 2, height / 2);
        let around_center = GlassRect {
            x: center_x - 120,
            y: center_y - 100,
            width: 240,
            height: 200,
        };
        let glass = scene.draw_glass(None, Some(pane(around_center, 0, 1.0)));
        // Six blur radii from the edges, beyond the blur's reach, the colors stay as they were.
        let far = 72;
        let [red_left, ..] = pixel(&glass, center_x - far, center_y);
        let [red_right, ..] = pixel(&glass, center_x + far, center_y);
        let [_, green_above, ..] = pixel(&glass, center_x, center_y - far);
        let [_, green_below, ..] = pixel(&glass, center_x, center_y + far);
        assert!(
            red_left <= 4 && red_right >= 251 && green_above >= 251 && green_below <= 4,
            "{blending:?}: the blur moved the edges: red {red_left} left and {red_right} right, \
             green {green_above} above and {green_below} below"
        );
        let [red_edge, green_edge, ..] = pixel(&glass, center_x, center_y);
        assert!(
            (32..=224).contains(&red_edge) && (32..=224).contains(&green_edge),
            "{blending:?}: the edges stayed sharp: red {red_edge}, green {green_edge}"
        );
        scene.destroy();
    }
}

#[test]
fn a_pane_at_no_strength_or_covering_nothing_leaves_the_frame_unchanged() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], AlphaBlending::default()) else {
        return;
    };
    let sharp = scene.draw(None);
    let faded = pane(PANE, PANE_CORNER_RADIUS, 0.0);
    assert_eq!(scene.draw_glass(None, Some(faded)), sharp);
    let beyond = GlassRect {
        x: scene.surface.width,
        ..PANE
    };
    assert_eq!(scene.draw_glass(None, Some(pane(beyond, 0, 1.0))), sharp);
    let empty = GlassRect { height: 0, ..PANE };
    assert_eq!(scene.draw_glass(None, Some(pane(empty, 0, 1.0))), sharp);
    scene.destroy();
}

#[test]
fn a_strip_and_a_pane_in_one_frame_each_blur_their_own_area() {
    let Some(headless) = headless() else {
        return;
    };
    for blending in [AlphaBlending::Native, AlphaBlending::LinearCorrected] {
        let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], blending) else {
            return;
        };
        let strip_rect = GlassRect {
            x: 0,
            y: 0,
            width: STRIP_WIDTH,
            height: scene.surface.height,
        };
        let (strip, pane) = (strip(STRIP_WIDTH, 1.0), pane(PANE, PANE_CORNER_RADIUS, 1.0));
        let sharp = scene.draw(None);
        let strip_alone = scene.draw(Some(strip));
        let pane_alone = scene.draw_glass(None, Some(pane));
        let both = scene.draw_glass(Some(strip), Some(pane));
        assert_eq!(
            pixels_within(&both, strip_rect),
            pixels_within(&strip_alone, strip_rect),
            "{blending:?}: the strip blurred otherwise beside a pane"
        );
        assert_eq!(
            pixels_within(&both, PANE),
            pixels_within(&pane_alone, PANE),
            "{blending:?}: the pane blurred otherwise beside a strip"
        );
        assert_eq!(
            pixels_outside(&both, &[strip_rect, PANE]),
            pixels_outside(&sharp, &[strip_rect, PANE]),
            "{blending:?}: the strip and the pane blurred beyond themselves"
        );
        assert_eq!(
            scene.draw_glass(Some(strip), Some(pane)),
            both,
            "{blending:?}: a second frame with both drew otherwise"
        );
        scene.destroy();
    }
}

#[test]
fn panes_in_one_frame_each_blur_their_own_area_from_any_index() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], AlphaBlending::Native) else {
        return;
    };
    let beside = GlassRect {
        x: PANE.x + PANE.width + 40,
        ..PANE
    };
    let (first, last) = (
        pane(PANE, PANE_CORNER_RADIUS, 1.0),
        pane(beside, PANE_CORNER_RADIUS, 1.0),
    );
    let sharp = scene.draw(None);
    let first_alone = scene.draw_glass(None, Some(first));
    let last_alone = scene.draw_glass(None, Some(last));
    let mut panes = [None; GLASS_PANES_MAX];
    panes[0] = Some(first);
    panes[GLASS_PANES_MAX - 1] = Some(last);
    let both = scene.draw_panes(None, &panes);
    assert_eq!(
        pixels_within(&both, PANE),
        pixels_within(&first_alone, PANE),
        "the first pane blurred otherwise beside another"
    );
    assert_eq!(
        pixels_within(&both, beside),
        pixels_within(&last_alone, beside),
        "the last pane blurred otherwise than the same pane first"
    );
    assert_eq!(
        pixels_outside(&both, &[PANE, beside]),
        pixels_outside(&sharp, &[PANE, beside]),
        "the panes blurred beyond themselves"
    );
    assert_eq!(
        scene.draw_panes(None, &panes),
        both,
        "a second frame with both panes drew otherwise"
    );
    scene.destroy();
}

#[test]
fn a_pane_over_the_strip_blurs_the_shaders_picture_rather_than_the_strips_blur() {
    let Some(headless) = headless() else {
        return;
    };
    let Some(mut scene) = Scene::new(headless.gl(), &[STRIPES], AlphaBlending::Native) else {
        return;
    };
    // Halving the brightness tells a blur of the picture from a blur of a blur, which the stripes'
    // even gray would hide.
    let dimming = GlassFilter::new(12.0, 4, 1.0, 0.5);
    // A band across the top, as mimux-gui's top bar lies over its Agents column's strip.
    let band = GlassRect {
        x: 0,
        y: 0,
        width: scene.surface.width,
        height: 48,
    };
    let below_band = GlassRect {
        x: 0,
        y: band.height,
        width: STRIP_WIDTH,
        height: scene.surface.height - band.height,
    };
    let strip = GlassStrip::new(STRIP_WIDTH, dimming, 1.0);
    let band_pane = GlassPane::new(band, 0, dimming, 1.0);
    let strip_alone = scene.draw(Some(strip));
    let band_alone = scene.draw_glass(None, Some(band_pane));
    let both = scene.draw_glass(Some(strip), Some(band_pane));
    assert_eq!(
        pixels_within(&both, band),
        pixels_within(&band_alone, band),
        "the band blurred the strip's blur where they meet"
    );
    assert_eq!(
        pixels_within(&both, below_band),
        pixels_within(&strip_alone, below_band),
        "the strip blurred otherwise below the band"
    );
    scene.destroy();
}

#[test]
fn a_larger_framebuffer_keeps_its_pixels_beyond_the_surface() {
    const MARGIN: u32 = 24;
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    for blending in [AlphaBlending::Native, AlphaBlending::LinearCorrected] {
        let Some(mut scene) = Scene::new(gl, &[STRIPES], blending) else {
            return;
        };
        let strip = Some(strip(STRIP_WIDTH, 1.0));
        let mut panes = [None; GLASS_PANES_MAX];
        panes[0] = Some(pane(PANE, PANE_CORNER_RADIUS, 1.0));
        let fitted = scene.draw_panes(strip, &panes);
        let SurfaceGeometry { width, height, .. } = scene.surface;
        let larger = OffscreenTarget::new(gl, width + MARGIN, height + MARGIN).unwrap();
        larger.bind(gl);
        // SAFETY: the context is current, with `larger` bound.
        unsafe {
            gl.clear_color(0.2, 0.4, 0.6, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        let blank = read_image(&larger, gl).unwrap();
        scene.render(strip, &panes);
        let drawn = read_image(&larger, gl).unwrap();
        // GL counts rows from the bottom, so the surface covers the image's bottom left.
        let in_surface = |x: u32, y: u32| x < width && y >= MARGIN;
        assert_eq!(
            pixels_where(&drawn, |x, y| !in_surface(x, y)),
            pixels_where(&blank, |x, y| !in_surface(x, y)),
            "{blending:?}: the frame drew beyond its surface"
        );
        assert_eq!(
            pixels_where(&drawn, in_surface),
            pixels_where(&fitted, |_, _| true),
            "{blending:?}: the frame differs from one drawn into a framebuffer of its size"
        );
        larger.destroy(gl);
        scene.destroy();
    }
}
