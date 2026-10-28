//! Kitty graphics images, drawn as Ghostty 1.4.0's `src/renderer/image.zig` draws them: one quad
//! per placement within its layer, textured with the image's pixels.
//!
//! Textures belong to the terminal whose [`TerminalCells`] placed them. A terminal keeps a texture
//! only while its last drawn frame places the image, at the generation that frame showed, so its
//! GPU memory stays within the images it shows; [`ImagePass::retain`] frees the textures of
//! terminals that are gone.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glow::HasContext as _;

use super::{CellRendererError, GrowableBuffer, gl_enum, gl_length, gl_size};
use crate::{cells::TerminalCells, images::ImageLayer};

/// Ghostty's `Image` shader input: one instance per placement.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct ImageInstance {
    grid_position: [f32; 2],
    cell_offset: [f32; 2],
    source_rect: [f32; 4],
    dest_size: [f32; 2],
}

#[derive(Clone, Copy)]
struct ImageTexture {
    texture: glow::Texture,
    generation: u64,
}

/// A placement the prepared frame draws: its layer, texture, and instance.
#[derive(Clone, Copy)]
struct DrawnPlacement {
    layer: ImageLayer,
    texture: glow::Texture,
    instance: u32,
}

pub(super) struct ImagePass {
    vertices: glow::VertexArray,
    instances: GrowableBuffer,
    /// Keyed by the owning cells' identity and the image's ID.
    textures: HashMap<(u64, u32), ImageTexture>,
    drawn: Vec<DrawnPlacement>,
}

impl ImagePass {
    /// # Safety
    ///
    /// A GL 4.3 core context must be current.
    pub(super) unsafe fn new(gl: &glow::Context) -> Result<Self, CellRendererError> {
        // SAFETY: guaranteed by the caller; the vertex array is freed if the buffer fails.
        unsafe {
            let vertices = gl
                .create_vertex_array()
                .map_err(CellRendererError::Create)?;
            let buffer = match gl.create_buffer() {
                Ok(buffer) => buffer,
                Err(error) => {
                    gl.delete_vertex_array(vertices);
                    return Err(CellRendererError::Create(error));
                }
            };
            gl.bind_vertex_array(Some(vertices));
            describe_image_instance(gl);
            gl.bind_vertex_array(None);
            Ok(Self {
                vertices,
                instances: GrowableBuffer::new(buffer),
                textures: HashMap::new(),
                drawn: Vec::new(),
            })
        }
    }

    /// Uploads the textures `cells` places that are missing or stale, frees those it no longer
    /// places, and uploads its placements.
    ///
    /// # Safety
    ///
    /// The pass's context must be current.
    pub(super) unsafe fn prepare(&mut self, gl: &glow::Context, cells: &TerminalCells) {
        let owner = cells.identity();
        let images = cells.images();
        // SAFETY: guaranteed by the caller; each texture was created in this context.
        unsafe {
            self.textures.retain(|&(texture_owner, image), texture| {
                let keep = texture_owner != owner || images.pixels.contains_key(&image);
                if !keep {
                    gl.delete_texture(texture.texture);
                }
                keep
            });
            for (&image, pixels) in &images.pixels {
                let current = self.textures.get(&(owner, image));
                if current.is_some_and(|texture| texture.generation == pixels.generation) {
                    continue;
                }
                let texture = match current {
                    Some(texture) => texture.texture,
                    None => match gl.create_texture() {
                        Ok(texture) => texture,
                        Err(error) => {
                            tracing::warn!(%error, image, "creating an image texture failed");
                            continue;
                        }
                    },
                };
                upload(gl, texture, pixels);
                self.textures.insert(
                    (owner, image),
                    ImageTexture {
                        texture,
                        generation: pixels.generation,
                    },
                );
            }
        }
        self.drawn.clear();
        let mut instances = Vec::with_capacity(images.placements.len());
        for placement in &images.placements {
            let Some(texture) = self.textures.get(&(owner, placement.image)) else {
                continue;
            };
            let float = |value: u32| f32_from(i64::from(value));
            self.drawn.push(DrawnPlacement {
                layer: placement.layer,
                texture: texture.texture,
                instance: u32::try_from(instances.len()).unwrap_or(u32::MAX),
            });
            let [left, top, width, height] = placement.source;
            instances.push(ImageInstance {
                grid_position: placement.cell.map(|value| f32_from(i64::from(value))),
                cell_offset: placement.cell_offset.map(float),
                source_rect: [float(left), float(top), float(width), float(height)],
                dest_size: placement.size.map(float),
            });
        }
        if !instances.is_empty() {
            // SAFETY: guaranteed by the caller.
            unsafe {
                self.instances
                    .sync(gl, [bytemuck::cast_slice(&instances)].into_iter());
            }
        }
    }

    /// Draws the prepared placements of `layer` in order with `program`, whose blending the
    /// caller set up.
    ///
    /// # Safety
    ///
    /// The pass's context must be current with the frame's uniforms bound.
    pub(super) unsafe fn draw(
        &self,
        gl: &glow::Context,
        program: glow::Program,
        layer: ImageLayer,
    ) {
        let mut placements = self
            .drawn
            .iter()
            .filter(|drawn| drawn.layer == layer)
            .peekable();
        if placements.peek().is_none() {
            return;
        }
        // SAFETY: guaranteed by the caller; the buffer holds every prepared instance.
        unsafe {
            gl.use_program(Some(program));
            gl.bind_vertex_array(Some(self.vertices));
            gl.bind_vertex_buffer(
                0,
                Some(self.instances.buffer),
                0,
                gl_size(size_of::<ImageInstance>()),
            );
            gl.active_texture(glow::TEXTURE0);
            for drawn in placements {
                gl.bind_texture(glow::TEXTURE_2D, Some(drawn.texture));
                gl.draw_arrays_instanced_base_instance(
                    glow::TRIANGLE_STRIP,
                    0,
                    4,
                    1,
                    drawn.instance,
                );
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    /// Frees the textures of every terminal whose cells `live` no longer names.
    ///
    /// # Safety
    ///
    /// The pass's context must be current.
    pub(super) unsafe fn retain(&mut self, gl: &glow::Context, live: impl Fn(u64) -> bool) {
        self.textures.retain(|&(owner, _), texture| {
            let keep = live(owner);
            if !keep {
                // SAFETY: guaranteed by the caller; the texture was created in this context.
                unsafe { gl.delete_texture(texture.texture) };
            }
            keep
        });
    }

    pub(super) fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// # Safety
    ///
    /// The pass's context must be current.
    pub(super) unsafe fn destroy(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller; each object is deleted once.
        unsafe {
            for texture in self.textures.into_values() {
                gl.delete_texture(texture.texture);
            }
            gl.delete_buffer(self.instances.buffer);
            gl.delete_vertex_array(self.vertices);
        }
    }
}

/// Replaces `texture`'s contents with `pixels`, as Ghostty's `imageTextureOptions` sets up an
/// image texture: sRGB, linearly filtered, clamped to its edges.
///
/// # Safety
///
/// The texture's context must be current.
unsafe fn upload(gl: &glow::Context, texture: glow::Texture, pixels: &crate::images::ImagePixels) {
    // SAFETY: guaranteed by the caller; the pixels hold `width × height` RGBA values.
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        for (parameter, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, gl_enum(value));
        }
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            gl_enum(glow::SRGB8_ALPHA8),
            gl_length(pixels.width),
            gl_length(pixels.height),
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(&pixels.rgba)),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}

/// Declares the `image` vertex attributes for [`ImageInstance`] instances on binding 0.
///
/// # Safety
///
/// A context must be current with the image vertex array bound.
unsafe fn describe_image_instance(gl: &glow::Context) {
    let attributes: [(i32, usize); 4] = [
        (2, std::mem::offset_of!(ImageInstance, grid_position)),
        (2, std::mem::offset_of!(ImageInstance, cell_offset)),
        (4, std::mem::offset_of!(ImageInstance, source_rect)),
        (2, std::mem::offset_of!(ImageInstance, dest_size)),
    ];
    // SAFETY: guaranteed by the caller.
    unsafe {
        for (index, (size, offset)) in (0_u32..).zip(attributes) {
            gl.enable_vertex_attrib_array(index);
            gl.vertex_attrib_binding(index, 0);
            gl.vertex_attrib_format_f32(
                index,
                size,
                glow::FLOAT,
                false,
                u32::try_from(offset).unwrap_or(0),
            );
        }
        gl.vertex_binding_divisor(0, 1);
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "placement coordinates and sizes are far below 2^24"
)]
fn f32_from(value: i64) -> f32 {
    value as f32
}
