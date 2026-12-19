//! Ghostty's custom shader passes: the cell passes draw into a texture, then each custom shader
//! draws a full-screen triangle that reads the previous output as `iChannel0`, the last one into
//! the picture the renderer gives it, the frame's or, while the glass moves, the [held
//! output](super::held_output). The cells' texture outlives the frame, so a frame whose cells did
//! not change runs only the shaders.
//!
//! Ported from the custom shader steps of `drawFrame` and `CustomShaderState` in Ghostty
//! 1.4.0's `src/renderer/generic.zig` and the texture, sampler, and pass options of
//! `src/renderer/OpenGL.zig` and `src/renderer/opengl/` (see `LICENSE-GHOSTTY`). The chain's
//! textures are sRGB and the passes draw into them with `GL_FRAMEBUFFER_SRGB` enabled, as in
//! Ghostty, so a shader samples linear colors when the cells blend linearly and gamma-encoded ones
//! otherwise; the last pass encodes only into a picture of linear colors.

mod background;
mod cursor_pass;

use std::time::{Duration, Instant};

use cursor_pass::CursorPass;
use glow::HasContext as _;

use super::{
    BINDING_GLOBALS, CellFrame, CellRendererError, Picture,
    draw_probe::{DrawProbe, DrawStage},
    gl_enum, gl_length, gl_size,
};
use crate::shadertoy::{
    CustomShader,
    cursor_motion::CursorMotion,
    uniforms::{ShaderSurface, ShaderUniformState, ShadertoyUniforms},
};

/// The texture unit the prelude binds `iChannel0` to.
const CHANNEL_UNIT: u32 = 0;
/// Three or more shaders alternate between two textures: one read, one written.
const INTERMEDIATES_MAX: usize = 2;

/// Custom shaders' programs, which the renderer's program cache owns, and the textures, sampler,
/// and uniforms they draw with.
pub(super) struct CustomShaderPasses {
    passes: Vec<ChainPass>,
    cursor_pass: Option<CursorPass>,
    has_background: bool,
    pub(super) background_interval: Option<Duration>,
    animation: ShaderAnimation,
    uniforms: glow::Buffer,
    sampler: glow::Sampler,
    /// Attaches the cells' texture or the chain texture a pass draws into.
    framebuffer: glow::Framebuffer,
    chain: Option<ChainTextures>,
    state: ShaderUniformState,
    /// The screen last applied to the uniforms, so each change applies once.
    screen_applied: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShaderAnimation {
    Static,
    Trail(Duration),
    Continuous,
}

impl ShaderAnimation {
    fn from_shaders(shaders: &[CustomShader]) -> Self {
        shaders
            .iter()
            .filter(|shader| shader.is_animated())
            .map(CustomShader::cursor_animation_duration)
            .fold(Self::Static, Self::with_animation)
    }

    fn with_animation(self, duration: Option<Duration>) -> Self {
        match (self, duration) {
            (Self::Continuous, _) | (_, None) => Self::Continuous,
            (Self::Static, Some(duration)) => Self::Trail(duration),
            (Self::Trail(previous), Some(duration)) => Self::Trail(previous.max(duration)),
        }
    }
}

/// One shader of the chain.
#[derive(Clone, Copy, Debug)]
struct ChainPass {
    program: glow::Program,
    /// Whether the shader may leave pixels unwritten, which the pass then clears first and
    /// blends over, as Ghostty does for every pass. Others write every pixel, so they draw
    /// without either, to the same result.
    may_discard: bool,
}

/// The textures passes read from and draw into.
#[derive(Debug)]
struct ChainTextures {
    /// What the cell passes drew, which only they write.
    cells: glow::Texture,
    /// Holds the shaders' intermediate outputs in turn: none for one shader, whose output is the
    /// target, one for two, and two for more, where a pass reads one and writes the other.
    intermediates: Vec<glow::Texture>,
    light: Option<background::Lighting>,
    width: u32,
    height: u32,
}

impl CustomShaderPasses {
    /// Passes running `programs` in order, linked from `shaders`, in the current context.
    pub(super) fn new(
        gl: &glow::Context,
        programs: Vec<glow::Program>,
        shaders: &[CustomShader],
    ) -> Result<Self, CellRendererError> {
        // SAFETY: a context is current; every object is freed if a later one fails.
        let (uniforms, sampler, framebuffer) = unsafe { Self::create_objects(gl) }?;
        let passes = programs
            .into_iter()
            .zip(shaders)
            .map(|(program, shader)| ChainPass {
                program,
                may_discard: shader.may_discard(),
            })
            .collect();
        Ok(Self {
            passes,
            cursor_pass: CursorPass::new(gl, shaders),
            has_background: shaders.first().is_some_and(|shader| shader.background),
            background_interval: None,
            animation: ShaderAnimation::from_shaders(shaders),
            uniforms,
            sampler,
            framebuffer,
            chain: None,
            state: ShaderUniformState::new(),
            screen_applied: None,
        })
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
        match self.animation {
            ShaderAnimation::Static => false,
            ShaderAnimation::Continuous => true,
            ShaderAnimation::Trail(duration) => {
                self.state.uniforms().cursor_animation_active(duration)
            }
        }
    }

    /// Binds the framebuffer the cell passes draw into: the cells' texture, sized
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
            let cells = self.cells_texture_for(gl, width, height)?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(cells),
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

    /// Updates the uniforms for `frame` at `now`, with the cursor `cursor_motion` moves in place
    /// of the drawn one, and runs every shader over the cells' texture, the last one into
    /// `picture`, with `full_screen_vertices` bound, telling `probe` as each pass ends.
    ///
    /// # Safety
    ///
    /// The passes' context must be current, and the cell passes must have drawn into
    /// [`Self::bind_cell_target`] at this frame's size.
    pub(super) unsafe fn draw<P: DrawProbe + ?Sized>(
        &mut self,
        gl: &glow::Context,
        frame: &CellFrame<'_>,
        (cursor_motion, now): (Option<&mut CursorMotion>, Instant),
        picture: Picture,
        full_screen_vertices: glow::VertexArray,
        probe: &mut P,
    ) {
        self.update_uniforms(frame, cursor_motion, now);
        let last = self.passes.len().saturating_sub(1);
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
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.bind_vertex_array(Some(full_screen_vertices));
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, BINDING_GLOBALS, Some(self.uniforms));
            gl.active_texture(glow::TEXTURE0 + CHANNEL_UNIT);
            gl.bind_sampler(CHANNEL_UNIT, Some(self.sampler));
            let cached = self.prepare_background(gl, now);
            let Some(chain) = self.chain.as_ref() else {
                return;
            };
            let mut input = chain.cells;
            for (index, pass) in self.passes.iter().enumerate() {
                let output =
                    (index != last).then(|| chain.intermediates[index % INTERMEDIATES_MAX]);
                if let Some(output) = output {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
                    gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(output),
                        0,
                    );
                } else {
                    picture.bind_for_drawing(gl);
                }
                if pass.may_discard {
                    gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                    gl.enable(glow::BLEND);
                } else {
                    gl.disable(glow::BLEND);
                }
                gl.bind_texture(glow::TEXTURE_2D, Some(input));
                if index == last
                    && let Some(cursor) = &self.cursor_pass
                {
                    cursor.draw(
                        gl,
                        self.state.uniforms(),
                        pass.program,
                        [chain.width, chain.height],
                    );
                } else {
                    gl.use_program(Some(pass.program));
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                }
                if cached && index == 0 {
                    self.finish_background(gl);
                }
                input = output.unwrap_or(input);
                probe.stage_ended(gl, DrawStage::CustomShaderDrawn { pass: index });
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_sampler(CHANNEL_UNIT, None);
        }
    }

    fn update_uniforms(
        &mut self,
        frame: &CellFrame<'_>,
        cursor_motion: Option<&mut CursorMotion>,
        now: Instant,
    ) {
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
        let [cell_width, cell_height] = frame.display_cell();
        self.state.update_for_frame(
            now,
            ShaderSurface {
                glyph_scale: frame.glyph_scale(),
                width: frame.surface.width,
                height: frame.surface.height,
                cell_width,
                cell_height,
                padding_left: frame.surface.padding.left,
                padding_top: frame.surface.padding.top,
            },
            cursor,
        );
    }

    /// # Safety
    ///
    /// The passes' context must be current.
    pub(super) unsafe fn release_textures(&mut self, gl: &glow::Context) {
        if let Some(chain) = self.chain.take() {
            // Binding the framebuffer lets deletion detach its last chain texture.
            // SAFETY: guaranteed by the caller.
            unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
                chain.destroy(gl);
            }
        }
    }

    /// The cells' texture for this size, with the rest of the chain, recreated when it changed.
    ///
    /// # Safety
    ///
    /// The passes' context must be current.
    unsafe fn cells_texture_for(
        &mut self,
        gl: &glow::Context,
        width: u32,
        height: u32,
    ) -> Result<glow::Texture, CellRendererError> {
        if let Some(chain) = &self.chain
            && chain.width == width
            && chain.height == height
        {
            return Ok(chain.cells);
        }
        let intermediates = self.passes.len().saturating_sub(1).min(INTERMEDIATES_MAX);
        // SAFETY: guaranteed by the caller.
        unsafe {
            self.release_textures(gl);
            let chain = ChainTextures::new(gl, width, height, intermediates)?;
            let cells = chain.cells;
            self.chain = Some(chain);
            Ok(cells)
        }
    }

    /// Frees every GPU object but the programs, which the program cache owns; the context must be
    /// current.
    pub(super) fn destroy(self, gl: &glow::Context) {
        // SAFETY: the caller keeps the context current; each object is deleted once.
        unsafe {
            gl.delete_buffer(self.uniforms);
            gl.delete_sampler(self.sampler);
            if let Some(cursor) = self.cursor_pass {
                gl.delete_program(cursor.copy);
            }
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
    /// A context must be current.
    unsafe fn new(
        gl: &glow::Context,
        width: u32,
        height: u32,
        intermediates: usize,
    ) -> Result<Self, CellRendererError> {
        // SAFETY: guaranteed by the caller; textures made so far are freed on failure.
        unsafe {
            let cells = chain_texture(gl, width, height)?;
            let mut chain = Self {
                cells,
                intermediates: Vec::with_capacity(intermediates),
                light: None,
                width,
                height,
            };
            for _ in 0..intermediates {
                match chain_texture(gl, width, height) {
                    Ok(texture) => chain.intermediates.push(texture),
                    Err(error) => {
                        chain.destroy(gl);
                        return Err(error);
                    }
                }
            }
            Ok(chain)
        }
    }

    /// # Safety
    ///
    /// The textures' context must be current.
    unsafe fn destroy(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.delete_texture(self.cells);
            if let Some(light) = self.light {
                light.destroy(gl);
            }
            for texture in self.intermediates {
                gl.delete_texture(texture);
            }
        }
    }
}

/// Ghostty's `textureOptions` and `samplerOptions` filtering and wrapping.
pub(super) const LINEAR_CLAMPED: [(u32, u32); 4] = [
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
    unsafe { rgba_texture(gl, width, height, glow::SRGB8_ALPHA8) }
}

/// An RGBA texture of `width × height` in `internal_format`, filtered and wrapped as
/// [`LINEAR_CLAMPED`], with undefined contents.
///
/// # Safety
///
/// A context must be current.
pub(super) unsafe fn rgba_texture(
    gl: &glow::Context,
    width: u32,
    height: u32,
    internal_format: u32,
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
            gl_enum(internal_format),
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

#[cfg(test)]
mod animation_tests {
    use super::*;

    #[test]
    fn the_longest_animation_keeps_the_stack_running_in_either_order() {
        let short = Duration::from_millis(100);
        let long = Duration::from_millis(500);
        for (first, second) in [(short, long), (long, short)] {
            let animation = ShaderAnimation::Static
                .with_animation(Some(first))
                .with_animation(Some(second));
            assert_eq!(animation, ShaderAnimation::Trail(long));
            assert_eq!(animation.with_animation(None), ShaderAnimation::Continuous);
            assert_eq!(
                ShaderAnimation::Continuous.with_animation(Some(first)),
                ShaderAnimation::Continuous
            );
        }
    }
}
