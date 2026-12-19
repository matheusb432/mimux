//! A final cursor effect may declare that outside a bounded area it samples the
//! input unchanged. Keep that sample in a separate cheap pass so fragments outside
//! the area avoid the full program's register footprint.

use glow::HasContext as _;

use super::super::{gl_length, shaders};
use crate::shadertoy::{CursorRegion, CustomShader, uniforms::ShadertoyUniforms};

// Sampling through the chain's sampler keeps the sRGB conversion of the original
// shader, including when the destination itself does not encode to sRGB.
const COPY: &str = "#version 430 core
layout(binding = 0) uniform sampler2D source;
layout(location = 0) out vec4 color;
void main() {
    color = textureLod(source, gl_FragCoord.xy / vec2(textureSize(source, 0)), 0.0);
}";

pub(super) struct CursorPass {
    pub(super) copy: glow::Program,
    region: CursorRegion,
}

impl CursorPass {
    pub(super) fn new(gl: &glow::Context, stack: &[CustomShader]) -> Option<Self> {
        let region = stack.last()?.cursor_region()?;
        let copy = shaders::link_custom(gl, stack.len(), COPY, false).ok()?;
        Some(Self { copy, region })
    }

    /// # Safety
    ///
    /// The chain's context must be current with its input bound and its full picture scissored.
    pub(super) unsafe fn draw(
        &self,
        gl: &glow::Context,
        uniforms: &ShadertoyUniforms,
        effect: glow::Program,
        size: [u32; 2],
    ) {
        let [width, height] = size.map(gl_length);
        let bounds = cursor_bounds(uniforms, self.region);
        // SAFETY: guaranteed by the caller.
        unsafe {
            if bounds != Some([0, 0, width, height]) {
                gl.use_program(Some(self.copy));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            if let Some([x, y, w, h]) = bounds {
                gl.scissor(x, y, w, h);
                gl.use_program(Some(effect));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.scissor(0, 0, width, height);
            }
        }
    }
}

fn cursor_bounds(uniforms: &ShadertoyUniforms, region: CursorRegion) -> Option<[i32; 4]> {
    let [x, y, w, h] = uniforms.current_cursor;
    if uniforms.cursor_visible == 0 || w.min(h) <= 0.0 {
        return None;
    }
    let [px, py, pw, ph] = uniforms.previous_cursor;
    let (left, bottom, right, top, margin) = match region {
        CursorRegion::Trail(duration) => {
            if !uniforms.cursor_animation_active(duration) {
                return None;
            }
            let reach = ((x - px) + (w - pw) * 0.5).hypot((y - py) - (h - ph) * 0.5);
            (x, y - h, x + w, y, reach)
        }
        CursorRegion::Local { margin_cells } => {
            let margin = f32::from(margin_cells) * w.max(h).max(8.0);
            if pw.min(ph) > 0.0 {
                (
                    x.min(px),
                    (y - h).min(py - ph),
                    (x + w).max(px + pw),
                    y.max(py),
                    margin,
                )
            } else {
                (x, y - h, x + w, y, margin)
            }
        }
    };
    // Pad by a pixel for floating-point rounding at the shader's boundary.
    let margin = margin + 1.0;
    let [width, height, _] = uniforms.resolution;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "outward rounding to pixel edges within the viewport"
    )]
    let [x0, y0, x1, y1] = [
        (left - margin).max(0.0).floor(),
        (bottom - margin).max(0.0).floor(),
        (right + margin).min(width).ceil(),
        (top + margin).min(height).ceil(),
    ]
    .map(|edge| edge as i32);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bytemuck::Zeroable as _;

    use super::*;

    #[test]
    fn trail_covers_diagonal_reach_and_stops_at_expiry() {
        let mut uniforms = ShadertoyUniforms::zeroed();
        uniforms.resolution = [500.0, 300.0, 1.0];
        uniforms.cursor_visible = 1;
        uniforms.current_cursor = [150.0, 120.0, 10.0, 20.0];
        uniforms.previous_cursor = [120.0, 160.0, 10.0, 20.0];
        let region = CursorRegion::Trail(Duration::from_millis(500));
        assert_eq!(cursor_bounds(&uniforms, region), Some([99, 49, 112, 122]));
        uniforms.time = 0.5;
        assert_eq!(cursor_bounds(&uniforms, region), None);
    }

    #[test]
    fn local_effect_spans_both_endpoints_and_clips_to_viewport() {
        let mut uniforms = ShadertoyUniforms::zeroed();
        uniforms.resolution = [500.0, 300.0, 1.0];
        uniforms.cursor_visible = 1;
        uniforms.current_cursor = [150.0, 120.0, 10.0, 20.0];
        uniforms.previous_cursor = [490.0, 300.0, 10.0, 20.0];
        let region = CursorRegion::Local { margin_cells: 2 };
        assert_eq!(cursor_bounds(&uniforms, region), Some([109, 59, 391, 241]));
        uniforms.cursor_visible = 0;
        assert_eq!(cursor_bounds(&uniforms, region), None);
    }
}
