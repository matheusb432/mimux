#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a missing context or a failed draw must abort the test"
)]

//! Frames between the custom shaders' own frames while the glass moves, on a headless context: a
//! frame that holds the shaders' clock shows their last output under its glass, as a frame drawn
//! at that output's moment shows it, and a frame whose shaders read something new, after new
//! output, a resize, a theme change, or a shader change, runs them again.

use std::time::{Duration, Instant};

use mimux_terminal_engine::{CursorShape, Rgb, TerminalDefaults};
use mimux_terminal_oracle::image::RgbaImage;
use mimux_terminal_renderer::{
    cells::AlphaBlending,
    opengl::{GLASS_PANES_MAX, GlassPane, GlassRect, GlassStrip, ShaderClock},
};

use crate::glass_strip::{
    PANE, PANE_CORNER_RADIUS, QUADRANTS, STRIP_WIDTH, STRIPES, Scene, headless, pane, strip,
};

/// Black and white stripes eight pixels wide that move one stripe every quarter second, over the
/// cells.
const MOVING_STRIPES: &str = "void mainImage(out vec4 color, in vec2 position) {
    vec4 cells = texture(iChannel0, position / iResolution.xy);
    float stripe = step(0.5, fract((position.x + iTime * 32.0) / 16.0));
    color = vec4(mix(vec3(stripe), cells.rgb, 0.25), 1.0);
}";
/// A quarter second, over which [`MOVING_STRIPES`] swaps its black and white.
const QUARTER_SECOND: Duration = Duration::from_millis(250);

/// A theme with `background` and light text.
fn theme(background: Rgb) -> TerminalDefaults {
    TerminalDefaults {
        foreground: Rgb {
            red: 0xf0,
            green: 0xe0,
            blue: 0xc0,
        },
        background,
        cursor_color: None,
        palette: Box::new([None; 256]),
        cursor_shape: CursorShape::Block,
        cursor_blinking: false,
        image_storage_bytes_max: 0,
        clipboard_write_bytes_max: 0,
    }
}

/// The strip and the pane, each at `strength`.
fn fading(strength: f32) -> (Option<GlassStrip>, [Option<GlassPane>; GLASS_PANES_MAX]) {
    let mut panes = [None; GLASS_PANES_MAX];
    panes[0] = Some(pane(PANE, PANE_CORNER_RADIUS, strength));
    (Some(strip(STRIP_WIDTH, strength)), panes)
}

/// The pane alone, at `rect`.
fn pane_at(rect: GlassRect) -> (Option<GlassStrip>, [Option<GlassPane>; GLASS_PANES_MAX]) {
    let mut panes = [None; GLASS_PANES_MAX];
    panes[0] = Some(pane(rect, PANE_CORNER_RADIUS, 1.0));
    (None, panes)
}

/// The pixels of the `width` by `height` surface a frame drew from the bottom-left corner of
/// `image`, row by row from the top.
fn surface_pixels(image: &RgbaImage, width: u32, height: u32) -> Vec<u8> {
    let row_bytes = image.width() as usize * 4;
    image
        .pixels()
        .chunks(row_bytes)
        .skip((image.height() - height) as usize)
        .flat_map(|row| &row[..width as usize * 4])
        .copied()
        .collect()
}

#[test]
fn a_frame_between_shader_frames_shows_their_last_output_under_the_fading_glass() {
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    let Some(mut fading_scene) = Scene::new(gl, &[MOVING_STRIPES], AlphaBlending::default()) else {
        return;
    };
    let mut drawn_anew = Scene::new(gl, &[MOVING_STRIPES], AlphaBlending::default()).unwrap();
    let start = Instant::now();

    fading_scene.draw_at(fading(1.0), ShaderClock::Advance, start);
    let between = fading_scene.draw_at(fading(0.5), ShaderClock::Hold, start + QUARTER_SECOND);
    let at_last_output = drawn_anew.draw_at(fading(0.5), ShaderClock::Advance, start);
    assert!(
        between == at_last_output,
        "a frame between shader frames differs from one drawn at the shaders' last frame"
    );

    let advanced = fading_scene.draw_at(fading(0.25), ShaderClock::Advance, start + QUARTER_SECOND);
    let held = drawn_anew.draw_at(fading(0.25), ShaderClock::Hold, start + QUARTER_SECOND);
    assert!(
        advanced != held,
        "the shaders' own frame shows the same stripes as their last output"
    );
    assert!(
        drawn_anew.draw_at(fading(0.25), ShaderClock::Advance, start) == held,
        "glass at rest, whose shaders draw straight into the frame, differs from the held copy"
    );
    fading_scene.destroy();
    drawn_anew.destroy();
}

#[test]
fn a_pane_that_moves_between_shader_frames_blurs_their_last_output_where_it_lies_now() {
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    let Some(mut moving_scene) = Scene::new(gl, &[MOVING_STRIPES], AlphaBlending::default()) else {
        return;
    };
    let mut drawn_anew = Scene::new(gl, &[MOVING_STRIPES], AlphaBlending::default()).unwrap();
    let start = Instant::now();
    let moved = GlassRect {
        x: PANE.x + 40,
        y: PANE.y - 30,
        ..PANE
    };

    moving_scene.draw_at(pane_at(PANE), ShaderClock::Advance, start);
    let between = moving_scene.draw_at(pane_at(moved), ShaderClock::Hold, start + QUARTER_SECOND);
    assert!(
        between == drawn_anew.draw_at(pane_at(moved), ShaderClock::Advance, start),
        "a pane moved between shader frames differs from one drawn there at their last frame"
    );
    moving_scene.destroy();
    drawn_anew.destroy();
}

#[test]
fn a_frame_after_new_output_runs_the_shaders_again_under_the_fading_glass() {
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    let Some(mut fading_scene) = Scene::new(gl, &[STRIPES], AlphaBlending::default()) else {
        return;
    };
    let mut drawn_anew = Scene::new(gl, &[STRIPES], AlphaBlending::default()).unwrap();
    let start = Instant::now();
    let output = b"\r\n\x1b[41mnew output\x1b[0m under the glass";

    fading_scene.draw_at(fading(1.0), ShaderClock::Advance, start);
    fading_scene.show_output(output);
    drawn_anew.show_output(output);
    assert!(
        fading_scene.draw_at(fading(0.5), ShaderClock::Hold, start)
            == drawn_anew.draw_at(fading(0.5), ShaderClock::Advance, start),
        "a frame after new output shows the shaders' output from before it"
    );
    fading_scene.destroy();
    drawn_anew.destroy();
}

#[test]
fn a_frame_after_a_theme_change_runs_the_shaders_again_under_the_fading_glass() {
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    let Some(mut fading_scene) = Scene::new(gl, &[STRIPES], AlphaBlending::default()) else {
        return;
    };
    let mut drawn_anew = Scene::new(gl, &[STRIPES], AlphaBlending::default()).unwrap();
    let start = Instant::now();
    let theme = theme(Rgb {
        red: 0x20,
        green: 0x60,
        blue: 0xa0,
    });

    fading_scene.draw_at(fading(1.0), ShaderClock::Advance, start);
    fading_scene.show_theme(&theme);
    drawn_anew.show_theme(&theme);
    assert!(
        fading_scene.draw_at(fading(0.5), ShaderClock::Hold, start)
            == drawn_anew.draw_at(fading(0.5), ShaderClock::Advance, start),
        "a frame after a theme change shows the shaders' output from before it"
    );
    fading_scene.destroy();
    drawn_anew.destroy();
}

#[test]
fn a_frame_after_a_resize_runs_the_shaders_again_under_the_fading_glass() {
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    let Some(mut fading_scene) = Scene::new(gl, &[STRIPES], AlphaBlending::default()) else {
        return;
    };
    let mut drawn_anew = Scene::new(gl, &[STRIPES], AlphaBlending::default()).unwrap();
    let start = Instant::now();
    let mut narrower = fading_scene.surface;
    narrower.width -= 64;
    narrower.height -= 40;

    fading_scene.draw_at(fading(1.0), ShaderClock::Advance, start);
    fading_scene.surface = narrower;
    drawn_anew.surface = narrower;
    let between = fading_scene.draw_at(fading(0.5), ShaderClock::Hold, start);
    let resized = drawn_anew.draw_at(fading(0.5), ShaderClock::Advance, start);
    assert!(
        surface_pixels(&between, narrower.width, narrower.height)
            == surface_pixels(&resized, narrower.width, narrower.height),
        "a frame after a resize shows the shaders' output from before it"
    );
    fading_scene.destroy();
    drawn_anew.destroy();
}

#[test]
fn a_frame_after_a_shader_change_runs_the_new_shaders_under_the_fading_glass() {
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    let Some(mut fading_scene) = Scene::new(gl, &[STRIPES], AlphaBlending::default()) else {
        return;
    };
    let mut drawn_anew = Scene::new(gl, &[QUADRANTS], AlphaBlending::default()).unwrap();
    let start = Instant::now();

    fading_scene.draw_at(fading(1.0), ShaderClock::Advance, start);
    fading_scene.set_shaders(&[QUADRANTS]);
    assert!(
        fading_scene.draw_at(fading(0.5), ShaderClock::Hold, start)
            == drawn_anew.draw_at(fading(0.5), ShaderClock::Advance, start),
        "a frame after a shader change shows the replaced shaders' output"
    );
    fading_scene.destroy();
    drawn_anew.destroy();
}
