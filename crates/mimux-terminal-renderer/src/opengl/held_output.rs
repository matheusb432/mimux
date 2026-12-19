//! The custom shaders' output held between their frames while a frame's glass moves.
//!
//! A frame whose glass differs from the frame before's, as each step of a panel's fade or slide
//! does, runs the shaders into a texture the renderer keeps, copies that texture into its picture,
//! and blurs its glass from it. A later frame whose glass still moves, whose shaders' clock holds,
//! and whose shaders read nothing new copies the kept texture into its picture instead of running
//! every shader, and blurs again only the glass slots whose area or blur changed. A frame whose
//! glass rests and whose shaders advance draws straight into its picture. The renderer releases
//! stale storage on the next such frame, or immediately when the glass disappears.

use glow::HasContext as _;

use super::{
    CellPassInputs, CellRendererError, Picture, SurfaceGeometry, custom_shaders, gl_length,
};

/// Whether a frame advances the custom shaders' clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShaderClock {
    /// The shaders run at the frame's time, as for a frame their pacing asks for, or any frame of
    /// a caller that does not pace them.
    Advance,
    /// The frame shows the shaders' held output when they read nothing new since it was drawn, as
    /// a frame drawn for moving glass between the shaders' own frames does, and runs them
    /// otherwise.
    Hold,
}

/// What a frame showed of its custom shaders.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustomShaderOutput {
    /// The shaders ran at the frame's time, or the frame has none.
    Drawn,
    /// The frame showed the output the shaders drew for an earlier frame.
    Held,
}

/// What a frame's custom shaders read besides its time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ShaderInputs {
    /// What the shaders' cells texture shows.
    pub(super) cells: CellPassInputs,
    /// The screen whose colors and cursor the uniforms follow.
    pub(super) screen: Option<(u64, u64)>,
    pub(super) focused: bool,
    pub(super) surface: SurfaceGeometry,
}

/// How a frame's glass compares with the glass of the frame drawn before it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GlassMotion {
    /// The frame blurs no glass.
    Absent,
    /// The frame blurs the glass the frame before it blurred.
    Resting,
    /// The frame's glass differs from the frame before's, as while it fades or slides.
    Moving,
}

/// Where a frame's custom shader output comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ShaderOutputPlan {
    /// Copy the held output, which shows what the frame's shaders would draw but for their clock.
    CopyHeld,
    /// Run the shaders into the held output, then copy it.
    RunIntoHeld,
    /// Run the shaders into the frame's picture.
    RunIntoPicture,
}

/// Where the output of a frame whose shaders read `inputs` comes from, while the held output shows
/// `held`: `None` for stale output, and `inputs` `None` for a frame no held output can stand
/// for, as one whose cursor a preview's motion moves.
pub(super) fn shader_output_plan(
    held: Option<&ShaderInputs>,
    inputs: Option<&ShaderInputs>,
    clock: ShaderClock,
    glass: GlassMotion,
) -> ShaderOutputPlan {
    let held_serves = clock == ShaderClock::Hold && inputs.is_some() && held == inputs;
    match glass {
        GlassMotion::Absent => ShaderOutputPlan::RunIntoPicture,
        _ if held_serves => ShaderOutputPlan::CopyHeld,
        GlassMotion::Moving => ShaderOutputPlan::RunIntoHeld,
        GlassMotion::Resting => ShaderOutputPlan::RunIntoPicture,
    }
}

/// Names one drawing of the held output, unique over the renderer's life, so a glass slot can tell
/// that its blur was taken from the output it would blur now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct HeldRevision(u64);

/// The held output as a picture to read, and the drawing it shows.
#[derive(Clone, Copy, Debug)]
pub(super) struct HeldPicture {
    pub(super) picture: Picture,
    pub(super) revision: HeldRevision,
}

/// The custom shaders' output kept for frames that move the glass.
pub(super) struct HeldShaderOutput {
    storage: Option<HeldStorage>,
    /// The latest drawing into the storage, counting across storages.
    revision: HeldRevision,
}

/// The texture holding the output, sized and encoded as the pictures it is copied into.
struct HeldStorage {
    texture: glow::Texture,
    /// Attaches the texture.
    framebuffer: glow::Framebuffer,
    width: u32,
    height: u32,
    linear: bool,
    /// What the texture shows while it is current.
    shows: Option<ShaderInputs>,
}

impl HeldShaderOutput {
    pub(super) const fn new() -> Self {
        Self {
            storage: None,
            revision: HeldRevision(0),
        }
    }

    /// Where the output of a frame whose shaders read `inputs` comes from; see
    /// [`shader_output_plan`].
    pub(super) fn plan(
        &self,
        inputs: Option<&ShaderInputs>,
        clock: ShaderClock,
        glass: GlassMotion,
    ) -> ShaderOutputPlan {
        let held = self
            .storage
            .as_ref()
            .and_then(|storage| storage.shows.as_ref());
        shader_output_plan(held, inputs, clock, glass)
    }

    /// The current output, unless it is stale.
    pub(super) fn current(&self) -> Option<HeldPicture> {
        let storage = self.storage.as_ref()?;
        storage.shows?;
        Some(HeldPicture {
            picture: storage.picture(),
            revision: self.revision,
        })
    }

    /// A new drawing of the output for the shaders to draw into, sized and encoded as `picture`,
    /// which shows `inputs` from now on, or inputs no later frame can match with `None`.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current.
    pub(super) unsafe fn redraw(
        &mut self,
        gl: &glow::Context,
        picture: Picture,
        inputs: Option<&ShaderInputs>,
    ) -> Result<HeldPicture, CellRendererError> {
        let storage = match self.storage.take() {
            Some(storage)
                if storage.width == picture.width
                    && storage.height == picture.height
                    && storage.linear == picture.linear =>
            {
                storage
            }
            stale => {
                // SAFETY: guaranteed by the caller.
                unsafe {
                    if let Some(stale) = stale {
                        stale.destroy(gl);
                    }
                    HeldStorage::new(gl, picture.width, picture.height, picture.linear)?
                }
            }
        };
        let storage = self.storage.insert(storage);
        storage.shows = inputs.copied();
        self.revision = HeldRevision(self.revision.0.wrapping_add(1));
        Ok(HeldPicture {
            picture: storage.picture(),
            revision: self.revision,
        })
    }

    /// Marks the output stale, as once the shaders drew a frame elsewhere.
    pub(super) fn forget(&mut self) {
        if let Some(storage) = self.storage.as_mut() {
            storage.shows = None;
        }
    }

    /// Copies `held`, the output, into `picture` unchanged.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current, and `picture` sized as `held`.
    pub(super) unsafe fn copy_into(gl: &glow::Context, held: HeldPicture, picture: Picture) {
        let (width, height) = (gl_length(picture.width), gl_length(picture.height));
        // SAFETY: guaranteed by the caller.
        unsafe {
            // Both hold the same encoding, so the bytes copy as they are.
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, held.picture.framebuffer);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, picture.framebuffer);
            gl.blit_framebuffer(
                0,
                0,
                width,
                height,
                0,
                0,
                width,
                height,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
        }
    }

    /// Frees the texture, as while frames draw no glass.
    ///
    /// # Safety
    ///
    /// The renderer's context must be current.
    pub(super) unsafe fn release(&mut self, gl: &glow::Context) {
        if let Some(storage) = self.storage.take() {
            // SAFETY: guaranteed by the caller.
            unsafe { storage.destroy(gl) };
        }
    }

    /// Frees every GPU object; the renderer's context must be current.
    pub(super) fn destroy(mut self, gl: &glow::Context) {
        // SAFETY: the caller keeps the context current.
        unsafe { self.release(gl) };
    }
}

impl HeldStorage {
    /// # Safety
    ///
    /// A context must be current.
    unsafe fn new(
        gl: &glow::Context,
        width: u32,
        height: u32,
        linear: bool,
    ) -> Result<Self, CellRendererError> {
        let format = if linear {
            glow::SRGB8_ALPHA8
        } else {
            glow::RGBA8
        };
        // SAFETY: guaranteed by the caller; the texture is freed on failure.
        unsafe {
            let texture = custom_shaders::rgba_texture(gl, width, height, format)?;
            let framebuffer = match gl.create_framebuffer() {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    gl.delete_texture(texture);
                    return Err(CellRendererError::Create(error));
                }
            };
            let storage = Self {
                texture,
                framebuffer,
                width,
                height,
                linear,
                shows: None,
            };
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            let status = gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                storage.destroy(gl);
                return Err(CellRendererError::Framebuffer { status });
            }
            Ok(storage)
        }
    }

    const fn picture(&self) -> Picture {
        Picture {
            framebuffer: Some(self.framebuffer),
            width: self.width,
            height: self.height,
            linear: self.linear,
        }
    }

    /// # Safety
    ///
    /// The storage's context must be current.
    unsafe fn destroy(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_texture(self.texture);
        }
    }
}

#[cfg(test)]
mod tests {
    use bytemuck::Zeroable as _;

    use super::*;
    use crate::opengl::{Globals, SurfacePadding};

    fn inputs(cells_revision: u64) -> ShaderInputs {
        ShaderInputs {
            cells: CellPassInputs {
                cells: (1, cells_revision),
                atlases: [None; 2],
                globals: Globals::zeroed(),
            },
            screen: Some((1, 1)),
            focused: true,
            surface: SurfaceGeometry {
                width: 800,
                height: 600,
                padding: SurfacePadding::default(),
            },
        }
    }

    const MOVING_OR_RESTING: [GlassMotion; 2] = [GlassMotion::Moving, GlassMotion::Resting];

    #[test]
    fn a_frame_that_holds_the_clock_copies_output_showing_what_its_shaders_read() {
        let read = inputs(1);
        for glass in MOVING_OR_RESTING {
            assert_eq!(
                shader_output_plan(Some(&read), Some(&read), ShaderClock::Hold, glass),
                ShaderOutputPlan::CopyHeld,
                "{glass:?}"
            );
        }
    }

    #[test]
    fn moving_glass_runs_the_shaders_into_the_held_output_when_it_cannot_copy_it() {
        let (held, read) = (inputs(1), inputs(2));
        for (held, read, clock) in [
            (Some(&held), Some(&read), ShaderClock::Hold),
            (Some(&read), Some(&read), ShaderClock::Advance),
            (None, Some(&read), ShaderClock::Hold),
            (Some(&read), None, ShaderClock::Hold),
            (None, None, ShaderClock::Hold),
        ] {
            assert_eq!(
                shader_output_plan(held, read, clock, GlassMotion::Moving),
                ShaderOutputPlan::RunIntoHeld,
                "held {held:?}, read {read:?}, {clock:?}"
            );
        }
    }

    #[test]
    fn resting_glass_runs_the_shaders_into_the_picture_when_it_cannot_copy_the_held_output() {
        let (held, read) = (inputs(1), inputs(2));
        for (held, read, clock) in [
            (Some(&held), Some(&read), ShaderClock::Hold),
            (Some(&read), Some(&read), ShaderClock::Advance),
            (None, Some(&read), ShaderClock::Hold),
            (Some(&read), None, ShaderClock::Hold),
        ] {
            assert_eq!(
                shader_output_plan(held, read, clock, GlassMotion::Resting),
                ShaderOutputPlan::RunIntoPicture,
                "held {held:?}, read {read:?}, {clock:?}"
            );
        }
    }

    #[test]
    fn a_frame_without_glass_runs_the_shaders_into_the_picture() {
        let read = inputs(1);
        for clock in [ShaderClock::Hold, ShaderClock::Advance] {
            assert_eq!(
                shader_output_plan(Some(&read), Some(&read), clock, GlassMotion::Absent),
                ShaderOutputPlan::RunIntoPicture,
                "{clock:?}"
            );
        }
    }

    #[test]
    fn any_input_the_shaders_read_keeps_the_held_output_from_standing_in() {
        let held = inputs(1);
        let mut other_tab = inputs(1);
        other_tab.cells.cells = (2, 1);
        let mut screen = inputs(1);
        screen.screen = Some((1, 2));
        let mut focused = inputs(1);
        focused.focused = false;
        let mut resized = inputs(1);
        resized.surface.width = 801;
        let mut padded = inputs(1);
        padded.surface.padding.left = 4;
        let mut globals = inputs(1);
        globals.cells.globals.cursor_position = [3, 4];
        for read in [
            inputs(2),
            other_tab,
            screen,
            focused,
            resized,
            padded,
            globals,
        ] {
            assert_eq!(
                shader_output_plan(
                    Some(&held),
                    Some(&read),
                    ShaderClock::Hold,
                    GlassMotion::Moving
                ),
                ShaderOutputPlan::RunIntoHeld,
                "{read:?}"
            );
        }
    }
}
