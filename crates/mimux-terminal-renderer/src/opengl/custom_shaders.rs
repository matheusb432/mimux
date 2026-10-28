//! Ghostty's custom shader passes: the cell passes draw into a texture, then each custom shader
//! draws a full-screen triangle that reads the previous output as `iChannel0`, the last one into
//! the frame's target.
//!
//! Ported from the custom shader steps of `drawFrame` and `CustomShaderState` in Ghostty
//! 1.3.1's `src/renderer/generic.zig` and the texture, sampler, and pass options of
//! `src/renderer/OpenGL.zig` and `src/renderer/opengl/` (see `LICENSE-GHOSTTY`). Both chain
//! textures are sRGB and every pass draws with `GL_FRAMEBUFFER_SRGB` enabled, as in Ghostty, so
//! a shader samples linear colors when the cells blend linearly and gamma-encoded ones
//! otherwise.

use std::time::Instant;

use glow::HasContext as _;

use super::{BINDING_GLOBALS, CellFrame, CellRendererError, gl_enum, gl_length, gl_size, shaders};
use crate::shadertoy::{
    CustomShader,
    cursor_motion::CursorMotion,
    uniforms::{ShaderSurface, ShaderUniformState, ShadertoyUniforms},
};

/// The texture unit the prelude binds `iChannel0` to.
const CHANNEL_UNIT: u32 = 0;

/// Compiled custom shaders and the textures, sampler, and uniforms they draw with.
pub(super) struct CustomShaderPasses {
    programs: Vec<glow::Program>,
    animated: bool,
    uniforms: glow::Buffer,
    sampler: glow::Sampler,
    /// Attaches whichever chain texture a pass draws into.
    framebuffer: glow::Framebuffer,
    chain: Option<ChainTextures>,
    state: ShaderUniformState,
    /// The screen last applied to the uniforms, so each change applies once.
    screen_applied: Option<(u64, u64)>,
}

/// The textures passes draw into and read from, swapped after each pass.
#[derive(Clone, Copy, Debug)]
struct ChainTextures {
    front: glow::Texture,
    back: glow::Texture,
    width: u32,
    height: u32,
}

impl CustomShaderPasses {
    /// Compiles every shader in the current context; when one fails, none is kept.
    pub(super) fn new(
        gl: &glow::Context,
        shaders: &[CustomShader],
    ) -> Result<Self, CellRendererError> {
        let mut programs = Vec::with_capacity(shaders.len());
        for (index, shader) in shaders.iter().enumerate() {
            match shaders::link_custom(gl, index + 1, shader.glsl()) {
                Ok(program) => programs.push(program),
                Err(error) => {
                    delete_programs(gl, &programs);
                    return Err(error);
                }
            }
        }
        // SAFETY: a context is current; every object is freed if a later one fails.
        let objects = unsafe { Self::create_objects(gl) };
        match objects {
            Ok((uniforms, sampler, framebuffer)) => Ok(Self {
                programs,
                animated: shaders.iter().any(CustomShader::is_animated),
                uniforms,
                sampler,
                framebuffer,
                chain: None,
                state: ShaderUniformState::new(),
                screen_applied: None,
            }),
            Err(error) => {
                delete_programs(gl, &programs);
                Err(error)
            }
        }
    }

    /// # Safety
    ///
    /// A context must be current.
    unsafe fn create_objects(
        gl: &glow::Context,
    ) -> Result<(glow::Buffer, glow::Sampler, glow::Framebuffer), CellRendererError> {
        // SAFETY: guaranteed by the caller.
        unsafe {
            let uniforms = gl.create_buffer().map_err(CellRendererError::Create)?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(uniforms));
            gl.buffer_data_size(
                glow::ARRAY_BUFFER,
                gl_size(size_of::<ShadertoyUniforms>()),
                glow::DYNAMIC_DRAW,
            );
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            let sampler = match gl.create_sampler() {
                Ok(sampler) => sampler,
                Err(error) => {
                    gl.delete_buffer(uniforms);
                    return Err(CellRendererError::Create(error));
                }
            };
            for (parameter, value) in LINEAR_CLAMPED {
                gl.sampler_parameter_i32(sampler, parameter, gl_enum(value));
            }
            match gl.create_framebuffer() {
                Ok(framebuffer) => Ok((uniforms, sampler, framebuffer)),
                Err(error) => {
                    gl.delete_sampler(sampler);
                    gl.delete_buffer(uniforms);
                    Err(CellRendererError::Create(error))
                }
            }
        }
    }

    pub(super) fn is_animated(&self) -> bool {
        self.animated
    }

    /// Binds the framebuffer the cell passes draw into: the back chain texture, sized
    /// `width × height`.
    ///
    /// # Safety
    ///
    /// The passes' context must be current.
    pub(super) unsafe fn bind_cell_target(
        &mut self,
        gl: &glow::Context,
        width: u32,
        height: u32,
    ) -> Result<(), CellRendererError> {
        // SAFETY: guaranteed by the caller.
        unsafe {
            let chain = self.chain_for(gl, width, height)?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(chain.back),
                0,
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status == glow::FRAMEBUFFER_COMPLETE {
                Ok(())
            } else {
                Err(CellRendererError::Framebuffer { status })
            }
        }
    }

    /// Updates the uniforms for `frame`, with the cursor `cursor_motion` moves in place of the
    /// drawn one, and runs every shader over the cells drawn into the back texture, the last one
    /// into `target`, with `full_screen_vertices` bound.
    ///
    /// # Safety
    ///
    /// The passes' context must be current, and [`Self::bind_cell_target`] must have run for
    /// this frame's size.
    pub(super) unsafe fn draw(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        cursor_motion: Option<&mut CursorMotion>,
        target: glow::Framebuffer,
        full_screen_vertices: glow::VertexArray,
    ) {
        self.update_uniforms(frame, cursor_motion);
        let Some(mut chain) = self.chain else {
            return;
        };
        let last = self.programs.len().saturating_sub(1);
        // SAFETY: guaranteed by the caller; every object was created in this context.
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.uniforms));
            gl.buffer_sub_data_u8_slice(
                glow::ARRAY_BUFFER,
                0,
                bytemuck::bytes_of(self.state.uniforms()),
            );
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            gl.enable(glow::FRAMEBUFFER_SRGB);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.bind_vertex_array(Some(full_screen_vertices));
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, BINDING_GLOBALS, Some(self.uniforms));
            gl.active_texture(glow::TEXTURE0 + CHANNEL_UNIT);
            gl.bind_sampler(CHANNEL_UNIT, Some(self.sampler));
            for (index, program) in self.programs.iter().enumerate() {
                if index == last {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
                } else {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
                    gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(chain.front),
                        0,
                    );
                }
                gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.use_program(Some(*program));
                gl.bind_texture(glow::TEXTURE_2D, Some(chain.back));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                std::mem::swap(&mut chain.front, &mut chain.back);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_sampler(CHANNEL_UNIT, None);
        }
        self.chain = Some(chain);
    }

    fn update_uniforms(&mut self, frame: &CellFrame<'_>, cursor_motion: Option<&mut CursorMotion>) {
        if let Some((screen, key)) = frame.cells.shader_screen()
            && self.screen_applied != Some(key)
        {
            self.state.update_from_screen(screen, frame.settings);
            self.screen_applied = Some(key);
        }
        // The editor previewing with motion holds the keyboard, so shaders that rest while
        // unfocused would show nothing.
        self.state
            .set_focused(frame.cells.focused() || cursor_motion.is_some());
        self.state.set_cursor_moving(cursor_motion.is_some());
        let metrics = frame.grid.metrics();
        let now = Instant::now();
        let drawn = frame.cells.cursor_glyph();
        let cursor = match cursor_motion {
            Some(motion) => {
                let grid_size = frame.cells.grid_size();
                let stand_in = CursorMotion::hidden_cursor_stand_in(
                    grid_size,
                    [metrics.cell_width, metrics.cell_height],
                    self.state.foreground(),
                );
                Some(motion.cursor_at(now, drawn, stand_in, grid_size))
            }
            None => drawn,
        };
        self.state.update_for_frame(
            now,
            ShaderSurface {
                width: frame.surface.width,
                height: frame.surface.height,
                cell_width: metrics.cell_width,
                cell_height: metrics.cell_height,
                padding_left: frame.surface.padding.left,
                padding_top: frame.surface.padding.top,
            },
            cursor,
        );
    }

    /// The chain textures for this size, recreated when it changed.
    ///
    /// # Safety
    ///
    /// The passes' context must be current.
    unsafe fn chain_for(
        &mut self,
        gl: &glow::Context,
        width: u32,
        height: u32,
    ) -> Result<ChainTextures, CellRendererError> {
        if let Some(chain) = self.chain
            && chain.width == width
            && chain.height == height
        {
            return Ok(chain);
        }
        // SAFETY: guaranteed by the caller.
        unsafe {
            if let Some(chain) = self.chain.take() {
                chain.destroy(gl);
            }
            let front = chain_texture(gl, width, height)?;
            let back = match chain_texture(gl, width, height) {
                Ok(back) => back,
                Err(error) => {
                    gl.delete_texture(front);
                    return Err(error);
                }
            };
            let chain = ChainTextures {
                front,
                back,
                width,
                height,
            };
            self.chain = Some(chain);
            Ok(chain)
        }
    }

    /// Frees every GPU object; the context must be current.
    pub(super) fn destroy(self, gl: &glow::Context) {
        delete_programs(gl, &self.programs);
        // SAFETY: the caller keeps the context current; each object is deleted once.
        unsafe {
            gl.delete_buffer(self.uniforms);
            gl.delete_sampler(self.sampler);
            gl.delete_framebuffer(self.framebuffer);
            if let Some(chain) = self.chain {
                chain.destroy(gl);
            }
        }
    }
}

impl ChainTextures {
    /// # Safety
    ///
    /// The textures' context must be current.
    unsafe fn destroy(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.delete_texture(self.front);
            gl.delete_texture(self.back);
        }
    }
}

/// Ghostty's `textureOptions` and `samplerOptions` filtering and wrapping.
const LINEAR_CLAMPED: [(u32, u32); 4] = [
    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
];

/// An sRGB RGBA texture of `width × height` with undefined contents.
///
/// # Safety
///
/// A context must be current.
unsafe fn chain_texture(
    gl: &glow::Context,
    width: u32,
    height: u32,
) -> Result<glow::Texture, CellRendererError> {
    // SAFETY: guaranteed by the caller.
    unsafe {
        let texture = gl.create_texture().map_err(CellRendererError::Create)?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        for (parameter, value) in LINEAR_CLAMPED {
            gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, gl_enum(value));
        }
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            gl_enum(glow::SRGB8_ALPHA8),
            gl_length(width),
            gl_length(height),
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        Ok(texture)
    }
}

fn delete_programs(gl: &glow::Context, programs: &[glow::Program]) {
    for program in programs {
        // SAFETY: the program was created in the current context and is deleted once.
        unsafe { gl.delete_program(*program) };
    }
}
