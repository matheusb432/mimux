#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a missing context or a failed draw must abort the measurement"
)]

//! What each class of terminal frame sends the driver, counted at the GL entry points glow calls,
//! and the pixels it leaves, on a headless context with a generated screen and generated shaders.
//!
//! The counting loader wraps the driver's own functions, so the renderer runs unchanged. Set
//! `MIMUX_FRAME_TRAFFIC_REPORT` to a path and run the ignored `report_frame_traffic` to write every
//! frame's counters and pixel digest as JSON, for comparing two checkouts.

use std::{
    ffi::c_void,
    fmt::Write as _,
    num::{NonZeroU16, NonZeroU32},
    sync::atomic::{AtomicUsize, Ordering},
};

use glow::HasContext as _;
use mimux_gui::{
    headless_gl::{HeadlessGl, OffscreenTarget},
    terminal_cells::{CursorView, rebuild_cells},
};
use mimux_terminal_engine::{
    CellPixelSize, EngineOptions, GridSize, Padding, RenderFrame, SelectionShape, SurfaceLayout,
    TerminalEngine, ViewportPosition,
};
use mimux_terminal_renderer::{
    cells::{CellBuilder, CellSettings, Preedit, PreeditCell, TerminalCells},
    font::{FontGrid, FontGridConfig, FontSize},
    opengl::{
        CellFrame, CellRenderer, GLASS_PANES_MAX, ShaderClock, SurfaceGeometry, SurfacePadding,
    },
    shadertoy::CustomShader,
    shape::Shaper,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

const FAMILY: &str = "DejaVu Sans Mono";
const COLUMNS: u16 = 80;
const ROWS: u16 = 24;
const PADDING: u32 = 4;
const EGL_LIBRARY: &str = "libEGL.so.1";
const SHADER_STACK_SIZES: [usize; 4] = [0, 1, 2, 3];
const GLOBALS_BYTES: u64 = 144;
const SHADER_UNIFORMS_BYTES: u64 = 4496;
/// The surface color and the backgrounds; the text draws instanced.
const CELL_PASS_DRAW_ARRAYS: u64 = 2;

/// Each pass reads `iFrame`, so it animates and its output is a pure function of the frame count,
/// which both sides of a comparison share where `iTime` would differ on every run.
const SHADERS: [&str; 3] = [
    "void mainImage(out vec4 color, in vec2 position) {
        vec4 cells = texture(iChannel0, position / iResolution.xy);
        color = vec4(fract(cells.r + float(iFrame) / 251.0), cells.gb, cells.a);
    }",
    "void mainImage(out vec4 color, in vec2 position) {
        vec2 ripple = vec2(sin(position.y / 9.0 + float(iFrame)) * 2.0, 0.0);
        color = texture(iChannel0, (position + ripple) / iResolution.xy);
        color.b = fract(color.b + iCurrentCursor.x / iResolution.x + float(iFocus) / 7.0);
    }",
    "void mainImage(out vec4 color, in vec2 position) {
        vec4 previous = texture(iChannel0, position / iResolution.xy);
        color = vec4(previous.g, previous.b, previous.r, previous.a);
        color.g = fract(color.g + float(iFrame % 17) / 17.0);
    }",
];

/// What one frame sent the driver.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct FrameTraffic {
    /// Each `glBufferSubData`, in bytes, in call order.
    buffer_uploads: Vec<u64>,
    /// Bytes `glBufferData` allocated, which holds no data here.
    buffer_allocated_bytes: u64,
    /// Bytes `glTexSubImage2D` and `glTexImage2D` read from memory.
    texture_upload_bytes: u64,
    texture_allocated_bytes: u64,
    textures_deleted: u64,
    draw_arrays: u64,
    draw_arrays_instanced: u64,
    draw_arrays_instanced_base_instance: u64,
}

impl FrameTraffic {
    fn buffer_upload_bytes(&self) -> u64 {
        self.buffer_uploads.iter().sum()
    }

    /// Buffer bytes other than the two uniform blocks, whose sizes no cell list can have: text
    /// lists hold 32-byte instances and the backgrounds 4-byte cells of the whole grid.
    fn cell_upload_bytes(&self) -> u64 {
        self.buffer_uploads
            .iter()
            .filter(|bytes| ![GLOBALS_BYTES, SHADER_UNIFORMS_BYTES].contains(bytes))
            .sum()
    }

    /// Whether the cell passes ran: each draws at least the surface color, and a shader pass is
    /// one `glDrawArrays`.
    fn base_redraws(&self, shader_passes: usize) -> u64 {
        u64::from(self.draw_arrays > u64::try_from(shader_passes).unwrap())
    }
}

mod counted {
    //! Function pointers glow calls in place of the driver's, which record and forward.
    //!
    //! Each thread counts its own calls: `cargo test` runs the tests on threads of one process,
    //! each with its own context current.

    use std::cell::RefCell;

    use super::{AtomicUsize, FrameTraffic, Ordering, c_void};

    thread_local! {
        static TRAFFIC: RefCell<FrameTraffic> = RefCell::new(FrameTraffic::default());
    }

    static REAL_BUFFER_SUB_DATA: AtomicUsize = AtomicUsize::new(0);
    static REAL_BUFFER_DATA: AtomicUsize = AtomicUsize::new(0);
    static REAL_TEX_SUB_IMAGE: AtomicUsize = AtomicUsize::new(0);
    static REAL_DELETE_TEXTURES: AtomicUsize = AtomicUsize::new(0);
    static REAL_TEX_IMAGE: AtomicUsize = AtomicUsize::new(0);
    static REAL_DRAW_ARRAYS: AtomicUsize = AtomicUsize::new(0);
    static REAL_DRAW_INSTANCED: AtomicUsize = AtomicUsize::new(0);
    static REAL_DRAW_BASE_INSTANCE: AtomicUsize = AtomicUsize::new(0);

    /// Takes what the driver saw on this thread since the last call.
    pub(super) fn take() -> FrameTraffic {
        TRAFFIC.with_borrow_mut(std::mem::take)
    }

    fn record(change: impl FnOnce(&mut FrameTraffic)) {
        TRAFFIC.with_borrow_mut(change);
    }

    /// The pointer glow should call for `name`, given the driver's `real` function.
    pub(super) fn entry_point(name: &str, real: *const c_void) -> *const c_void {
        let (slot, wrapper): (&AtomicUsize, *const c_void) = match name {
            "glBufferSubData" => (&REAL_BUFFER_SUB_DATA, buffer_sub_data as *const c_void),
            "glBufferData" => (&REAL_BUFFER_DATA, buffer_data as *const c_void),
            "glTexSubImage2D" => (&REAL_TEX_SUB_IMAGE, tex_sub_image as *const c_void),
            "glDeleteTextures" => (&REAL_DELETE_TEXTURES, delete_textures as *const c_void),
            "glTexImage2D" => (&REAL_TEX_IMAGE, tex_image as *const c_void),
            "glDrawArrays" => (&REAL_DRAW_ARRAYS, draw_arrays as *const c_void),
            "glDrawArraysInstanced" => (&REAL_DRAW_INSTANCED, draw_instanced as *const c_void),
            "glDrawArraysInstancedBaseInstance" => (
                &REAL_DRAW_BASE_INSTANCE,
                draw_base_instance as *const c_void,
            ),
            _ => return real,
        };
        if real.is_null() {
            return real;
        }
        slot.store(real as usize, Ordering::Relaxed);
        wrapper
    }

    fn bytes(length: isize) -> u64 {
        u64::try_from(length).unwrap_or(0)
    }

    fn pixels_bytes(width: i32, height: i32, format: u32) -> u64 {
        let per_pixel = if format == glow::RED { 1 } else { 4 };
        u64::try_from(i64::from(width) * i64::from(height) * per_pixel).unwrap_or(0)
    }

    /// Calls the function `slot` holds as `$type`.
    macro_rules! real {
        ($slot:ident: $type:ty) => {{
            let address = $slot.load(Ordering::Relaxed);
            // SAFETY: `entry_point` stored the driver's function of this name, whose signature
            // the GL specification fixes, before glow could call this wrapper.
            unsafe { std::mem::transmute::<usize, $type>(address) }
        }};
    }

    unsafe extern "system" fn buffer_sub_data(
        target: u32,
        offset: isize,
        length: isize,
        data: *const c_void,
    ) {
        record(|traffic| traffic.buffer_uploads.push(bytes(length)));
        let real = real!(REAL_BUFFER_SUB_DATA: unsafe extern "system" fn(u32, isize, isize, *const c_void));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe { real(target, offset, length, data) };
    }

    unsafe extern "system" fn buffer_data(
        target: u32,
        length: isize,
        data: *const c_void,
        usage: u32,
    ) {
        record(|traffic| traffic.buffer_allocated_bytes += bytes(length));
        let real =
            real!(REAL_BUFFER_DATA: unsafe extern "system" fn(u32, isize, *const c_void, u32));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe { real(target, length, data, usage) };
    }

    unsafe extern "system" fn tex_sub_image(
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: u32,
        data_type: u32,
        data: *const c_void,
    ) {
        record(|traffic| traffic.texture_upload_bytes += pixels_bytes(width, height, format));
        let real = real!(REAL_TEX_SUB_IMAGE: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe { real(target, level, x, y, width, height, format, data_type, data) };
    }

    unsafe extern "system" fn delete_textures(count: i32, names: *const u32) {
        record(|traffic| traffic.textures_deleted += u64::try_from(count).unwrap_or(0));
        let real = real!(REAL_DELETE_TEXTURES: unsafe extern "system" fn(i32, *const u32));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe { real(count, names) };
    }

    unsafe extern "system" fn tex_image(
        target: u32,
        level: i32,
        internal_format: i32,
        width: i32,
        height: i32,
        border: i32,
        format: u32,
        data_type: u32,
        data: *const c_void,
    ) {
        record(|traffic| traffic.texture_allocated_bytes += pixels_bytes(width, height, format));
        if !data.is_null() {
            record(|traffic| traffic.texture_upload_bytes += pixels_bytes(width, height, format));
        }
        let real = real!(REAL_TEX_IMAGE: unsafe extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe {
            real(
                target,
                level,
                internal_format,
                width,
                height,
                border,
                format,
                data_type,
                data,
            );
        };
    }

    unsafe extern "system" fn draw_arrays(mode: u32, first: i32, count: i32) {
        record(|traffic| traffic.draw_arrays += 1);
        let real = real!(REAL_DRAW_ARRAYS: unsafe extern "system" fn(u32, i32, i32));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe { real(mode, first, count) };
    }

    unsafe extern "system" fn draw_instanced(mode: u32, first: i32, count: i32, instances: i32) {
        record(|traffic| traffic.draw_arrays_instanced += 1);
        let real = real!(REAL_DRAW_INSTANCED: unsafe extern "system" fn(u32, i32, i32, i32));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe { real(mode, first, count, instances) };
    }

    unsafe extern "system" fn draw_base_instance(
        mode: u32,
        first: i32,
        count: i32,
        instances: i32,
        base_instance: u32,
    ) {
        record(|traffic| traffic.draw_arrays_instanced_base_instance += 1);
        let real =
            real!(REAL_DRAW_BASE_INSTANCE: unsafe extern "system" fn(u32, i32, i32, i32, u32));
        // SAFETY: glow passes the arguments the driver expects.
        unsafe { real(mode, first, count, instances, base_instance) };
    }
}

/// A glow context over the current headless one whose uploads and draws are counted.
fn counted_gl() -> glow::Context {
    // SAFETY: libEGL.so.1 is the system's EGL loader, whose entry points match the EGL 1.5 API
    // the instance declares.
    let egl = unsafe {
        khronos_egl::DynamicInstance::<khronos_egl::EGL1_5>::load_required_from_filename(
            EGL_LIBRARY,
        )
    }
    .expect("libEGL loaded for the headless context");
    // SAFETY: the headless context is current on this thread, and every pointer comes from
    // eglGetProcAddress for that name, wrapped by a function of the same signature, or is null.
    unsafe {
        glow::Context::from_loader_function(|name| {
            let real = egl
                .get_proc_address(name)
                .map_or(std::ptr::null(), |function| function as *const c_void);
            counted::entry_point(name, real)
        })
    }
}

/// One frame's result in the report.
struct FrameRecord {
    class: &'static str,
    frame: usize,
    rows_rebuilt: usize,
    traffic: FrameTraffic,
    pixels_sha256: String,
}

/// A headless window with one terminal, and a second one to switch to.
struct Window<'gl> {
    gl: &'gl glow::Context,
    renderer: CellRenderer,
    target: OffscreenTarget,
    surface: SurfaceGeometry,
    grid: FontGrid,
    builder: CellBuilder,
    engine: TerminalEngine,
    frame: RenderFrame,
    cells: TerminalCells,
    other_frame: RenderFrame,
    other_cells: TerminalCells,
    view: CursorView,
    records: Vec<FrameRecord>,
    shaders: Vec<CustomShader>,
    /// Whether every frame's pixels are checked against a new renderer drawing the same cells.
    check_against_new_renderer: bool,
}

fn font_grid() -> Option<FontGrid> {
    let mut config = FontGridConfig::new(FontSize::new(12.0, 96, 96).expect("valid size"));
    config.regular.families = vec![FAMILY.to_owned()];
    match FontGrid::new(&config) {
        Ok(grid) => Some(grid),
        Err(error) => {
            eprintln!("skipping: {FAMILY} did not load: {error}");
            None
        }
    }
}

fn generated_text(salt: usize) -> Vec<u8> {
    let mut text = String::new();
    for row in 0..usize::from(ROWS) {
        if row > 0 {
            text.push_str("\r\n");
        }
        let _ = write!(text, "\x1b[0;3{}m", (row + salt) % 8);
        for column in 0..usize::from(COLUMNS) {
            text.push(char::from(
                b'a' + u8::try_from((row * 3 + column + salt) % 26).unwrap(),
            ));
        }
    }
    // A blinking block, so the blink phase changes what the frame draws.
    text.push_str("\x1b[0m\x1b[1 q\x1b[12;40H");
    text.into_bytes()
}

fn generated_engine(grid: &FontGrid, salt: usize) -> (TerminalEngine, RenderFrame) {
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
                left: PADDING,
            },
        },
        scrollback_bytes_max: 0,
    })
    .unwrap();
    engine.feed(&generated_text(salt));
    let mut frame = RenderFrame::default();
    engine.update_frame(&mut frame).unwrap();
    (engine, frame)
}

impl<'gl> Window<'gl> {
    fn new(gl: &'gl glow::Context, grid: FontGrid, sources: &[&str]) -> Self {
        let mut renderer = CellRenderer::new(gl).expect("the shaders compile");
        let shaders: Vec<CustomShader> = sources
            .iter()
            .map(|source| CustomShader::from_source(source.as_bytes()).expect("shader translates"))
            .collect();
        renderer
            .set_custom_shaders(gl, &shaders)
            .expect("the driver accepts the shaders");
        let (engine, frame) = generated_engine(&grid, 0);
        let (_, other_frame) = generated_engine(&grid, 5);
        let metrics = grid.metrics();
        let surface = SurfaceGeometry {
            width: u32::from(COLUMNS) * metrics.cell_width + 2 * PADDING,
            height: u32::from(ROWS) * metrics.cell_height + 2 * PADDING,
            padding: SurfacePadding {
                top: PADDING,
                right: PADDING,
                bottom: PADDING,
                left: PADDING,
            },
        };
        let target = OffscreenTarget::new(gl, surface.width, surface.height).unwrap();
        target.bind(gl);
        let builder = CellBuilder::new(CellSettings::default(), Shaper::new(&[]));
        Self {
            gl,
            renderer,
            target,
            surface,
            grid,
            builder,
            engine,
            frame,
            cells: TerminalCells::new(),
            other_frame,
            other_cells: TerminalCells::new(),
            view: CursorView {
                focused: true,
                blink_visible: true,
            },
            records: Vec::new(),
            shaders,
            check_against_new_renderer: false,
        }
    }

    /// Rebuilds and draws the shown terminal as mimux-gui's render thread draws it.
    fn draw(&mut self, class: &'static str, frame: usize) {
        self.engine.update_frame(&mut self.frame).unwrap();
        let summary = rebuild_cells(
            &mut self.cells,
            &mut self.builder,
            &mut self.grid,
            &self.frame,
            self.view,
        );
        self.frame.clear_damage();
        self.present(class, frame, summary.rows_rebuilt, false);
    }

    /// Draws the other terminal, as after switching tabs.
    fn draw_other(&mut self, class: &'static str, frame: usize) {
        let summary = rebuild_cells(
            &mut self.other_cells,
            &mut self.builder,
            &mut self.grid,
            &self.other_frame,
            self.view,
        );
        self.other_frame.clear_damage();
        self.present(class, frame, summary.rows_rebuilt, true);
    }

    fn present(&mut self, class: &'static str, frame: usize, rows_rebuilt: usize, other: bool) {
        let cells = if other {
            &self.other_cells
        } else {
            &self.cells
        };
        counted::take();
        self.renderer
            .draw(
                self.gl,
                &CellFrame {
                    cells,
                    grid: &self.grid,
                    settings: self.builder.settings(),
                    surface: self.surface,
                    glass: None,
                    glass_panes: [None; GLASS_PANES_MAX],
                    shader_clock: ShaderClock::Advance,
                },
            )
            .expect("the frame draws");
        // SAFETY: the headless context is current on this thread.
        unsafe { self.gl.finish() };
        let traffic = counted::take();
        let image = self.target.read(self.gl).expect("the frame reads back");
        if self.check_against_new_renderer {
            let mut renderer = CellRenderer::new(self.gl).expect("the shaders compile");
            renderer
                .set_custom_shaders(self.gl, &self.shaders)
                .expect("the driver accepts the shaders");
            renderer
                .draw(
                    self.gl,
                    &CellFrame {
                        cells,
                        grid: &self.grid,
                        settings: self.builder.settings(),
                        surface: self.surface,
                        glass: None,
                        glass_panes: [None; GLASS_PANES_MAX],
                        shader_clock: ShaderClock::Advance,
                    },
                )
                .expect("the frame draws");
            let drawn_anew = self.target.read(self.gl).expect("the frame reads back");
            renderer.destroy(self.gl);
            assert!(
                image.bytes == drawn_anew.bytes,
                "{class} frame {frame} differs from the same cells drawn by a new renderer"
            );
        }
        let pixels_sha256 =
            Sha256::digest(&image.bytes)
                .iter()
                .fold(String::new(), |mut digest, byte| {
                    let _ = write!(digest, "{byte:02x}");
                    digest
                });
        self.records.push(FrameRecord {
            class,
            frame,
            rows_rebuilt,
            traffic,
            pixels_sha256,
        });
    }

    /// Runs every frame class in a fixed order, so two runs draw the same sequence.
    fn run_classes(&mut self) {
        self.draw("first", 0);
        for frame in 0..3 {
            self.draw("unchanged", frame);
        }
        for frame in 0..2 {
            self.engine.feed(b"\x1b[C");
            self.draw("cursor-move", frame);
            self.draw("cursor-move-settled", frame);
        }
        for (frame, blink_visible) in [false, true].into_iter().enumerate() {
            self.view.blink_visible = blink_visible;
            self.draw("cursor-blink", frame);
        }
        for (frame, focused) in [false, true].into_iter().enumerate() {
            self.view.focused = focused;
            self.draw("focus", frame);
        }
        self.engine
            .select_viewport_range(
                ViewportPosition { column: 3, row: 2 },
                ViewportPosition { column: 30, row: 4 },
                SelectionShape::Linear,
            )
            .unwrap();
        self.draw("selection", 0);
        self.draw("selection-settled", 0);
        self.engine.clear_selection().unwrap();
        self.draw("selection", 1);
        let composing = Preedit::new(vec![PreeditCell {
            character: 'é',
            wide: false,
        }]);
        self.cells.set_preedit(composing.as_ref());
        self.draw("preedit", 0);
        self.draw("preedit-settled", 0);
        self.cells.set_preedit(None);
        self.draw("preedit", 1);
        // Two pixels, red then blue, as kitty's 24-bit RGB format, placed over six cells.
        self.engine
            .feed(b"\x1b_Ga=T,i=4,f=24,s=2,v=1,c=6,r=2,q=2;/wAAAAD/\x1b\\");
        self.draw("image", 0);
        self.draw("image-settled", 0);
        self.engine.feed(b"\x1b_Ga=d,d=I,i=4,q=2\x1b\\");
        self.draw("image", 1);
        self.engine.feed(b"t\x08");
        self.draw("typed", 0);
        self.draw("typed-settled", 0);
        self.draw_other("tab-switch", 0);
        self.draw("tab-switch", 1);
        self.draw("tab-switch-settled", 0);
        self.grid
            .set_size(FontSize::new(12.0, 96, 96).expect("valid size"))
            .unwrap();
        self.draw("atlas-rotation", 0);
        self.draw("atlas-rotation-settled", 0);
        self.surface.padding.left += 2;
        self.draw("padding", 0);
        self.draw("padding-settled", 0);
    }
}

fn record_json(record: &FrameRecord, shader_passes: usize) -> Value {
    let traffic = &record.traffic;
    json!({
        "shader_passes": shader_passes,
        "class": record.class,
        "frame": record.frame,
        "rows_rebuilt": record.rows_rebuilt,
        "buffer_uploads": traffic.buffer_uploads,
        "buffer_upload_bytes": traffic.buffer_upload_bytes(),
        "buffer_allocated_bytes": traffic.buffer_allocated_bytes,
        "texture_upload_bytes": traffic.texture_upload_bytes,
        "texture_allocated_bytes": traffic.texture_allocated_bytes,
        "textures_deleted": traffic.textures_deleted,
        "draw_arrays": traffic.draw_arrays,
        "draw_arrays_instanced": traffic.draw_arrays_instanced,
        "draw_arrays_instanced_base_instance": traffic.draw_arrays_instanced_base_instance,
        "base_redraws": traffic.base_redraws(shader_passes),
        "pixels_sha256": record.pixels_sha256,
    })
}

/// Every class's frames in the run's order, on a fresh window running `sources`; `None` without a
/// headless context or the font.
fn traffic_with(sources: &[&str], check_against_new_renderer: bool) -> Option<Vec<FrameRecord>> {
    let headless = match HeadlessGl::new() {
        Ok(headless) => headless,
        Err(error) => {
            eprintln!("skipping: {error}");
            return None;
        }
    };
    let gl = counted_gl();
    let mut window = Window::new(&gl, font_grid()?, sources);
    window.check_against_new_renderer = check_against_new_renderer;
    window.run_classes();
    let records = std::mem::take(&mut window.records);
    drop(window);
    drop(gl);
    drop(headless);
    Some(records)
}

#[test]
fn cached_lighting_preserves_updated_text_and_rebuilds_after_release() {
    let Ok(_headless) = HeadlessGl::new() else {
        return;
    };
    let gl = counted_gl();
    let source = "// mimux: background
        #ifdef MIMUX_BACKGROUND
        layout(binding = 2) uniform sampler2D light;
        #endif
        void mainImage(out vec4 color, in vec2 position) {
            vec3 lighting = vec3(1.0, 0.0, 0.0);
            #ifdef MIMUX_BACKGROUND
            if (iChannelResolution[1].x < 0.0) { color = vec4(lighting, 1.0); return; }
            if (iChannelResolution[1].x > 0.0) lighting = texelFetch(light, ivec2(position), 0).rgb;
            #endif
            color = texture(iChannel0, position / iResolution.xy);
            color.rgb += lighting * 0.25;
        }";
    let mut reference = Vec::new();
    for interval in [None, Some(std::time::Duration::from_secs(60))] {
        let Some(grid) = font_grid() else { return };
        let mut window = Window::new(&gl, grid, &[source, SHADERS[0]]);
        window.renderer.set_background_interval(interval);
        window.draw("initial", 0);
        window.engine.feed(b"fresh text");
        window.draw("changed", 1);
        window.renderer.release_frame_textures(&gl);
        window.draw("resumed", 2);
        if reference.is_empty() {
            reference = window.records;
        } else {
            for (index, (full, cached)) in reference.iter().zip(&window.records).enumerate() {
                assert_eq!(full.pixels_sha256, cached.pixels_sha256);
                assert_eq!(
                    cached.traffic.draw_arrays,
                    full.traffic.draw_arrays + u64::from(index != 1)
                );
            }
        }
        window.renderer.destroy(&gl);
        window.target.destroy(&gl);
    }
}

#[test]
fn limiting_a_cursor_pass_preserves_the_whole_picture_after_motion_and_hiding() {
    let Ok(_headless) = HeadlessGl::new() else {
        return;
    };
    let gl = counted_gl();
    let source = "void mainImage(out vec4 color, in vec2 position) {
        color = textureLod(iChannel0, position / iResolution.xy, 0.0);
        if (iCursorVisible != 0 && distance(position, iCurrentCursor.xy) < 5.0)
            color.rgb = vec3(1.0, 0.0, 0.0);
    }";
    let limited = format!("// mimux: cursor-local-cells 2\n{source}");
    let mut reference = Vec::new();
    for shader in [source, limited.as_str()] {
        let Some(grid) = font_grid() else { return };
        let mut window = Window::new(&gl, grid, &[SHADERS[0], shader]);
        window.draw("middle", 0);
        window.engine.feed(b"\x1b[1;1H");
        window.draw("corner", 1);
        window.engine.feed(b"\x1b[?25l");
        window.draw("hidden", 2);
        if reference.is_empty() {
            reference = window.records;
        } else {
            for (full, clipped) in reference.iter().zip(&window.records) {
                assert_eq!(full.pixels_sha256, clipped.pixels_sha256);
            }
            assert_eq!(
                window.records[0].traffic.draw_arrays,
                reference[0].traffic.draw_arrays + 1
            );
            assert_eq!(
                window.records[2].traffic.draw_arrays,
                reference[2].traffic.draw_arrays
            );
        }
        window.renderer.destroy(&gl);
        window.target.destroy(&gl);
    }
}

#[test]
fn resuming_after_releasing_frame_textures_matches_uninterrupted_drawing() {
    let Ok(_headless) = HeadlessGl::new() else {
        return;
    };
    let gl = counted_gl();
    for shaders in [&SHADERS[..0], &SHADERS[..3]] {
        let mut uninterrupted = None;
        for release in [false, true] {
            let Some(grid) = font_grid() else { return };
            let mut window = Window::new(&gl, grid, shaders);
            window.draw("first", 0);
            if release {
                counted::take();
                window.renderer.release_frame_textures(&gl);
                assert_eq!(
                    counted::take().textures_deleted,
                    u64::try_from(shaders.len()).unwrap()
                );
                window.renderer.release_frame_textures(&gl);
                assert_eq!(counted::take().textures_deleted, 0);
            }
            window.draw("second", 1);
            let second = window.records.pop().unwrap();
            if let Some(expected) = &uninterrupted {
                assert_eq!(&second.pixels_sha256, expected);
                assert_eq!(second.traffic.base_redraws(shaders.len()), 1);
                assert_eq!(second.traffic.cell_upload_bytes(), 0);
            } else {
                uninterrupted = Some(second.pixels_sha256);
            }
            window.renderer.destroy(&gl);
            window.target.destroy(&gl);
        }
    }
}

#[test]
fn moving_glass_reuses_textures_then_releases_them_as_it_settles_and_closes() {
    use crate::glass_strip::strip;
    let Ok(_headless) = HeadlessGl::new() else {
        return;
    };
    let Some(grid) = font_grid() else { return };
    let gl = counted_gl();
    let mut window = Window::new(&gl, grid, &SHADERS[..1]);
    window.draw("first", 0);
    let picture_bytes = u64::from(window.surface.width) * u64::from(window.surface.height) * 4;
    let draw = |window: &mut Window<'_>, glass| {
        counted::take();
        window
            .renderer
            .draw(
                &gl,
                &CellFrame {
                    cells: &window.cells,
                    grid: &window.grid,
                    settings: window.builder.settings(),
                    surface: window.surface,
                    glass,
                    glass_panes: [None; GLASS_PANES_MAX],
                    shader_clock: ShaderClock::Advance,
                },
            )
            .unwrap();
        counted::take()
    };
    let opening = draw(&mut window, Some(strip(100, 0.2)));
    assert!(opening.texture_allocated_bytes > picture_bytes);
    let visible = Some(strip(100, 1.0));
    let moving = draw(&mut window, visible);
    assert_eq!(moving.texture_allocated_bytes, 0);
    assert_eq!(moving.textures_deleted, 0);
    assert_eq!(draw(&mut window, visible).textures_deleted, 0);
    let settled = draw(&mut window, visible);
    assert_eq!(settled.textures_deleted, 1);
    let closed = draw(&mut window, None);
    assert!(closed.textures_deleted > 0);
    assert_eq!(draw(&mut window, None).textures_deleted, 0);
    let reopened = draw(&mut window, visible);
    assert_eq!(
        reopened.texture_allocated_bytes,
        opening.texture_allocated_bytes
    );
    window.renderer.release_frame_textures(&gl);
    assert_eq!(
        counted::take().textures_deleted,
        closed.textures_deleted + 2
    );
    let resumed = draw(&mut window, visible);
    assert!(resumed.texture_allocated_bytes > picture_bytes);
    window.renderer.destroy(&gl);
    window.target.destroy(&gl);
}

#[test]
fn a_frame_uploads_cells_exactly_when_they_changed() {
    let Some(records) = traffic_with(&SHADERS[..2], false) else {
        return;
    };
    for record in records {
        let uploads = record.traffic.cell_upload_bytes();
        assert_eq!(
            uploads > 0,
            record.class != "padding" && cell_passes_read_something_new(record.class),
            "{} frame {} uploaded {uploads} bytes of cells",
            record.class,
            record.frame
        );
    }
}

/// Frames that change what the cell passes read, in any window.
fn cell_passes_read_something_new(class: &str) -> bool {
    matches!(
        class,
        "first"
            | "cursor-move"
            | "cursor-blink"
            | "focus"
            | "selection"
            | "preedit"
            | "image"
            | "typed"
            | "tab-switch"
            | "atlas-rotation"
            | "padding"
    )
}

#[test]
fn a_frame_redraws_the_cells_exactly_when_what_they_read_changed() {
    for shader_passes in SHADER_STACK_SIZES {
        let Some(records) = traffic_with(&SHADERS[..shader_passes], false) else {
            return;
        };
        for record in records {
            let name = format!(
                "{} frame {} over {shader_passes}",
                record.class, record.frame
            );
            let traffic = &record.traffic;
            if cell_passes_read_something_new(record.class) {
                assert_eq!(traffic.base_redraws(shader_passes), 1, "{name}");
            } else {
                assert_eq!(traffic.base_redraws(shader_passes), 0, "{name}");
                assert_eq!(traffic.draw_arrays_instanced, 0, "{name}");
                assert_eq!(traffic.draw_arrays_instanced_base_instance, 0, "{name}");
                assert_eq!(traffic.texture_upload_bytes, 0, "{name}");
                assert_eq!(
                    traffic.buffer_uploads,
                    vec![SHADER_UNIFORMS_BYTES; usize::from(shader_passes > 0)],
                    "{name}"
                );
            }
            assert_eq!(
                traffic.draw_arrays - traffic.base_redraws(shader_passes) * CELL_PASS_DRAW_ARRAYS,
                u64::try_from(shader_passes).unwrap(),
                "{name}"
            );
        }
    }
}

#[test]
fn a_kept_cell_pass_output_matches_the_cells_drawn_anew() {
    // These read the clock but show nothing of it, so a new renderer draws the same pixels.
    const STEADY: [&str; 3] = [
        "void mainImage(out vec4 color, in vec2 position) {
            color = texture(iChannel0, position / iResolution.xy) + vec4(iTime * 0.0);
        }",
        "void mainImage(out vec4 color, in vec2 position) {
            vec2 ripple = vec2(sin(position.y / 9.0) * 2.0, iTime * 0.0);
            color = texture(iChannel0, (position + ripple) / iResolution.xy);
        }",
        "void mainImage(out vec4 color, in vec2 position) {
            vec4 previous = texture(iChannel0, position / iResolution.xy);
            color = vec4(previous.g, previous.b, previous.r, previous.a + iTime * 0.0);
        }",
    ];
    for shader_passes in SHADER_STACK_SIZES {
        traffic_with(&STEADY[..shader_passes], true);
    }
}

#[test]
#[ignore = "writes a report for comparing two checkouts"]
fn report_frame_traffic() {
    let path = std::env::var_os("MIMUX_FRAME_TRAFFIC_REPORT")
        .expect("MIMUX_FRAME_TRAFFIC_REPORT names the report file");
    let mut report = Vec::new();
    for shader_passes in SHADER_STACK_SIZES {
        let records = traffic_with(&SHADERS[..shader_passes], false).expect("a headless context");
        report.extend(
            records
                .iter()
                .map(|record| record_json(record, shader_passes)),
        );
    }
    std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}
