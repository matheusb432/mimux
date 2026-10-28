//! The values custom shaders read, ported from Ghostty 1.3.1's `shadertoy.Uniforms` and the
//! `updateCustomShaderUniformsFromState` and `updateCustomShaderUniformsForFrame` steps of
//! `src/renderer/generic.zig` (see `LICENSE-GHOSTTY`).

use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use mimux_models::{ghostty::config::TerminalColor, rgb_color::RgbColor};

use crate::cells::{CellSettings, CursorShape, ScreenColors, ScreenState};

/// The prelude's `Globals` block, byte for byte as Ghostty uploads it.
///
/// The field order follows Ghostty's `Uniforms` struct, which places the selection background
/// before the selection foreground while the prelude declares `iSelectionForegroundColor`
/// first, so in Ghostty 1.3.1 `iSelectionForegroundColor` reads the selection background and
/// `iSelectionBackgroundColor` the foreground. Shaders see the same swap here.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ShadertoyUniforms {
    pub(crate) resolution: [f32; 3],
    pub(crate) time: f32,
    pub(crate) time_delta: f32,
    pub(crate) frame_rate: f32,
    pub(crate) frame: i32,
    padding_0: u32,
    pub(crate) channel_time: [[f32; 4]; 4],
    pub(crate) channel_resolution: [[f32; 4]; 4],
    pub(crate) mouse: [f32; 4],
    pub(crate) date: [f32; 4],
    pub(crate) sample_rate: f32,
    padding_1: [u32; 3],
    pub(crate) current_cursor: [f32; 4],
    pub(crate) previous_cursor: [f32; 4],
    pub(crate) current_cursor_color: [f32; 4],
    pub(crate) previous_cursor_color: [f32; 4],
    pub(crate) current_cursor_style: i32,
    pub(crate) previous_cursor_style: i32,
    pub(crate) cursor_visible: i32,
    pub(crate) cursor_change_time: f32,
    pub(crate) time_focus: f32,
    pub(crate) focus: i32,
    padding_2: [u32; 2],
    pub(crate) palette: [[f32; 4]; 256],
    pub(crate) background_color: [f32; 4],
    pub(crate) foreground_color: [f32; 4],
    pub(crate) cursor_color: [f32; 4],
    pub(crate) cursor_text: [f32; 4],
    pub(crate) selection_background_color: [f32; 4],
    pub(crate) selection_foreground_color: [f32; 4],
}

const _: () = assert!(size_of::<ShadertoyUniforms>() == 4496);

/// Ghostty never measures the frame rate and reports this constant.
const FRAME_RATE: f32 = 60.0;
const NANOSECONDS_PER_SECOND: f32 = 1_000_000_000.0;

/// What the shaders read from the screen, captured by each cell rebuild.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShaderScreen {
    pub(crate) colors: ScreenColors,
    /// The program's or the configuration's cursor color.
    pub(crate) cursor_color: Option<RgbColor>,
    /// Whether the program shows the cursor, whatever the blink phase.
    pub(crate) cursor_visible: bool,
    /// The style the program or the configuration requests, not the hollow unfocused one.
    pub(crate) cursor_shape: CursorShape,
    /// Where the cursor is, so moving it counts as a change of the screen.
    pub(crate) cursor_cell: Option<[u16; 2]>,
}

impl ShaderScreen {
    pub(crate) fn from_screen(screen: &ScreenState<'_>) -> Self {
        Self {
            colors: screen.colors.clone(),
            cursor_color: screen.cursor.color,
            cursor_visible: screen.cursor.visible,
            cursor_shape: screen.cursor.shape,
            cursor_cell: screen
                .cursor
                .position
                .map(|position| [position.column, position.row]),
        }
    }
}

/// The surface a frame covers and its grid, in physical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ShaderSurface {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) cell_width: u32,
    pub(crate) cell_height: u32,
    pub(crate) padding_left: u32,
    pub(crate) padding_top: u32,
}

/// The drawn cursor glyph: its cell, size, bearings, and straight RGBA color.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CursorGlyph {
    pub(crate) grid_position: [u16; 2],
    pub(crate) glyph_size: [u32; 2],
    pub(crate) bearings: [i16; 2],
    pub(crate) color: [u8; 4],
}

/// One renderer's uniform values and the clocks behind them.
#[derive(Debug)]
pub(crate) struct ShaderUniformState {
    uniforms: Box<ShadertoyUniforms>,
    first_frame_at: Option<Instant>,
    last_frame_at: Option<Instant>,
    focused: bool,
    focus_changed: bool,
    /// The screen's foreground, straight, which a cursor standing in for a hidden one takes.
    foreground: [u8; 4],
    /// Whether the screen shows its cursor, which a preview's motion overrides.
    screen_cursor_visible: bool,
}

impl Default for ShaderUniformState {
    fn default() -> Self {
        Self::new()
    }
}

impl ShaderUniformState {
    /// Ghostty's initial values: a focused surface before its first frame.
    pub(crate) fn new() -> Self {
        let mut uniforms = Box::new(ShadertoyUniforms::zeroed());
        uniforms.resolution = [0.0, 0.0, 1.0];
        uniforms.frame_rate = FRAME_RATE;
        uniforms.focus = 1;
        Self {
            uniforms,
            first_frame_at: None,
            last_frame_at: None,
            focused: true,
            focus_changed: false,
            foreground: [u8::MAX; 4],
            screen_cursor_visible: false,
        }
    }

    pub(crate) fn uniforms(&self) -> &ShadertoyUniforms {
        &self.uniforms
    }

    pub(crate) fn foreground(&self) -> [u8; 4] {
        self.foreground
    }

    /// Follows a changed screen, as Ghostty does whenever its terminal state is dirty.
    pub(crate) fn update_from_screen(&mut self, screen: &ShaderScreen, settings: &CellSettings) {
        let uniforms = &mut *self.uniforms;
        for (entry, color) in uniforms.palette.iter_mut().zip(&screen.colors.palette) {
            *entry = opaque(*color);
        }
        uniforms.background_color = opaque(screen.colors.background);
        uniforms.foreground_color = opaque(screen.colors.foreground);
        let [red, green, blue] = screen.colors.foreground.components();
        self.foreground = [red, green, blue, u8::MAX];
        if let Some(color) = screen.cursor_color {
            uniforms.cursor_color = opaque(color);
        }
        // Ghostty reads only direct colors here; a color following the cell leaves the value.
        if let Some(TerminalColor::Rgb(color)) = settings.cursor_text {
            uniforms.cursor_text = opaque(color);
        }
        if let Some(TerminalColor::Rgb(color)) = settings.selection_background {
            uniforms.selection_background_color = opaque(color);
        }
        if let Some(TerminalColor::Rgb(color)) = settings.selection_foreground {
            uniforms.selection_foreground_color = opaque(color);
        }
        self.screen_cursor_visible = screen.cursor_visible;
        uniforms.cursor_visible = i32::from(screen.cursor_visible);
        uniforms.previous_cursor_style = uniforms.current_cursor_style;
        uniforms.current_cursor_style = cursor_style(screen.cursor_shape);
    }

    /// Shows the cursor to shaders while a preview moves it, and the screen's visibility otherwise.
    pub(crate) fn set_cursor_moving(&mut self, moving: bool) {
        self.uniforms.cursor_visible = i32::from(moving || self.screen_cursor_visible);
    }

    /// Records the surface gaining or losing focus; the next frame stamps a gain.
    pub(crate) fn set_focused(&mut self, focused: bool) {
        if self.focused != focused {
            self.focused = focused;
            self.focus_changed = true;
        }
    }

    /// Advances the clocks to `now` and reads the drawn cursor, once per drawn frame.
    #[expect(
        clippy::float_cmp,
        reason = "Ghostty compares the cursor exactly, and equal inputs give equal floats"
    )]
    pub(crate) fn update_for_frame(
        &mut self,
        now: Instant,
        surface: ShaderSurface,
        cursor: Option<CursorGlyph>,
    ) {
        let first_frame_at = *self.first_frame_at.get_or_insert(now);
        let last_frame_at = self.last_frame_at.replace(now).unwrap_or(now);
        let uniforms = &mut *self.uniforms;
        uniforms.time = seconds(now.saturating_duration_since(first_frame_at));
        uniforms.time_delta = seconds(now.saturating_duration_since(last_frame_at));
        uniforms.frame = uniforms.frame.wrapping_add(1);
        let (width, height) = (pixels(surface.width), pixels(surface.height));
        uniforms.resolution = [width, height, 1.0];
        uniforms.channel_resolution[0] = [width, height, 1.0, 0.0];

        if let Some(cursor) = cursor {
            let new_cursor = cursor_rectangle(surface, cursor);
            let color = cursor.color.map(|channel| f32::from(channel) / 255.0);
            if new_cursor != uniforms.current_cursor || color != uniforms.current_cursor_color {
                uniforms.previous_cursor = uniforms.current_cursor;
                uniforms.previous_cursor_color = uniforms.current_cursor_color;
                uniforms.current_cursor = new_cursor;
                uniforms.current_cursor_color = color;
                uniforms.cursor_change_time = uniforms.time;
            }
        }

        uniforms.focus = i32::from(self.focused);
        if self.focus_changed && self.focused {
            uniforms.time_focus = uniforms.time;
            self.focus_changed = false;
        }
    }
}

/// The cursor's left edge, top edge measured up from the surface's bottom, width, and height,
/// as OpenGL's upward `fragCoord` sees it.
fn cursor_rectangle(surface: ShaderSurface, cursor: CursorGlyph) -> [f32; 4] {
    let [column, row] = cursor.grid_position.map(u32::from);
    let mut x = pixels(
        column
            .saturating_mul(surface.cell_width)
            .saturating_add(surface.padding_left),
    );
    let mut y = pixels(
        row.saturating_mul(surface.cell_height)
            .saturating_add(surface.padding_top),
    );
    y = pixels(surface.height) - y;
    x += f32::from(cursor.bearings[0]);
    y -= pixels(surface.cell_height);
    y += f32::from(cursor.bearings[1]);
    [
        x,
        y,
        pixels(cursor.glyph_size[0]),
        pixels(cursor.glyph_size[1]),
    ]
}

/// Ghostty's `CursorStyle` order, which the prelude's `CURSORSTYLE_` constants name.
fn cursor_style(shape: CursorShape) -> i32 {
    match shape {
        CursorShape::Block => 0,
        CursorShape::BlockHollow => 1,
        CursorShape::Bar => 2,
        CursorShape::Underline => 3,
    }
}

fn opaque(color: RgbColor) -> [f32; 4] {
    let [red, green, blue] = color.components().map(|channel| f32::from(channel) / 255.0);
    [red, green, blue, 1.0]
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Ghostty converts the nanosecond count to a float the same way"
)]
fn seconds(duration: Duration) -> f32 {
    duration.as_nanos() as f32 / NANOSECONDS_PER_SECOND
}

#[expect(
    clippy::cast_precision_loss,
    reason = "surface lengths are far below 2^24 pixels"
)]
fn pixels(length: u32) -> f32 {
    length as f32
}
