//! Ghostty `custom-shader` files translated for the OpenGL renderer.
//!
//! Ported from Ghostty 1.4.0's `src/renderer/shadertoy.zig` (see `LICENSE-GHOSTTY`): a shader
//! file implements Shadertoy's `mainImage`, and [`CustomShader::from_source`] prepends Ghostty's
//! prelude, which declares the uniform block every shader reads and the terminal frame as
//! `iChannel0`, compiles the result with glslang for Vulkan 1.2 into SPIR-V 1.5, and converts
//! that with SPIRV-Cross into GLSL 430, so a file compiles exactly where Ghostty's does. The
//! translation needs no GL context, so callers run it off the thread that draws.
//!
//! [`crate::opengl::CellRenderer::set_custom_shaders`] runs the translated shaders in order
//! after the cell passes, each reading the previous one's output.

pub mod cursor_motion;
mod glslang;
mod spirv_cross;
#[cfg(test)]
mod tests;
pub(crate) mod uniforms;

use std::{ffi::CString, time::Duration};

use thiserror::Error;

/// Ghostty's GLSL prelude, prepended to every shader file.
const PRELUDE: &str = include_str!("shadertoy/prefix.glsl");

/// A custom shader translated to GLSL 430, ready for an OpenGL context to compile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomShader {
    glsl: String,
    animated: bool,
    may_discard: bool,
    cursor_region: Option<CursorRegion>,
    pub(crate) background: bool,
}

/// The author guarantees a copy of the input outside this cursor effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CursorRegion {
    Trail(Duration),
    Local { margin_cells: u16 },
}

impl CursorRegion {
    fn from_source(source: &[u8]) -> Option<Self> {
        let header = std::str::from_utf8(source.split(|byte| *byte == b'\n').next()?).ok()?;
        let (kind, argument) = header
            .trim_end()
            .strip_prefix("// mimux: ")?
            .split_once(' ')?;
        let value = argument.parse::<std::num::NonZeroU16>().ok()?.get();
        match kind {
            "cursor-trail-ms" => Some(Self::Trail(Duration::from_millis(u64::from(value)))),
            "cursor-local-cells" => Some(Self::Local {
                margin_cells: value,
            }),
            _ => None,
        }
    }
}

/// What glslang was doing when it rejected a shader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GlslangStep {
    /// Expanding directives and macros.
    Preprocess,
    /// Parsing and type checking.
    Parse,
    /// Linking the fragment stage.
    Link,
}

/// Why a shader file could not be translated.
#[derive(Debug, Error)]
pub enum CustomShaderError {
    /// The file holds a NUL byte, which ends glslang's C string early.
    #[error("the shader holds a NUL byte")]
    Nul,
    /// glslang could not set up its process state or allocate a shader.
    #[error("the glslang shader compiler is unavailable")]
    GlslangUnavailable,
    /// glslang rejected the shader.
    #[error("glslang failed to {step}: {log}")]
    Glslang {
        /// The failing step.
        step: GlslangStep,
        /// glslang's log, naming the line and the problem.
        log: String,
    },
    /// SPIRV-Cross could not convert the compiled shader.
    #[error("SPIRV-Cross failed: {0}")]
    SpirvCross(String),
}

impl std::fmt::Display for GlslangStep {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Preprocess => "preprocess",
            Self::Parse => "parse",
            Self::Link => "link",
        })
    }
}

impl CustomShader {
    /// Translates the contents of a `custom-shader` file.
    ///
    /// glslang reports source lines counted from the start of the prelude.
    pub fn from_source(source: &[u8]) -> Result<Self, CustomShaderError> {
        let mut full = Vec::with_capacity(PRELUDE.len() + 2 + source.len());
        full.extend_from_slice(PRELUDE.as_bytes());
        full.extend_from_slice(b"\n\n");
        let background = source
            .split(|byte| *byte == b'\n')
            .next()
            .is_some_and(|line| {
                line.strip_suffix(b"\r").unwrap_or(line) == b"// mimux: background"
            });
        if background {
            full.extend_from_slice(b"#define MIMUX_BACKGROUND 1\n");
        }
        full.extend_from_slice(source);
        let full = CString::new(full).map_err(|_| CustomShaderError::Nul)?;
        let spirv = glslang::spirv_from_glsl(&full)?;
        let compiled = spirv_cross::glsl_from_spirv(&spirv)?;
        let may_discard = spirv_may_discard(&spirv);
        Ok(Self {
            glsl: compiled.glsl,
            animated: compiled.animated,
            may_discard,
            background: background && !may_discard,
            cursor_region: if may_discard {
                None
            } else {
                CursorRegion::from_source(source)
            },
        })
    }

    pub(crate) fn cursor_region(&self) -> Option<CursorRegion> {
        self.cursor_region
    }

    pub(crate) fn cursor_animation_duration(&self) -> Option<Duration> {
        match self.cursor_region() {
            Some(CursorRegion::Trail(duration)) => Some(duration),
            _ => None,
        }
    }

    /// The GLSL 430 fragment shader.
    #[must_use]
    pub fn glsl(&self) -> &str {
        &self.glsl
    }

    /// Whether the shader reads `iTime`, `iTimeDelta`, or `iFrame`, so its output can change
    /// while the terminal does not.
    #[must_use]
    pub fn is_animated(&self) -> bool {
        self.animated
    }

    /// Whether the shader can leave a pixel unwritten, through `discard` or a demotion to a
    /// helper invocation.
    #[must_use]
    pub fn may_discard(&self) -> bool {
        self.may_discard
    }
}

/// The SPIR-V header's length in words.
const SPIRV_HEADER_WORDS: usize = 5;
/// `OpKill`, which GLSL's `discard` compiles to.
const SPIRV_OP_KILL: u32 = 252;
const SPIRV_OP_TERMINATE_INVOCATION: u32 = 4416;
const SPIRV_OP_DEMOTE_TO_HELPER_INVOCATION: u32 = 5380;

/// Whether the SPIR-V module `words` holds an instruction that ends or demotes a fragment
/// invocation; a malformed instruction stream counts as one, since nothing proves otherwise.
fn spirv_may_discard(words: &[u32]) -> bool {
    let mut offset = SPIRV_HEADER_WORDS;
    while let Some(&word) = words.get(offset) {
        let word_count = (word >> 16) as usize;
        if word_count == 0 {
            return true;
        }
        if matches!(
            word & 0xffff,
            SPIRV_OP_KILL | SPIRV_OP_TERMINATE_INVOCATION | SPIRV_OP_DEMOTE_TO_HELPER_INVOCATION
        ) {
            return true;
        }
        offset += word_count;
    }
    offset != words.len()
}
