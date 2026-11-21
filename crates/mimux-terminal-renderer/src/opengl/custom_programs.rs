//! The custom shader programs a renderer holds, by their GLSL: those its shaders run and a few it
//! ran before, so returning to a recent shader swaps at once. A program is linked from its source
//! in the renderer's context, or arrives as a [program binary](CustomProgramBinary) that another
//! context of the same driver linked, so the slow link can run off the thread that draws.

use glow::HasContext as _;

use super::{CellRendererError, shaders};

/// Programs kept beyond the ones a stack runs or asks for, least recently used dropped first.
const IDLE_PROGRAMS_MAX: usize = 12;
/// Program binary formats a driver's list is read up to.
const BINARY_FORMATS_MAX: usize = 32;

/// A custom shader's linked program as its driver stores it, which another context of the same
/// driver and GPU loads without linking.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CustomProgramBinary {
    format: u32,
    bytes: Vec<u8>,
}

impl CustomProgramBinary {
    /// The binary the driver gave as `bytes` in its `format`, as [`Self::format`] and
    /// [`Self::bytes`] hand them out, such as after crossing a process boundary.
    #[must_use]
    pub const fn from_parts(format: u32, bytes: Vec<u8>) -> Self {
        Self { format, bytes }
    }

    #[must_use]
    pub const fn format(&self) -> u32 {
        self.format
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Links a [translated](crate::shadertoy::CustomShader::glsl) shader's `glsl` in the current
/// context and returns its program binary, or the driver's
/// rejection; for a context in another process than the one that draws, since a link holds the
/// driver's locks that other contexts of its process wait for.
pub fn link_custom_program_binary(
    gl: &glow::Context,
    glsl: &str,
) -> Result<CustomProgramBinary, CellRendererError> {
    let program = shaders::link_custom(gl, 1, glsl, true)?;
    // SAFETY: the program was linked in the current context and is deleted once.
    unsafe {
        let binary = gl.get_program_binary(program);
        gl.delete_program(program);
        binary
            .map(|binary| CustomProgramBinary {
                format: binary.format,
                bytes: binary.buffer,
            })
            .ok_or_else(|| {
                CellRendererError::Create("the driver gave no program binary".to_owned())
            })
    }
}

pub(super) struct CustomPrograms {
    /// Least recently used first.
    entries: Vec<Entry>,
}

struct Entry {
    glsl: String,
    state: ProgramState,
}

/// What the renderer holds for a shader.
#[derive(Clone, Debug)]
pub(super) enum ProgramState {
    Ready(glow::Program),
    /// The driver's log.
    Rejected(String),
}

impl CustomPrograms {
    pub(super) const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// What the renderer holds for `glsl`, which becomes the most recently used.
    pub(super) fn get(&mut self, glsl: &str) -> Option<ProgramState> {
        let position = self.entries.iter().position(|entry| entry.glsl == glsl)?;
        let entry = self.entries.remove(position);
        let state = entry.state.clone();
        self.entries.push(entry);
        Some(state)
    }

    /// Links `glsl` from source unless it is held, waiting for the driver.
    pub(super) fn link(&mut self, gl: &glow::Context, glsl: &str) -> Result<(), CellRendererError> {
        if self.get(glsl).is_some() {
            return Ok(());
        }
        let state = match shaders::link_custom(gl, 1, glsl, false) {
            Ok(program) => ProgramState::Ready(program),
            Err(CellRendererError::CustomShader { log, .. }) => ProgramState::Rejected(log),
            Err(error) => return Err(error),
        };
        self.insert(glsl, state);
        Ok(())
    }

    /// Loads `binary` as `glsl`'s program unless it is held; false when the driver refuses it,
    /// as after a driver update, which leaves `glsl` to link from source.
    pub(super) fn load(
        &mut self,
        gl: &glow::Context,
        glsl: &str,
        binary: &CustomProgramBinary,
    ) -> Result<bool, CellRendererError> {
        if self.get(glsl).is_some() {
            return Ok(true);
        }
        // SAFETY: a context is current.
        if !unsafe { loads_binary_format(gl, binary.format) } {
            return Ok(false);
        }
        // SAFETY: a context is current; a program the driver refuses is deleted.
        let program = unsafe {
            let program = gl.create_program().map_err(CellRendererError::Create)?;
            gl.program_binary(
                program,
                &glow::ProgramBinary {
                    buffer: binary.bytes.clone(),
                    format: binary.format,
                },
            );
            if !gl.get_program_link_status(program) {
                gl.delete_program(program);
                return Ok(false);
            }
            program
        };
        self.insert(glsl, ProgramState::Ready(program));
        Ok(true)
    }

    /// Records that the driver rejected `glsl` with `log`, unless it is held.
    pub(super) fn reject(&mut self, glsl: &str, log: String) {
        if self.get(glsl).is_none() {
            self.insert(glsl, ProgramState::Rejected(log));
        }
    }

    /// Drops the least recently used programs beyond [`IDLE_PROGRAMS_MAX`] that `in_use` does
    /// not name.
    pub(super) fn evict(&mut self, gl: &glow::Context, in_use: &[&str]) {
        let idle = self
            .entries
            .iter()
            .filter(|entry| !in_use.contains(&entry.glsl.as_str()))
            .count();
        let mut excess = idle.saturating_sub(IDLE_PROGRAMS_MAX);
        self.entries.retain(|entry| {
            let dropped = excess > 0 && !in_use.contains(&entry.glsl.as_str());
            if dropped {
                excess -= 1;
                entry.destroy(gl);
            }
            !dropped
        });
    }

    /// Frees every program; the context must be current.
    pub(super) fn destroy(self, gl: &glow::Context) {
        for entry in &self.entries {
            entry.destroy(gl);
        }
    }

    fn insert(&mut self, glsl: &str, state: ProgramState) {
        self.entries.push(Entry {
            glsl: glsl.to_owned(),
            state,
        });
    }
}

/// Whether the current context's driver lists `format` among the program binary formats it
/// loads, so a binary of another driver is refused without a GL error.
///
/// # Safety
///
/// A context must be current.
unsafe fn loads_binary_format(gl: &glow::Context, format: u32) -> bool {
    // SAFETY: guaranteed by the caller; the list holds as many formats as the driver reports.
    unsafe {
        let count =
            usize::try_from(gl.get_parameter_i32(glow::NUM_PROGRAM_BINARY_FORMATS)).unwrap_or(0);
        // A longer list than any driver gives is left to the driver to judge.
        if count > BINARY_FORMATS_MAX {
            return true;
        }
        let mut formats = [0_i32; BINARY_FORMATS_MAX];
        gl.get_parameter_i32_slice(glow::PROGRAM_BINARY_FORMATS, &mut formats[..count]);
        formats[..count]
            .iter()
            .any(|&listed| u32::try_from(listed) == Ok(format))
    }
}

impl Entry {
    fn destroy(&self, gl: &glow::Context) {
        if let ProgramState::Ready(program) = self.state {
            // SAFETY: the program was created in the current context and is deleted once.
            unsafe { gl.delete_program(program) };
        }
    }
}
