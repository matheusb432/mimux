use std::time::{Duration, Instant};

use mimux_models::{ghostty::config::TerminalColor, rgb_color::RgbColor};

use super::{
    CustomShader, CustomShaderError, GlslangStep, PRELUDE, glslang, spirv_cross, spirv_may_discard,
    uniforms::{
        CursorGlyph, ShaderScreen, ShaderSurface, ShaderUniformState, ShadertoyUniforms,
        TIME_AGE_MAX, TIME_AGE_REBASED, TIME_REBASE_IDLE_AGE_MIN, TIME_REBASE_IDLE_GAP_MIN,
        shader_time_origin,
    },
};
use crate::cells::{CellSettings, CursorShape, ScreenColors};

const PASS_THROUGH: &str = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
    fragColor = texture(iChannel0, fragCoord / iResolution.xy);\n\
}\n";

fn translate(source: &str) -> Result<CustomShader, CustomShaderError> {
    CustomShader::from_source(source.as_bytes())
}
fn reading(expression: &str) -> String {
    format!(
        "void mainImage(out vec4 fragColor, in vec2 fragCoord) {{\n\
             fragColor = vec4(float({expression}));\n\
         }}\n"
    )
}

#[test]
fn a_shadertoy_file_becomes_glsl_430_reading_the_prelude_block_and_channel() {
    let shader = translate(PASS_THROUGH).unwrap();
    let glsl = shader.glsl();
    assert!(glsl.starts_with("#version 430"), "{glsl}");
    assert!(
        glsl.contains("layout(binding = 1, std140) uniform Globals"),
        "{glsl}"
    );
    assert!(
        glsl.contains("layout(binding = 0) uniform sampler2D iChannel0;"),
        "{glsl}"
    );
    assert!(!shader.is_animated());
}

#[test]
fn shaders_that_discard_or_demote_may_leave_pixels_unwritten() {
    let discarding = "bool hidden(vec2 p) { return p.x < 4.0; }\n\
        void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
            if (hidden(fragCoord)) { discard; }\n\
            fragColor = vec4(1.0);\n\
        }\n";
    assert!(translate(discarding).unwrap().may_discard());
    assert!(!translate(PASS_THROUGH).unwrap().may_discard());
    // The prelude precedes a file, so no file can enable demotion's extension; a module that
    // demotes, ends one invocation, or breaks off mid-instruction counts too.
    let header = [0x0723_0203, 0x0001_0500, 0, 8, 0];
    let module = |instructions: &[u32]| [header.as_slice(), instructions].concat();
    let op = |opcode: u32| (1 << 16) | opcode;
    let nop = op(0);
    assert!(spirv_may_discard(&module(&[nop, op(5380)])));
    assert!(spirv_may_discard(&module(&[op(4416)])));
    assert!(spirv_may_discard(&module(&[(3 << 16) | 1, 0])));
    assert!(spirv_may_discard(&module(&[0])));
    assert!(!spirv_may_discard(&module(&[nop, (2 << 16) | 1, 0])));
}

#[test]
fn shaders_reading_the_frame_clock_animate() {
    for expression in ["iTime", "iTimeDelta", "iFrame"] {
        assert!(
            translate(&reading(expression)).unwrap().is_animated(),
            "{expression}"
        );
    }
    for expression in [
        "iFrameRate",
        "iDate.x",
        "iMouse.x",
        "iTimeCursorChange",
        "iTimeFocus",
        "iCurrentCursor.x",
        "iPalette[3].r",
    ] {
        assert!(
            !translate(&reading(expression)).unwrap().is_animated(),
            "{expression}"
        );
    }
}

#[test]
fn a_clock_read_only_by_a_helper_still_animates() {
    let shader = translate(
        "float wave() { return sin(iTime); }\n\
         void mainImage(out vec4 fragColor, in vec2 fragCoord) { fragColor = vec4(wave()); }\n",
    )
    .unwrap();
    assert!(shader.is_animated());
}

#[test]
fn glslang_reports_what_it_rejected() {
    let missing_main_image = translate("vec2 curve(vec2 uv) { return uv * 2.0; }\n").unwrap_err();
    assert!(
        matches!(
            &missing_main_image,
            CustomShaderError::Glslang { step: GlslangStep::Link, log } if log.contains("mainImage")
        ),
        "{missing_main_image:?}"
    );
    let undefined =
        translate("void mainImage(out vec4 c, in vec2 p) { c = vec4(undefined_name); }\n")
            .unwrap_err();
    assert!(
        matches!(
            &undefined,
            CustomShaderError::Glslang { step: GlslangStep::Parse, log } if log.contains("undefined_name")
        ),
        "{undefined:?}"
    );
}

#[test]
fn stray_bytes_and_nul_are_errors_rather_than_panics() {
    let stray = b"void mainImage(out vec4 c, in vec2 p) { float \xc3 = 1.0; c = vec4(1.0); }\n";
    assert!(matches!(
        CustomShader::from_source(stray),
        Err(CustomShaderError::Glslang { .. })
    ));
    assert!(matches!(
        CustomShader::from_source(b"void mainImage(out vec4 c, in vec2 p) {}\0"),
        Err(CustomShaderError::Nul)
    ));
    // Bytes that are not UTF-8 compile inside comments, as in Ghostty.
    let comment = [b"// \xff\xfe\n".as_slice(), PASS_THROUGH.as_bytes()].concat();
    assert!(CustomShader::from_source(&comment).is_ok());
}

#[test]
fn the_uniform_struct_matches_the_prelude_block_byte_for_byte() {
    let source = std::ffi::CString::new(format!("{PRELUDE}\n\n{PASS_THROUGH}")).unwrap();
    let words = glslang::spirv_from_glsl(&source).unwrap();
    let layout = spirv_cross::globals_layout(&words).unwrap();
    let expected = [
        (
            "iResolution",
            std::mem::offset_of!(ShadertoyUniforms, resolution),
        ),
        ("iTime", std::mem::offset_of!(ShadertoyUniforms, time)),
        (
            "iTimeDelta",
            std::mem::offset_of!(ShadertoyUniforms, time_delta),
        ),
        (
            "iFrameRate",
            std::mem::offset_of!(ShadertoyUniforms, frame_rate),
        ),
        ("iFrame", std::mem::offset_of!(ShadertoyUniforms, frame)),
        (
            "iChannelTime",
            std::mem::offset_of!(ShadertoyUniforms, channel_time),
        ),
        (
            "iChannelResolution",
            std::mem::offset_of!(ShadertoyUniforms, channel_resolution),
        ),
        ("iMouse", std::mem::offset_of!(ShadertoyUniforms, mouse)),
        ("iDate", std::mem::offset_of!(ShadertoyUniforms, date)),
        (
            "iSampleRate",
            std::mem::offset_of!(ShadertoyUniforms, sample_rate),
        ),
        (
            "iCurrentCursor",
            std::mem::offset_of!(ShadertoyUniforms, current_cursor),
        ),
        (
            "iPreviousCursor",
            std::mem::offset_of!(ShadertoyUniforms, previous_cursor),
        ),
        (
            "iCurrentCursorColor",
            std::mem::offset_of!(ShadertoyUniforms, current_cursor_color),
        ),
        (
            "iPreviousCursorColor",
            std::mem::offset_of!(ShadertoyUniforms, previous_cursor_color),
        ),
        (
            "iCurrentCursorStyle",
            std::mem::offset_of!(ShadertoyUniforms, current_cursor_style),
        ),
        (
            "iPreviousCursorStyle",
            std::mem::offset_of!(ShadertoyUniforms, previous_cursor_style),
        ),
        (
            "iCursorVisible",
            std::mem::offset_of!(ShadertoyUniforms, cursor_visible),
        ),
        (
            "iTimeCursorChange",
            std::mem::offset_of!(ShadertoyUniforms, cursor_change_time),
        ),
        (
            "iTimeFocus",
            std::mem::offset_of!(ShadertoyUniforms, time_focus),
        ),
        ("iFocus", std::mem::offset_of!(ShadertoyUniforms, focus)),
        ("iPalette", std::mem::offset_of!(ShadertoyUniforms, palette)),
        (
            "iBackgroundColor",
            std::mem::offset_of!(ShadertoyUniforms, background_color),
        ),
        (
            "iForegroundColor",
            std::mem::offset_of!(ShadertoyUniforms, foreground_color),
        ),
        (
            "iCursorColor",
            std::mem::offset_of!(ShadertoyUniforms, cursor_color),
        ),
        (
            "iCursorText",
            std::mem::offset_of!(ShadertoyUniforms, cursor_text),
        ),
        (
            "iSelectionForegroundColor",
            std::mem::offset_of!(ShadertoyUniforms, selection_foreground_color),
        ),
        (
            "iSelectionBackgroundColor",
            std::mem::offset_of!(ShadertoyUniforms, selection_background_color),
        ),
    ]
    .map(|(name, offset)| (name.to_owned(), u32::try_from(offset).unwrap()));
    assert_eq!(layout, expected);
}

fn surface() -> ShaderSurface {
    ShaderSurface {
        glyph_scale: [1.0; 2],
        width: 400,
        height: 300,
        cell_width: 10,
        cell_height: 20,
        padding_left: 4,
        padding_top: 6,
    }
}

#[test]
fn a_scaled_grid_keeps_the_cursor_inside_its_cell() {
    let mut state = ShaderUniformState::new();
    let scaled = ShaderSurface {
        cell_width: 5,
        cell_height: 10,
        glyph_scale: [0.5; 2],
        ..surface()
    };
    state.update_for_frame(Instant::now(), scaled, Some(block_cursor(2, 1)));
    assert_eq!(state.uniforms().current_cursor, [14.0, 284.0, 5.0, 10.0]);
}

fn block_cursor(column: u16, row: u16) -> CursorGlyph {
    CursorGlyph {
        grid_position: [column, row],
        glyph_size: [10, 20],
        bearings: [0, 20],
        color: [255, 128, 0, 255],
    }
}

#[test]
fn a_fresh_state_holds_ghosttys_initial_values() {
    let state = ShaderUniformState::new();
    let uniforms = state.uniforms();
    assert_eq!(uniforms.resolution, [0.0, 0.0, 1.0]);
    assert_eq!(uniforms.frame_rate, 60.0);
    assert_eq!(uniforms.focus, 1);
    assert_eq!(uniforms.frame, 0);
    assert_eq!(uniforms.current_cursor, [0.0; 4]);
}

#[test]
fn frames_advance_the_clocks_and_size_the_channel() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    state.update_for_frame(start, surface(), None);
    let uniforms = state.uniforms();
    assert_eq!(
        (uniforms.time, uniforms.time_delta, uniforms.frame),
        (0.0, 0.0, 1)
    );
    assert_eq!(uniforms.resolution, [400.0, 300.0, 1.0]);
    assert_eq!(uniforms.channel_resolution[0], [400.0, 300.0, 1.0, 0.0]);
    assert_eq!(uniforms.channel_resolution[1], [0.0; 4]);

    state.update_for_frame(start + Duration::from_millis(1500), surface(), None);
    state.update_for_frame(start + Duration::from_millis(1750), surface(), None);
    let uniforms = state.uniforms();
    assert_eq!(uniforms.time, 1.75);
    assert_eq!(uniforms.time_delta, 0.25);
    assert_eq!(uniforms.frame, 3);
}

#[test]
fn the_cursor_rectangle_is_measured_up_from_the_surface_bottom() {
    let mut state = ShaderUniformState::new();
    state.update_for_frame(Instant::now(), surface(), Some(block_cursor(2, 1)));
    // Left edge 2 × 10 + 4; top edge 300 − (1 × 20 + 6) − 20 + 20 above the bottom.
    let uniforms = state.uniforms();
    assert_eq!(uniforms.current_cursor, [24.0, 274.0, 10.0, 20.0]);
    assert_eq!(
        uniforms.current_cursor_color,
        [1.0, 128.0 / 255.0, 0.0, 1.0]
    );

    let bar = CursorGlyph {
        glyph_size: [2, 20],
        bearings: [-1, 20],
        ..block_cursor(0, 0)
    };
    state.update_for_frame(Instant::now(), surface(), Some(bar));
    assert_eq!(state.uniforms().current_cursor, [3.0, 294.0, 2.0, 20.0]);
}

#[test]
fn a_trail_ticks_until_the_first_settled_frame_and_restarts_on_motion() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    let duration = Duration::from_millis(500);
    let active = |state: &ShaderUniformState| state.uniforms().cursor_animation_active(duration);
    state.set_cursor_moving(true);
    state.update_for_frame(start, surface(), Some(block_cursor(0, 0)));
    assert!(!active(&state));

    let moved = start + Duration::from_secs(1);
    state.update_for_frame(moved, surface(), Some(block_cursor(1, 0)));
    assert!(active(&state));
    state.set_cursor_moving(false);
    assert!(!active(&state));
    state.set_cursor_moving(true);
    state.update_for_frame(moved + Duration::from_millis(499), surface(), None);
    assert!(active(&state));
    state.update_for_frame(moved + duration, surface(), None);
    assert!(!active(&state));
    state.update_for_frame(
        start + Duration::from_secs(10),
        surface(),
        Some(block_cursor(2, 0)),
    );
    assert!(active(&state));
}

#[test]
fn a_moved_or_recolored_cursor_becomes_the_previous_one_at_the_frame_time() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    state.update_for_frame(start, surface(), Some(block_cursor(0, 0)));
    assert_eq!(state.uniforms().previous_cursor, [0.0; 4]);
    assert_eq!(state.uniforms().cursor_change_time, 0.0);
    let first = state.uniforms().current_cursor;

    state.update_for_frame(
        start + Duration::from_secs(1),
        surface(),
        Some(block_cursor(0, 0)),
    );
    assert_eq!(state.uniforms().previous_cursor, [0.0; 4]);

    state.update_for_frame(
        start + Duration::from_secs(2),
        surface(),
        Some(block_cursor(1, 0)),
    );
    let uniforms = state.uniforms();
    assert_eq!(uniforms.previous_cursor, first);
    assert_eq!(
        uniforms.previous_cursor_color,
        [1.0, 128.0 / 255.0, 0.0, 1.0]
    );
    assert_eq!(uniforms.cursor_change_time, 2.0);

    let recolored = CursorGlyph {
        color: [0, 0, 255, 255],
        ..block_cursor(1, 0)
    };
    state.update_for_frame(start + Duration::from_secs(3), surface(), Some(recolored));
    assert_eq!(state.uniforms().cursor_change_time, 3.0);
    assert_eq!(state.uniforms().previous_cursor_color[2], 0.0);

    // Without a drawn cursor the last one stays.
    state.update_for_frame(start + Duration::from_secs(4), surface(), None);
    assert_eq!(state.uniforms().cursor_change_time, 3.0);
}

#[test]
fn regaining_focus_stamps_the_next_frame_time() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    state.update_for_frame(start, surface(), None);
    state.set_focused(false);
    state.update_for_frame(start + Duration::from_secs(1), surface(), None);
    assert_eq!(
        (state.uniforms().focus, state.uniforms().time_focus),
        (0, 0.0)
    );
    state.set_focused(true);
    state.update_for_frame(start + Duration::from_secs(2), surface(), None);
    assert_eq!(
        (state.uniforms().focus, state.uniforms().time_focus),
        (1, 2.0)
    );
    state.update_for_frame(start + Duration::from_secs(3), surface(), None);
    assert_eq!(state.uniforms().time_focus, 2.0);
}

fn earlier(instant: Instant, by: Duration) -> Instant {
    instant.checked_sub(by).unwrap()
}

fn shorter(duration: Duration, by: Duration) -> Duration {
    duration.checked_sub(by).unwrap()
}

#[test]
fn the_time_origin_stays_below_the_idle_age_whatever_the_pause() {
    let origin = Instant::now();
    let now = origin + shorter(TIME_REBASE_IDLE_AGE_MIN, Duration::from_millis(1));
    assert_eq!(shader_time_origin(origin, origin, now), origin);
    assert_eq!(
        shader_time_origin(origin, earlier(now, Duration::from_millis(1)), now),
        origin
    );
}

#[test]
fn the_time_origin_stays_above_the_idle_age_while_frames_keep_coming() {
    let origin = Instant::now();
    let gap = shorter(TIME_REBASE_IDLE_GAP_MIN, Duration::from_millis(1));
    for age in [
        TIME_REBASE_IDLE_AGE_MIN,
        shorter(TIME_AGE_MAX, Duration::from_millis(1)),
    ] {
        let now = origin + age;
        assert_eq!(
            shader_time_origin(origin, earlier(now, gap), now),
            origin,
            "{age:?}"
        );
    }
}

#[test]
fn the_time_origin_moves_after_a_pause_or_at_the_maximum_age() {
    let origin = Instant::now();
    let now = origin + TIME_REBASE_IDLE_AGE_MIN;
    assert_eq!(
        shader_time_origin(origin, earlier(now, TIME_REBASE_IDLE_GAP_MIN), now),
        earlier(now, TIME_AGE_REBASED)
    );
    let now = origin + TIME_AGE_MAX;
    assert_eq!(
        shader_time_origin(origin, earlier(now, Duration::from_millis(1)), now),
        earlier(now, TIME_AGE_REBASED)
    );
}

#[test]
fn a_frame_after_a_pause_rebases_time_and_keeps_a_recent_cursor_changes_age() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    state.update_for_frame(start, surface(), Some(block_cursor(0, 0)));
    let changed_at = start + shorter(TIME_REBASE_IDLE_AGE_MIN, Duration::from_secs(100));
    state.update_for_frame(changed_at, surface(), Some(block_cursor(1, 0)));
    state.update_for_frame(
        start + TIME_REBASE_IDLE_AGE_MIN + Duration::from_secs(100),
        surface(),
        Some(block_cursor(1, 0)),
    );
    let uniforms = state.uniforms();
    assert_eq!(uniforms.time, TIME_AGE_REBASED.as_secs_f32());
    assert_eq!(uniforms.time - uniforms.cursor_change_time, 200.0);
}

#[test]
fn a_rebase_reads_a_cursor_change_before_the_origin_as_zero() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    state.update_for_frame(start, surface(), Some(block_cursor(0, 0)));
    state.update_for_frame(
        start + Duration::from_secs(1),
        surface(),
        Some(block_cursor(1, 0)),
    );
    state.update_for_frame(start + TIME_AGE_MAX, surface(), Some(block_cursor(1, 0)));
    let uniforms = state.uniforms();
    assert_eq!(uniforms.cursor_change_time, 0.0);
    assert!(uniforms.time >= TIME_AGE_REBASED.as_secs_f32());
}

#[test]
fn a_rebase_measures_focus_gains_from_the_new_origin() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    state.update_for_frame(start, surface(), None);
    state.set_focused(false);
    state.update_for_frame(start + Duration::from_secs(1), surface(), None);
    state.set_focused(true);
    state.update_for_frame(start + Duration::from_secs(2), surface(), None);
    let regained_at = start + TIME_REBASE_IDLE_AGE_MIN;
    state.set_focused(false);
    state.update_for_frame(
        earlier(regained_at, Duration::from_secs(1)),
        surface(),
        None,
    );
    state.set_focused(true);
    state.update_for_frame(regained_at, surface(), None);

    state.update_for_frame(regained_at + Duration::from_secs(10), surface(), None);
    let uniforms = state.uniforms();
    assert_eq!(uniforms.time, TIME_AGE_REBASED.as_secs_f32());
    assert_eq!(uniforms.time - uniforms.time_focus, 10.0);

    state.update_for_frame(regained_at + TIME_AGE_MAX, surface(), None);
    assert_eq!(state.uniforms().time_focus, 0.0);
}

#[test]
fn frames_drawn_without_a_pause_rebase_at_the_maximum_age() {
    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    let step = shorter(TIME_REBASE_IDLE_GAP_MIN, Duration::from_secs(1));
    state.update_for_frame(start, surface(), None);
    let mut now = start;
    let mut previous = 0.0;
    while now + step < start + TIME_AGE_MAX {
        now += step;
        state.update_for_frame(now, surface(), None);
        let time = state.uniforms().time;
        assert!(time > previous, "{time} after {previous}");
        previous = time;
    }
    assert!(previous > TIME_AGE_MAX.as_secs_f32() - 5.0);
    state.update_for_frame(start + TIME_AGE_MAX, surface(), None);
    assert_eq!(state.uniforms().time, TIME_AGE_REBASED.as_secs_f32());
}

#[test]
fn millisecond_frames_after_a_rebase_advance_time_every_frame() {
    let week_seconds: f32 = 604_800.0;
    assert_eq!(week_seconds + 0.001, week_seconds);

    let mut state = ShaderUniformState::new();
    let start = Instant::now();
    state.update_for_frame(start, surface(), None);
    let mut now = start + Duration::from_hours(7 * 24);
    state.update_for_frame(now, surface(), None);
    let mut previous = state.uniforms().time;
    for _ in 0..100 {
        now += Duration::from_millis(1);
        state.update_for_frame(now, surface(), None);
        let time = state.uniforms().time;
        assert!(time > previous, "{time} after {previous}");
        previous = time;
    }
}

fn screen(cursor_shape: CursorShape, cursor_color: Option<RgbColor>) -> ShaderScreen {
    let mut palette = [RgbColor::from_rgb(0, 0, 0); 256];
    palette[1] = RgbColor::from_rgb(255, 0, 0);
    ShaderScreen {
        colors: ScreenColors {
            foreground: RgbColor::from_rgb(255, 255, 255),
            background: RgbColor::from_rgb(0, 0, 51),
            palette,
        },
        cursor_color,
        cursor_visible: true,
        cursor_shape,
        cursor_cell: Some([0, 0]),
    }
}

#[test]
fn screen_changes_set_colors_visibility_and_the_previous_cursor_style() {
    let settings = CellSettings {
        cursor_text: Some(TerminalColor::Rgb(RgbColor::from_rgb(0, 255, 0))),
        selection_background: Some(TerminalColor::Rgb(RgbColor::from_rgb(0, 0, 255))),
        selection_foreground: Some(TerminalColor::CellForeground),
        ..CellSettings::default()
    };
    let mut state = ShaderUniformState::new();
    state.update_from_screen(
        &screen(CursorShape::Bar, Some(RgbColor::from_rgb(255, 255, 0))),
        &settings,
    );
    let uniforms = state.uniforms();
    assert_eq!(uniforms.palette[1], [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(uniforms.background_color, [0.0, 0.0, 0.2, 1.0]);
    assert_eq!(uniforms.foreground_color, [1.0; 4]);
    assert_eq!(uniforms.cursor_color, [1.0, 1.0, 0.0, 1.0]);
    assert_eq!(uniforms.cursor_text, [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(uniforms.selection_background_color, [0.0, 0.0, 1.0, 1.0]);
    // A color that follows the cell is not a direct color, so it stays unset.
    assert_eq!(uniforms.selection_foreground_color, [0.0; 4]);
    assert_eq!(uniforms.cursor_visible, 1);
    assert_eq!(
        (
            uniforms.previous_cursor_style,
            uniforms.current_cursor_style
        ),
        (0, 2)
    );

    // Without a cursor color the previous one stays.
    state.update_from_screen(&screen(CursorShape::Underline, None), &settings);
    let uniforms = state.uniforms();
    assert_eq!(uniforms.cursor_color, [1.0, 1.0, 0.0, 1.0]);
    assert_eq!(
        (
            uniforms.previous_cursor_style,
            uniforms.current_cursor_style
        ),
        (2, 3)
    );
}

#[test]
fn cursor_optimizations_require_a_valid_first_line_and_written_pixels() {
    use super::CursorRegion;
    let shader = |header: &str| translate(&format!("{header}\n{PASS_THROUGH}")).unwrap();
    assert_eq!(
        shader("// mimux: cursor-local-cells 12").cursor_region(),
        Some(CursorRegion::Local { margin_cells: 12 })
    );
    assert_eq!(
        shader("// mimux: cursor-trail-ms 500").cursor_animation_duration(),
        Some(Duration::from_millis(500))
    );
    for invalid in [
        "",
        "// mimux: cursor-local-cells 0",
        "// mimux: cursor-trail-ms -1",
        "// mimux: cursor-trail-ms 1000000000",
        "// other\n// mimux: cursor-local-cells 2",
    ] {
        assert_eq!(shader(invalid).cursor_region(), None);
    }
    let discard = translate(
        "// mimux: cursor-local-cells 2\nvoid mainImage(out vec4 c, in vec2 p) { discard; }",
    )
    .unwrap();
    assert_eq!(discard.cursor_region(), None);
}
