#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a missing context or a failed draw must abort the test"
)]

//! What the renderer leaves in the framebuffer a frame draws into: the same bytes whether its
//! texture is attached through an sRGB view, which custom shaders over linearly blended cells
//! draw into directly, or as it is, which they reach through the offscreen target; and nothing
//! of the framebuffer's earlier contents where a custom shader discards.

use glow::HasContext as _;
use mimux_gui::headless_gl::{SrgbViewedTexture, TextureViewFunction};
use mimux_terminal_renderer::{
    cells::AlphaBlending,
    opengl::{GLASS_PANES_MAX, SurfaceGeometry},
};

use super::glass_strip::{
    PANE, PANE_CORNER_RADIUS, QUADRANTS, STRIP_WIDTH, STRIPES, Scene, headless, pane, strip,
};

/// Discards the surface's left half and paints the rest from the cells.
const LEFT_DISCARDED: &str = "void mainImage(out vec4 color, in vec2 position) {
    if (position.x < iResolution.x / 2.0) { discard; }
    color = vec4(texture(iChannel0, position / iResolution.xy).rgb, 1.0);
}";

/// A texture the size of a surface and a framebuffer that draws into it, through its sRGB view
/// or as it is.
struct TextureDestination {
    textures: SrgbViewedTexture,
    draw: glow::Framebuffer,
    read: glow::Framebuffer,
    surface: SurfaceGeometry,
}

impl TextureDestination {
    fn new(
        gl: &glow::Context,
        views: TextureViewFunction,
        surface: SurfaceGeometry,
        through_view: bool,
    ) -> Self {
        let length = |value: u32| i32::try_from(value).unwrap();
        // SAFETY: the context is current; the objects are freed by `destroy`.
        unsafe {
            let textures = views
                .srgb_viewed_texture(gl, length(surface.width), length(surface.height))
                .unwrap();
            let attach = |texture| {
                let framebuffer = gl.create_framebuffer().unwrap();
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(texture),
                    0,
                );
                assert_eq!(
                    gl.check_framebuffer_status(glow::FRAMEBUFFER),
                    glow::FRAMEBUFFER_COMPLETE
                );
                framebuffer
            };
            let draw = attach(if through_view {
                textures.view
            } else {
                textures.texture
            });
            let read = attach(textures.texture);
            Self {
                textures,
                draw,
                read,
                surface,
            }
        }
    }

    /// Binds the framebuffer for drawing, filled with an opaque color the frame must replace.
    fn bind_filled(&self, gl: &glow::Context) {
        // SAFETY: the framebuffer was created in the current context.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.draw));
            gl.viewport(
                0,
                0,
                i32::try_from(self.surface.width).unwrap(),
                i32::try_from(self.surface.height).unwrap(),
            );
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.clear_color(0.2, 0.4, 0.6, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    /// The texture's bytes as it stores them, rows from the bottom up.
    fn bytes(&self, gl: &glow::Context) -> Vec<u8> {
        let SurfaceGeometry { width, height, .. } = self.surface;
        let mut bytes = vec![0; width as usize * height as usize * 4];
        // SAFETY: the framebuffer reads the texture, whose pixels the buffer holds exactly.
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.read));
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(
                0,
                0,
                i32::try_from(width).unwrap(),
                i32::try_from(height).unwrap(),
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut bytes)),
            );
        }
        bytes
    }

    fn destroy(self, gl: &glow::Context) {
        // SAFETY: the objects were created in the current context and are deleted once.
        unsafe {
            gl.delete_framebuffer(self.draw);
            gl.delete_framebuffer(self.read);
        }
        self.textures.delete(gl);
    }
}

/// Draws two frames of `shaders` over cells blending by `blending`, with the glass strip and a
/// pane, into a texture through its sRGB view and into one as it is; the bytes each holds.
fn draw_both_ways(
    headless: &mimux_gui::headless_gl::HeadlessGl,
    shaders: &[&str],
    blending: AlphaBlending,
) -> Option<[Vec<u8>; 2]> {
    let gl = headless.gl();
    let views = TextureViewFunction::load(headless.egl()).expect("OpenGL 4.3 has texture views");
    let mut scene = Scene::new(gl, shaders, blending)?;
    let glass = Some(strip(STRIP_WIDTH, 0.75));
    let mut panes = [None; GLASS_PANES_MAX];
    panes[1] = Some(pane(PANE, PANE_CORNER_RADIUS, 1.0));
    let bytes = [true, false].map(|through_view| {
        let destination = TextureDestination::new(gl, views, scene.surface, through_view);
        let mut frames = Vec::new();
        for _ in 0..2 {
            destination.bind_filled(gl);
            scene.render(glass, &panes);
            frames.push(destination.bytes(gl));
        }
        destination.destroy(gl);
        assert_eq!(
            frames[0], frames[1],
            "a second frame differs from the first"
        );
        frames.swap_remove(0)
    });
    scene.destroy();
    Some(bytes)
}

#[test]
fn a_frame_stores_the_same_bytes_through_an_srgb_view_as_into_its_texture() {
    let Some(headless) = headless() else {
        return;
    };
    let chains: [&[&str]; 3] = [&[], &[STRIPES], &[STRIPES, QUADRANTS]];
    for blending in [AlphaBlending::Native, AlphaBlending::LinearCorrected] {
        for shaders in chains {
            let Some([through_view, as_it_is]) = draw_both_ways(&headless, shaders, blending)
            else {
                return;
            };
            assert!(
                through_view
                    .chunks(4)
                    .any(|pixel| pixel != [51, 102, 153, 255]),
                "{blending:?}, {} shaders: the frame drew nothing",
                shaders.len()
            );
            assert!(
                through_view == as_it_is,
                "{blending:?}, {} shaders: the bytes differ through the sRGB view",
                shaders.len()
            );
        }
    }
}

#[test]
fn a_custom_shader_that_discards_leaves_none_of_the_framebuffers_earlier_pixels() {
    let Some(headless) = headless() else {
        return;
    };
    let gl = headless.gl();
    let views = TextureViewFunction::load(headless.egl()).expect("OpenGL 4.3 has texture views");
    for blending in [AlphaBlending::Native, AlphaBlending::LinearCorrected] {
        for through_view in [true, false] {
            let Some(mut scene) = Scene::new(gl, &[LEFT_DISCARDED], blending) else {
                return;
            };
            let destination = TextureDestination::new(gl, views, scene.surface, through_view);
            destination.bind_filled(gl);
            scene.render(None, &[None; GLASS_PANES_MAX]);
            let bytes = destination.bytes(gl);
            let row_bytes = scene.surface.width as usize * 4;
            let half = row_bytes / 2 / 4 * 4;
            for row in bytes.chunks(row_bytes) {
                assert!(
                    row[..half].iter().all(|&byte| byte == 0),
                    "{blending:?}, through its view {through_view}: a discarded pixel kept \
                     the framebuffer's color"
                );
                assert!(row[half + 4..].chunks(4).all(|pixel| pixel[3] == 255));
            }
            destination.destroy(gl);
            scene.destroy();
        }
    }
}
