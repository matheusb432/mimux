//! A landscape can separate its time-dependent light from the current text and cursor.
//! The texture lives with the chain, so resizing or pausing discards its contents.

use std::time::{Duration, Instant};

use glow::HasContext as _;

use super::{CustomShaderPasses, rgba_texture};
use crate::shadertoy::uniforms::ShadertoyUniforms;

const LIGHT_UNIT: u32 = 2;

#[derive(Debug)]
pub(super) struct Lighting {
    texture: glow::Texture,
    updated: Instant,
}

impl Lighting {
    /// # Safety
    ///
    /// The passes' context must be current.
    pub(super) unsafe fn destroy(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe { gl.delete_texture(self.texture) }
    }
}

impl CustomShaderPasses {
    /// # Safety
    ///
    /// The passes' context is current. The caller bound the full screen triangle
    /// and uniforms, and will bind a different draw target before sampling the light.
    pub(super) unsafe fn prepare_background(&mut self, gl: &glow::Context, now: Instant) -> bool {
        let Some(chain) = self.chain.as_mut() else {
            return false;
        };
        let Some(interval) = self.background_interval.filter(|_| self.has_background) else {
            if let Some(light) = chain.light.take() {
                // SAFETY: guaranteed by the caller.
                unsafe { light.destroy(gl) };
            }
            return false;
        };
        // SAFETY: guaranteed by the caller. The light has the same dimensions as the chain.
        unsafe {
            let ready = chain
                .light
                .as_ref()
                .is_some_and(|light| light.fresh(now, interval));
            if !ready {
                let texture = match chain.light.take() {
                    Some(light) => light.texture,
                    None => match rgba_texture(gl, chain.width, chain.height, glow::RGB10_A2) {
                        Ok(texture) => texture,
                        Err(_) => return false,
                    },
                };
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(texture),
                    0,
                );
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    gl.delete_texture(texture);
                    return false;
                }
                gl.disable(glow::BLEND);
                gl.use_program(Some(self.passes[0].program));
                gl.active_texture(glow::TEXTURE0 + LIGHT_UNIT);
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(chain.cells));
                set_mode(gl, self.uniforms, self.state.uniforms(), -1.0);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                chain.light = Some(Lighting {
                    texture,
                    updated: now,
                });
            }
            gl.active_texture(glow::TEXTURE0 + LIGHT_UNIT);
            gl.bind_texture(
                glow::TEXTURE_2D,
                chain.light.as_ref().map(|light| light.texture),
            );
            gl.active_texture(glow::TEXTURE0);
            set_mode(
                gl,
                self.uniforms,
                self.state.uniforms(),
                self.state.uniforms().resolution[0],
            );
        }
        true
    }

    /// # Safety
    ///
    /// The passes' context must be current.
    pub(super) unsafe fn finish_background(&self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.active_texture(glow::TEXTURE0 + LIGHT_UNIT);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            set_mode(gl, self.uniforms, self.state.uniforms(), 0.0);
        }
    }
}

impl Lighting {
    fn fresh(&self, now: Instant, interval: Duration) -> bool {
        now.saturating_duration_since(self.updated) < interval
    }
}

/// The sign of the unused second channel's width selects lighting, composition or
/// ordinary rendering. Restore it before running any subsequent shader.
///
/// # Safety
///
/// The passes' context must be current and the buffer must hold the frame's uniforms.
unsafe fn set_mode(
    gl: &glow::Context,
    buffer: glow::Buffer,
    uniforms: &ShadertoyUniforms,
    width: f32,
) {
    let mut values = *uniforms;
    values.channel_resolution[1][0] = width;
    // SAFETY: guaranteed by the caller.
    unsafe {
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytemuck::bytes_of(&values));
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
    }
}
