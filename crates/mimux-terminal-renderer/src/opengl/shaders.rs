//! Ghostty's cell and image shaders, compiled into the four programs a frame uses, and Mimux's
//! glass programs, compiled once a frame first asks for glass.
//!
//! The cell and image sources are copied from Ghostty 1.4.0 (see `LICENSE-GHOSTTY`);
//! `common.glsl` is prepended where Ghostty's build expands `#include "common.glsl"`. The glass
//! sources are Mimux's own.

use glow::HasContext as _;

use super::CellRendererError;

const COMMON: &str = include_str!("shaders/common.glsl");
const FULL_SCREEN_VERTEX: &str = include_str!("shaders/full_screen.v.glsl");
const BACKGROUND_COLOR_FRAGMENT: &str = include_str!("shaders/bg_color.f.glsl");
const CELL_BACKGROUND_FRAGMENT: &str = include_str!("shaders/cell_bg.f.glsl");
const CELL_TEXT_VERTEX: &str = include_str!("shaders/cell_text.v.glsl");
const CELL_TEXT_FRAGMENT: &str = include_str!("shaders/cell_text.f.glsl");
const IMAGE_VERTEX: &str = include_str!("shaders/image.v.glsl");
const IMAGE_FRAGMENT: &str = include_str!("shaders/image.f.glsl");
const GLASS_KAWASE_FRAGMENT: &str = include_str!("shaders/glass_kawase.f.glsl");
const GLASS_COMPOSITE_FRAGMENT: &str = include_str!("shaders/glass_composite.f.glsl");

/// One shader stage's source.
struct Stage {
    name: &'static str,
    kind: u32,
    includes_common: bool,
    body: &'static str,
}

impl Stage {
    fn source(&self) -> String {
        if self.includes_common {
            format!("{COMMON}\n{}", self.body)
        } else {
            self.body.to_owned()
        }
    }
}

const FULL_SCREEN: Stage = Stage {
    name: "full_screen.v.glsl",
    kind: glow::VERTEX_SHADER,
    includes_common: false,
    body: FULL_SCREEN_VERTEX,
};

/// The surface color, the cell backgrounds, the text, and the kitty images programs.
pub(super) struct Programs {
    pub(super) background_color: glow::Program,
    pub(super) cell_background: glow::Program,
    pub(super) cell_text: glow::Program,
    pub(super) image: glow::Program,
}

impl Programs {
    pub(super) fn new(gl: &glow::Context) -> Result<Self, CellRendererError> {
        let background_color = link(
            gl,
            "bg_color",
            &FULL_SCREEN,
            &Stage {
                name: "bg_color.f.glsl",
                kind: glow::FRAGMENT_SHADER,
                includes_common: true,
                body: BACKGROUND_COLOR_FRAGMENT,
            },
        )?;
        let cell_background = link(
            gl,
            "cell_bg",
            &FULL_SCREEN,
            &Stage {
                name: "cell_bg.f.glsl",
                kind: glow::FRAGMENT_SHADER,
                includes_common: true,
                body: CELL_BACKGROUND_FRAGMENT,
            },
        );
        let cell_background = match cell_background {
            Ok(program) => program,
            Err(error) => {
                delete_programs(gl, &[background_color]);
                return Err(error);
            }
        };
        let cell_text = link(
            gl,
            "cell_text",
            &Stage {
                name: "cell_text.v.glsl",
                kind: glow::VERTEX_SHADER,
                includes_common: true,
                body: CELL_TEXT_VERTEX,
            },
            &Stage {
                name: "cell_text.f.glsl",
                kind: glow::FRAGMENT_SHADER,
                includes_common: true,
                body: CELL_TEXT_FRAGMENT,
            },
        );
        let cell_text = match cell_text {
            Ok(program) => program,
            Err(error) => {
                delete_programs(gl, &[background_color, cell_background]);
                return Err(error);
            }
        };
        let image = link(
            gl,
            "image",
            &Stage {
                name: "image.v.glsl",
                kind: glow::VERTEX_SHADER,
                includes_common: true,
                body: IMAGE_VERTEX,
            },
            &Stage {
                name: "image.f.glsl",
                kind: glow::FRAGMENT_SHADER,
                includes_common: true,
                body: IMAGE_FRAGMENT,
            },
        );
        match image {
            Ok(image) => Ok(Self {
                background_color,
                cell_background,
                cell_text,
                image,
            }),
            Err(error) => {
                delete_programs(gl, &[background_color, cell_background, cell_text]);
                Err(error)
            }
        }
    }

    pub(super) fn destroy(&self, gl: &glow::Context) {
        delete_programs(
            gl,
            &[
                self.background_color,
                self.cell_background,
                self.cell_text,
                self.image,
            ],
        );
    }
}

/// The glass blur pass and composite programs, with the uniforms they read.
pub(super) struct GlassPrograms {
    pub(super) kawase: glow::Program,
    pub(super) kawase_offset: Option<glow::UniformLocation>,
    pub(super) composite: glow::Program,
    pub(super) composite_source_origin: Option<glow::UniformLocation>,
    pub(super) composite_source_size: Option<glow::UniformLocation>,
    pub(super) composite_shape_center: Option<glow::UniformLocation>,
    pub(super) composite_shape_half_size: Option<glow::UniformLocation>,
    pub(super) composite_corner_radius: Option<glow::UniformLocation>,
    pub(super) composite_saturation: Option<glow::UniformLocation>,
    pub(super) composite_brightness: Option<glow::UniformLocation>,
}

impl GlassPrograms {
    pub(super) fn new(gl: &glow::Context) -> Result<Self, CellRendererError> {
        let kawase = link(
            gl,
            "glass_kawase",
            &FULL_SCREEN,
            &Stage {
                name: "glass_kawase.f.glsl",
                kind: glow::FRAGMENT_SHADER,
                includes_common: false,
                body: GLASS_KAWASE_FRAGMENT,
            },
        )?;
        let composite = link(
            gl,
            "glass_composite",
            &FULL_SCREEN,
            &Stage {
                name: "glass_composite.f.glsl",
                kind: glow::FRAGMENT_SHADER,
                includes_common: false,
                body: GLASS_COMPOSITE_FRAGMENT,
            },
        );
        let composite = match composite {
            Ok(program) => program,
            Err(error) => {
                delete_programs(gl, &[kawase]);
                return Err(error);
            }
        };
        // SAFETY: both programs linked in the current context.
        unsafe {
            Ok(Self {
                kawase,
                kawase_offset: gl.get_uniform_location(kawase, "offset"),
                composite,
                composite_source_origin: gl.get_uniform_location(composite, "source_origin"),
                composite_source_size: gl.get_uniform_location(composite, "source_size"),
                composite_shape_center: gl.get_uniform_location(composite, "shape_center"),
                composite_shape_half_size: gl.get_uniform_location(composite, "shape_half_size"),
                composite_corner_radius: gl.get_uniform_location(composite, "corner_radius"),
                composite_saturation: gl.get_uniform_location(composite, "saturation"),
                composite_brightness: gl.get_uniform_location(composite, "brightness"),
            })
        }
    }

    pub(super) fn destroy(&self, gl: &glow::Context) {
        delete_programs(gl, &[self.kawase, self.composite]);
    }
}

fn delete_programs(gl: &glow::Context, programs: &[glow::Program]) {
    for program in programs {
        // SAFETY: the program was created in the current context and is deleted once.
        unsafe { gl.delete_program(*program) };
    }
}

fn link(
    gl: &glow::Context,
    name: &'static str,
    vertex: &Stage,
    fragment: &Stage,
) -> Result<glow::Program, CellRendererError> {
    let vertex_shader = compile(gl, vertex)?;
    let fragment_shader = match compile(gl, fragment) {
        Ok(shader) => shader,
        Err(error) => {
            // SAFETY: the shader was created in the current context.
            unsafe { gl.delete_shader(vertex_shader) };
            return Err(error);
        }
    };
    link_stages(gl, vertex_shader, fragment_shader, false)
        .map_err(|failure| failure.into_error(|log| CellRendererError::Link { name, log }))
}

fn compile(gl: &glow::Context, stage: &Stage) -> Result<glow::Shader, CellRendererError> {
    compile_source(gl, stage.kind, &stage.source()).map_err(|failure| {
        failure.into_error(|log| CellRendererError::Compile {
            name: stage.name,
            log,
        })
    })
}

/// Links a translated custom shader with the full-screen vertex stage, as Ghostty's
/// `initPostPipeline` does, waiting for the driver; `position` counts the configured shaders from
/// 1, and `retrievable` lets the driver hand the linked program out as a binary.
pub(super) fn link_custom(
    gl: &glow::Context,
    position: usize,
    glsl: &str,
    retrievable: bool,
) -> Result<glow::Program, CellRendererError> {
    let rejected = |log| CellRendererError::CustomShader { position, log };
    let vertex_shader = compile_source(gl, FULL_SCREEN.kind, FULL_SCREEN.body)
        .map_err(|failure| failure.into_error(rejected))?;
    let fragment_shader = match compile_source(gl, glow::FRAGMENT_SHADER, glsl) {
        Ok(shader) => shader,
        Err(failure) => {
            // SAFETY: the shader was created in the current context.
            unsafe { gl.delete_shader(vertex_shader) };
            return Err(failure.into_error(rejected));
        }
    };
    link_stages(gl, vertex_shader, fragment_shader, retrievable)
        .map_err(|failure| failure.into_error(rejected))
}

/// Why the driver produced no shader or program.
enum DriverFailure {
    /// The driver could not create the object.
    Create(String),
    /// The driver rejected the source or the stages, with its log.
    Rejected(String),
}

impl DriverFailure {
    fn into_error(self, rejected: impl FnOnce(String) -> CellRendererError) -> CellRendererError {
        match self {
            Self::Create(error) => CellRendererError::Create(error),
            Self::Rejected(log) => rejected(log),
        }
    }
}

/// Links two compiled stages, deleting both whether or not linking succeeds.
fn link_stages(
    gl: &glow::Context,
    vertex_shader: glow::Shader,
    fragment_shader: glow::Shader,
    retrievable: bool,
) -> Result<glow::Program, DriverFailure> {
    // SAFETY: the shaders were compiled in the current context; they are detached and deleted
    // once the program links or fails.
    unsafe {
        let program = gl.create_program();
        let result = program.map_err(DriverFailure::Create).and_then(|program| {
            if retrievable {
                gl.program_binary_retrievable_hint(program, true);
            }
            gl.attach_shader(program, vertex_shader);
            gl.attach_shader(program, fragment_shader);
            gl.link_program(program);
            gl.detach_shader(program, vertex_shader);
            gl.detach_shader(program, fragment_shader);
            if gl.get_program_link_status(program) {
                Ok(program)
            } else {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                Err(DriverFailure::Rejected(log))
            }
        });
        gl.delete_shader(vertex_shader);
        gl.delete_shader(fragment_shader);
        result
    }
}

fn compile_source(
    gl: &glow::Context,
    kind: u32,
    source: &str,
) -> Result<glow::Shader, DriverFailure> {
    // SAFETY: a context is current; the shader is deleted when compilation fails.
    unsafe {
        let shader = gl.create_shader(kind).map_err(DriverFailure::Create)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if gl.get_shader_compile_status(shader) {
            Ok(shader)
        } else {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            Err(DriverFailure::Rejected(log))
        }
    }
}
