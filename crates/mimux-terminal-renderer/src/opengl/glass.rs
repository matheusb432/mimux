//! The glass strip and panes: after the custom shaders, a frame blurs a strip along the surface's
//! left edge and up to [`GLASS_PANES_MAX`] rounded panes anywhere on it, so glass drawn over them,
//! as over mimux-gui's Agents column, its top bar, its in-window panels, and the cards over its
//! terminal, shows a frosted picture of what the shaders drew there.
//!
//! A frame blurs its strip as a pane over the strip with square corners. A pane, with the blur's
//! reach around it so its edges blur what lies there, is copied out of the picture at half and then
//! quarter size; Kawase passes blur the quarter-size copy, and the composite stretches the result
//! back over the pane, so each pixel shows the blur of what lay beneath it, and leaves the sharp
//! picture beyond the pane's rounded corners. Every pane is copied and blurred before any is drawn
//! back, the strip first and then the panes in order, so panes that meet or overlap, as the
//! column does the top bar, each blur the shaders' picture rather than another's blur. The strip
//! and each pane's index keep separate copies, so a frame that blurs several reuses each. A frame
//! that blurs the shaders' [held output](super::held_output) keeps each slot's blur, and a later
//! frame blurring the same output reuses it where the slot keeps its area and blur, drawing back
//! only the strength and tint that changed. The
//! copies share the picture's encoding, and the passes encode into sRGB copies and pictures as the
//! custom shader chain does, so the blur mixes the colors the shaders see: linear ones when the
//! cells blend linearly, gamma-encoded ones otherwise. Colors stay premultiplied.

use std::ops::Range;

use glow::HasContext as _;

use super::{
    CellRendererError, Picture, custom_shaders,
    draw_probe::{DrawProbe, DrawStage, GlassSlot, GlassStep},
    gl_enum, gl_length,
    held_output::{HeldPicture, HeldRevision},
    shaders::GlassPrograms,
};

/// How many panes a frame blurs beside its strip.
pub const GLASS_PANES_MAX: usize = 6;
/// The copies are this many times smaller than the pane on each axis.
const QUARTER: f32 = 4.0;
/// The copy's two halvings average 4 × 4 blocks, whose variance on each axis is (4² − 1) / 12
/// pixels squared, here in quarter-size texels squared.
const DOWNSAMPLE_VARIANCE: f32 = 1.25 / 16.0;
/// How far around the pane, in blur radii, the copy reaches, so the pane's edges blur what lies
/// beside them rather than repeating their own last pixels.
const REACH_PER_RADIUS: f32 = 3.0;
/// The texture unit both glass programs read from.
const SOURCE_UNIT: u32 = 0;

/// What a glass strip or pane does to the picture beneath it, as CSS `backdrop-filter: blur()
/// saturate() brightness()` would, with each value clamped to its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassFilter {
    blur_radius: f32,
    blur_passes: u8,
    saturation: f32,
    brightness: f32,
}

impl GlassFilter {
    /// The widest blur, in physical pixels.
    pub const BLUR_RADIUS_MAX: f32 = 512.0;
    /// The most Kawase passes a frame runs.
    pub const BLUR_PASSES_MAX: u8 = 12;
    pub const SATURATION_MAX: f32 = 4.0;
    pub const BRIGHTNESS_MAX: f32 = 4.0;

    /// `blur_radius` is the blur's standard deviation in physical pixels, as CSS `blur()` takes
    /// it; `blur_passes` counts the Kawase passes that reach it, more of which smooth a wide
    /// radius better; `saturation` and `brightness` scale the blurred colors as CSS `saturate()`
    /// and `brightness()` do. Each is clamped to its range, and a value that is not a number takes
    /// its least.
    #[must_use]
    pub fn new(blur_radius: f32, blur_passes: u8, saturation: f32, brightness: f32) -> Self {
        Self {
            blur_radius: clamped(blur_radius, 0.0, Self::BLUR_RADIUS_MAX),
            blur_passes: blur_passes.clamp(1, Self::BLUR_PASSES_MAX),
            saturation: clamped(saturation, 0.0, Self::SATURATION_MAX),
            brightness: clamped(brightness, 0.0, Self::BRIGHTNESS_MAX),
        }
    }

    #[must_use]
    pub const fn blur_radius(self) -> f32 {
        self.blur_radius
    }

    #[must_use]
    pub const fn blur_passes(self) -> u8 {
        self.blur_passes
    }

    #[must_use]
    pub const fn saturation(self) -> f32 {
        self.saturation
    }

    #[must_use]
    pub const fn brightness(self) -> f32 {
        self.brightness
    }
}

/// A strip along the surface's left edge whose custom shader picture a frame blurs, for glass
/// drawn over it. Frames without custom shaders draw it unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassStrip {
    width: u32,
    filter: GlassFilter,
    strength: f32,
}

impl GlassStrip {
    /// A strip `width` physical pixels wide, which a frame narrows to its surface. `strength`,
    /// clamped between 0 and 1, is how much of the blurred picture replaces the sharp one, so the
    /// glass can fade in and out; a value that is not a number counts as 0.
    #[must_use]
    pub fn new(width: u32, filter: GlassFilter, strength: f32) -> Self {
        Self {
            width,
            filter,
            strength: clamped(strength, 0.0, 1.0),
        }
    }

    #[must_use]
    pub const fn width(self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn filter(self) -> GlassFilter {
        self.filter
    }

    #[must_use]
    pub const fn strength(self) -> f32 {
        self.strength
    }

    /// The pane a frame blurs for the strip on a surface `surface_height` rows tall.
    fn pane(self, surface_height: u32) -> GlassPane {
        GlassPane {
            rect: GlassRect {
                x: 0,
                y: 0,
                width: self.width,
                height: surface_height,
            },
            corner_radius: 0,
            filter: self.filter,
            strength: self.strength,
        }
    }
}

/// A rectangle of a surface in physical pixels, measured from the surface's top-left corner with
/// rows counted downward.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GlassRect {
    /// Columns left of the rectangle.
    pub x: u32,
    /// Rows above the rectangle.
    pub y: u32,
    /// Columns the rectangle spans.
    pub width: u32,
    /// Rows the rectangle spans.
    pub height: u32,
}

/// A rounded rectangle anywhere on the surface whose custom shader picture a frame blurs after
/// its strip, for glass drawn over it, such as a panel's or a card's. Frames without custom shaders
/// draw it unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassPane {
    rect: GlassRect,
    corner_radius: u32,
    filter: GlassFilter,
    strength: f32,
}

impl GlassPane {
    /// A pane over `rect`, which a frame clips to its surface, with corners rounded by
    /// `corner_radius` physical pixels, narrowed to half the rectangle's shorter side; the
    /// picture beyond the rounded corners stays sharp. `strength`, clamped between 0 and 1, is how
    /// much of the blurred picture replaces the sharp one, so the glass can fade in and out; a
    /// value that is not a number counts as 0.
    #[must_use]
    pub fn new(rect: GlassRect, corner_radius: u32, filter: GlassFilter, strength: f32) -> Self {
        Self {
            rect,
            corner_radius: corner_radius.min(rect.width / 2).min(rect.height / 2),
            filter,
            strength: clamped(strength, 0.0, 1.0),
        }
    }

    #[must_use]
    pub const fn rect(self) -> GlassRect {
        self.rect
    }

    #[must_use]
    pub const fn corner_radius(self) -> u32 {
        self.corner_radius
    }

    #[must_use]
    pub const fn filter(self) -> GlassFilter {
        self.filter
    }

    #[must_use]
    pub const fn strength(self) -> f32 {
        self.strength
    }
}

/// The slot a probe names for the copies at `slot`: the strip's first, then each pane's.
const fn glass_slot(slot: usize) -> GlassSlot {
    match slot.checked_sub(1) {
        None => GlassSlot::Strip,
        Some(index) => GlassSlot::Pane { index },
    }
}

fn clamped(value: f32, least: f32, most: f32) -> f32 {
    if value.is_nan() {
        least
    } else {
        value.clamp(least, most)
    }
}

/// A rectangle of the picture in physical pixels, with rows counted upward from its bottom, as GL
/// counts them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PictureRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl PictureRect {
    /// The pixels in `columns` and in `rows`, which count downward from the top of a surface
    /// `surface_height` rows tall.
    fn from_top_down(columns: Range<u32>, rows: Range<u32>, surface_height: u32) -> Self {
        Self {
            x: columns.start,
            y: surface_height - rows.end,
            width: columns.end - columns.start,
            height: rows.end - rows.start,
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "surface lengths are far below 2^24 pixels"
    )]
    fn origin(self) -> [f32; 2] {
        [self.x as f32, self.y as f32]
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "surface lengths are far below 2^24 pixels"
    )]
    fn size(self) -> [f32; 2] {
        [self.width as f32, self.height as f32]
    }

    fn half(self) -> (u32, u32) {
        (self.width.div_ceil(2), self.height.div_ceil(2))
    }

    fn quarter(self) -> (u32, u32) {
        let (width, height) = self.half();
        (width.div_ceil(2), height.div_ceil(2))
    }
}

/// A rounded rectangle in physical pixels of the picture, with rows counted upward from its
/// bottom; it reaches beyond the picture where its pane does, so the picture's edges cut it
/// straight.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RoundedRect {
    center: [f32; 2],
    half_size: [f32; 2],
    corner_radius: f32,
}

impl RoundedRect {
    /// `rect`, measured from the top of a surface `surface_height` rows tall, with corners
    /// rounded by `corner_radius`.
    #[expect(
        clippy::cast_precision_loss,
        reason = "only a pane reaching far beyond any surface is wider than 2^24 pixels"
    )]
    fn new(rect: GlassRect, corner_radius: u32, surface_height: u32) -> Self {
        let [x, y, width, height, surface_height, corner_radius] = [
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            surface_height,
            corner_radius,
        ]
        .map(|length| length as f32);
        Self {
            center: [
                width.mul_add(0.5, x),
                surface_height - height.mul_add(0.5, y),
            ],
            half_size: [width / 2.0, height / 2.0],
            corner_radius,
        }
    }
}

/// Where on the picture a pane's blur is copied from and drawn back over.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GlassArea {
    /// The pane within the picture, which the composite covers.
    covered: PictureRect,
    /// The pane and the blur's reach around it, within the picture, which is copied and blurred.
    copied: PictureRect,
    /// The pane's whole shape, beyond whose rounded corners the composite leaves the picture
    /// sharp.
    shape: RoundedRect,
}

impl GlassArea {
    /// `None` when `pane` covers none of a surface `surface_width` by `surface_height` pixels or
    /// shows none of its blur.
    fn new(pane: GlassPane, surface_width: u32, surface_height: u32) -> Option<Self> {
        let GlassRect {
            x,
            y,
            width,
            height,
        } = pane.rect;
        let columns = span(x, width, 0, surface_width);
        let rows = span(y, height, 0, surface_height);
        if columns.is_empty() || rows.is_empty() || pane.strength <= 0.0 {
            return None;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the radius lies between 0 and GlassFilter::BLUR_RADIUS_MAX"
        )]
        let reach = (pane.filter.blur_radius * REACH_PER_RADIUS).ceil() as u32;
        Some(Self {
            covered: PictureRect::from_top_down(columns, rows, surface_height),
            copied: PictureRect::from_top_down(
                span(x, width, reach, surface_width),
                span(y, height, reach, surface_height),
                surface_height,
            ),
            shape: RoundedRect::new(pane.rect, pane.corner_radius, surface_height),
        })
    }
}

/// The pixels from `start` for `length`, widened by `reach` before and after, within
/// `0..surface_length`.
fn span(start: u32, length: u32, reach: u32, surface_length: u32) -> Range<u32> {
    let end = start
        .saturating_add(length)
        .saturating_add(reach)
        .min(surface_length);
    start.saturating_sub(reach).min(end)..end
}

/// The offset of each Kawase pass, in quarter-size texels, that together blur by `radius`
/// physical pixels. A pass at offset `o` spreads each axis by `o² + o + ½` texels squared, so
/// offsets `k·i` for `i` below `passes` spread it by `k²·Σi² + k·Σi + passes/2`; a lone pass takes
/// the whole spread itself. A radius narrower than the passes' least spread keeps every offset at
/// 0.
fn kawase_offsets(radius: f32, passes: u8) -> impl Iterator<Item = f32> {
    let variance = ((radius / QUARTER).powi(2) - DOWNSAMPLE_VARIANCE).max(0.0);
    let count = f32::from(passes);
    let sum = count * (count - 1.0) / 2.0;
    let sum_squares = (count - 1.0) * count * (2.0 * count - 1.0) / 6.0;
    let (first, step) = if passes <= 1 {
        (positive_root(1.0, 1.0, 0.5 - variance), 0.0)
    } else {
        (0.0, positive_root(sum_squares, sum, count / 2.0 - variance))
    };
    (0..passes).map(move |index| step.mul_add(f32::from(index), first))
}

/// The positive root of `a·x² + b·x + c` for positive `a` and non-negative `b`, or 0 when `c` is
/// not negative and no positive root exists.
fn positive_root(a: f32, b: f32, c: f32) -> f32 {
    if c >= 0.0 {
        return 0.0;
    }
    (b.mul_add(b, -4.0 * a * c).sqrt() - b) / (2.0 * a)
}

/// The glass programs and the textures, sampler, and framebuffers they draw with.
pub(super) struct GlassPasses {
    programs: GlassPrograms,
    sampler: glow::Sampler,
    /// Reads a copy while the next one draws.
    read_framebuffer: glow::Framebuffer,
    /// Attaches the copy a pass draws into.
    draw_framebuffer: glow::Framebuffer,
    /// The strip's copies, then each pane's, each kept for the next frame that blurs it.
    textures: [Option<GlassTextures>; 1 + GLASS_PANES_MAX],
}

/// The picture a frame's glass copies its strip and panes from.
#[derive(Clone, Copy, Debug)]
pub(super) enum GlassSource {
    /// The frame's own picture, whose blurs no later frame reuses.
    Picture,
    /// The custom shaders' held output, whose blurs a later frame that blurs the same output
    /// reuses for each slot that keeps its area and blur.
    Held(HeldPicture),
}

impl GlassSource {
    /// The picture a slot copies `copied` from to blur it with `filter`, the frame's own being
    /// `picture`, and what that blur is taken from when a later frame may reuse it.
    fn copied(
        self,
        copied: PictureRect,
        filter: GlassFilter,
        picture: Picture,
    ) -> (Picture, Option<BlurSource>) {
        match self {
            Self::Picture => (picture, None),
            Self::Held(held) => (
                held.picture,
                Some(BlurSource {
                    revision: held.revision,
                    copied,
                    blur_radius: filter.blur_radius,
                    blur_passes: filter.blur_passes,
                }),
            ),
        }
    }
}

/// What a slot's blur was taken from: a drawing of the held output, an area of it, and a blur.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BlurSource {
    revision: HeldRevision,
    copied: PictureRect,
    blur_radius: f32,
    blur_passes: u8,
}

/// A blur a slot's copies keep for a later frame.
#[derive(Clone, Copy, Debug)]
struct KeptBlur {
    source: BlurSource,
    /// The quarter-size copy holding the blur.
    quarter: usize,
}

/// A pane blurred into its slot's copies, waiting to be drawn back over the picture.
#[derive(Clone, Copy, Debug)]
struct BlurredPane {
    area: GlassArea,
    /// The quarter-size copy holding the blur.
    blur: glow::Texture,
    filter: GlassFilter,
    strength: f32,
}

/// One pane's copies, sized for one copied area and encoded as one picture is.
#[derive(Debug)]
struct GlassTextures {
    half: glow::Texture,
    /// A pass reads one and draws into the other.
    quarters: [glow::Texture; 2],
    copied: (u32, u32),
    linear: bool,
    kept: Option<KeptBlur>,
}

impl GlassPasses {
    /// Compiles the programs and creates the objects in the current context.
    pub(super) fn new(gl: &glow::Context) -> Result<Self, CellRendererError> {
        let programs = GlassPrograms::new(gl)?;
        // SAFETY: a context is current; every object is freed if a later one fails.
        match unsafe { Self::create_objects(gl) } {
            Ok((sampler, read_framebuffer, draw_framebuffer)) => Ok(Self {
                programs,
                sampler,
                read_framebuffer,
                draw_framebuffer,
                textures: Default::default(),
            }),
            Err(error) => {
                programs.destroy(gl);
                Err(error)
            }
        }
    }

    /// # Safety
    ///
    /// A context must be current.
    unsafe fn create_objects(
        gl: &glow::Context,
    ) -> Result<(glow::Sampler, glow::Framebuffer, glow::Framebuffer), CellRendererError> {
        // SAFETY: guaranteed by the caller.
        unsafe {
            let sampler = gl.create_sampler().map_err(CellRendererError::Create)?;
            for (parameter, value) in custom_shaders::LINEAR_CLAMPED {
                gl.sampler_parameter_i32(sampler, parameter, gl_enum(value));
            }
            let read_framebuffer = match gl.create_framebuffer() {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    gl.delete_sampler(sampler);
                    return Err(CellRendererError::Create(error));
                }
            };
            match gl.create_framebuffer() {
                Ok(draw_framebuffer) => Ok((sampler, read_framebuffer, draw_framebuffer)),
                Err(error) => {
                    gl.delete_framebuffer(read_framebuffer);
                    gl.delete_sampler(sampler);
                    Err(CellRendererError::Create(error))
                }
            }
        }
    }

    /// Blurs `strip` and `panes` of `source`, each from what `picture` holds before any of them
    /// when `source` is the picture itself, then draws them back over `picture` in order, with
    /// `full_screen_vertices` bound for the passes, and leaves the viewport covering the picture,
    /// telling `probe` as each step ends.
    ///
    /// # Safety
    ///
    /// The passes' context must be current, `picture` must hold the frame, and a held `source`
    /// what the frame's shaders drew, at the picture's size and encoding.
    pub(super) unsafe fn draw<P: DrawProbe + ?Sized>(
        &mut self,
        gl: &glow::Context,
        (strip, panes): &(Option<GlassStrip>, [Option<GlassPane>; GLASS_PANES_MAX]),
        source: GlassSource,
        picture: Picture,
        full_screen_vertices: glow::VertexArray,
        probe: &mut P,
    ) -> Result<(), CellRendererError> {
        let strip = strip.map(|strip| strip.pane(picture.height));
        let mut blurred = [None; 1 + GLASS_PANES_MAX];
        for ((slot, pane), blur) in std::iter::once(strip)
            .chain(panes.iter().copied())
            .enumerate()
            .zip(&mut blurred)
        {
            if let Some(pane) = pane {
                // SAFETY: guaranteed by the caller.
                *blur = unsafe {
                    self.blur_pane(
                        gl,
                        slot,
                        pane,
                        source,
                        (picture, full_screen_vertices),
                        probe,
                    )?
                };
            }
            if blur.is_none() {
                // SAFETY: guaranteed by the caller.
                unsafe { self.release_slot(gl, slot) };
            }
        }
        for (slot, blur) in blurred.into_iter().enumerate() {
            if let Some(blur) = blur {
                // SAFETY: guaranteed by the caller.
                unsafe { self.composite_pane(gl, blur, picture, full_screen_vertices) };
                probe.stage_ended(
                    gl,
                    DrawStage::GlassStepDrawn {
                        slot: glass_slot(slot),
                        step: GlassStep::DrawnBack,
                    },
                );
            }
        }
        // SAFETY: guaranteed by the caller.
        unsafe { gl.viewport(0, 0, gl_length(picture.width), gl_length(picture.height)) };
        Ok(())
    }

    /// Copies `pane`'s area of `source` into `self.textures[slot]` and blurs it there, leaving
    /// `source` as it was, or takes the blur the slot kept from the same held output; `None`
    /// when the pane shows nothing of its blur.
    ///
    /// # Safety
    ///
    /// The passes' context must be current, and `source` must hold the frame's shader output at
    /// `picture`'s size and encoding.
    unsafe fn blur_pane<P: DrawProbe + ?Sized>(
        &mut self,
        gl: &glow::Context,
        slot: usize,
        pane: GlassPane,
        source: GlassSource,
        (picture, full_screen_vertices): (Picture, glow::VertexArray),
        probe: &mut P,
    ) -> Result<Option<BlurredPane>, CellRendererError> {
        let Some(area) = GlassArea::new(pane, picture.width, picture.height) else {
            return Ok(None);
        };
        let filter = pane.filter;
        let (copied_from, blur_source) = source.copied(area.copied, filter, picture);
        if let Some(blur) = self.kept_blur(slot, blur_source) {
            return Ok(Some(BlurredPane {
                area,
                blur,
                filter,
                strength: pane.strength,
            }));
        }
        // SAFETY: guaranteed by the caller; every object was created in this context.
        unsafe {
            let (half, quarters) = self.textures_for(gl, slot, area.copied, picture.linear)?;
            let PictureRect {
                x: copied_x,
                y: copied_y,
                width: copied_width,
                height: copied_height,
            } = area.copied;
            let (half_width, half_height) = area.copied.half();
            let (quarter_width, quarter_height) = area.copied.quarter();
            let length = |length: u32| gl_length(length);

            // The copies take the picture's bytes unchanged, as the frame presents them.
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, copied_from.framebuffer);
            self.attach_drawn(gl, half);
            gl.blit_framebuffer(
                length(copied_x),
                length(copied_y),
                length(copied_x + copied_width),
                length(copied_y + copied_height),
                0,
                0,
                length(half_width),
                length(half_height),
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            );
            self.attach_read(gl, half);
            self.attach_drawn(gl, quarters[0]);
            gl.blit_framebuffer(
                0,
                0,
                length(half_width),
                length(half_height),
                0,
                0,
                length(quarter_width),
                length(quarter_height),
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            );
            probe.stage_ended(
                gl,
                DrawStage::GlassStepDrawn {
                    slot: glass_slot(slot),
                    step: GlassStep::Downscaled,
                },
            );

            gl.enable(glow::FRAMEBUFFER_SRGB);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(full_screen_vertices));
            gl.active_texture(glow::TEXTURE0 + SOURCE_UNIT);
            gl.bind_sampler(SOURCE_UNIT, Some(self.sampler));
            gl.viewport(0, 0, length(quarter_width), length(quarter_height));
            gl.use_program(Some(self.programs.kawase));
            let mut read = 0;
            for offset in kawase_offsets(filter.blur_radius, filter.blur_passes) {
                let drawn = 1 - read;
                self.attach_drawn(gl, quarters[drawn]);
                gl.bind_texture(glow::TEXTURE_2D, Some(quarters[read]));
                gl.uniform_1_f32(self.programs.kawase_offset.as_ref(), offset);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                read = drawn;
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_sampler(SOURCE_UNIT, None);
            probe.stage_ended(
                gl,
                DrawStage::GlassStepDrawn {
                    slot: glass_slot(slot),
                    step: GlassStep::Blurred,
                },
            );
            if let Some(textures) = self.textures[slot].as_mut() {
                textures.kept = blur_source.map(|source| KeptBlur {
                    source,
                    quarter: read,
                });
            }
            Ok(Some(BlurredPane {
                area,
                blur: quarters[read],
                filter,
                strength: pane.strength,
            }))
        }
    }

    /// The quarter-size copy holding the blur `slot` kept of `wanted`.
    fn kept_blur(&self, slot: usize, wanted: Option<BlurSource>) -> Option<glow::Texture> {
        let textures = self.textures[slot].as_ref()?;
        textures
            .kept
            .filter(|kept| Some(kept.source) == wanted)
            .map(|kept| textures.quarters[kept.quarter])
    }

    /// Draws `blurred`, which [`Self::blur_pane`] left in its slot's copies, back over its area
    /// of `picture`.
    ///
    /// # Safety
    ///
    /// The passes' context must be current, and `picture` must hold the frame.
    unsafe fn composite_pane(
        &self,
        gl: &glow::Context,
        blurred: BlurredPane,
        picture: Picture,
        full_screen_vertices: glow::VertexArray,
    ) {
        let BlurredPane {
            area,
            blur,
            filter,
            strength,
        } = blurred;
        let length = |length: u32| gl_length(length);
        // SAFETY: guaranteed by the caller; every object was created in this context.
        unsafe {
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(full_screen_vertices));
            gl.active_texture(glow::TEXTURE0 + SOURCE_UNIT);
            gl.bind_sampler(SOURCE_UNIT, Some(self.sampler));
            picture.bind_for_drawing(gl);
            let covered = area.covered;
            gl.viewport(
                length(covered.x),
                length(covered.y),
                length(covered.width),
                length(covered.height),
            );
            let programs = &self.programs;
            gl.use_program(Some(programs.composite));
            gl.uniform_2_f32_slice(
                programs.composite_source_origin.as_ref(),
                &area.copied.origin(),
            );
            gl.uniform_2_f32_slice(programs.composite_source_size.as_ref(), &area.copied.size());
            gl.uniform_2_f32_slice(programs.composite_shape_center.as_ref(), &area.shape.center);
            gl.uniform_2_f32_slice(
                programs.composite_shape_half_size.as_ref(),
                &area.shape.half_size,
            );
            gl.uniform_1_f32(
                programs.composite_corner_radius.as_ref(),
                area.shape.corner_radius,
            );
            gl.uniform_1_f32(programs.composite_saturation.as_ref(), filter.saturation);
            gl.uniform_1_f32(programs.composite_brightness.as_ref(), filter.brightness);
            if strength < 1.0 {
                gl.enable(glow::BLEND);
                gl.blend_color(0.0, 0.0, 0.0, strength);
                gl.blend_func(glow::CONSTANT_ALPHA, glow::ONE_MINUS_CONSTANT_ALPHA);
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(blur));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            gl.disable(glow::BLEND);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_sampler(SOURCE_UNIT, None);
        }
    }

    /// Binds the draw framebuffer with `texture` attached.
    ///
    /// # Safety
    ///
    /// The passes' context must be current.
    unsafe fn attach_drawn(&self, gl: &glow::Context, texture: glow::Texture) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.draw_framebuffer));
            gl.framebuffer_texture_2d(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
        }
    }

    /// Binds the read framebuffer with `texture` attached.
    ///
    /// # Safety
    ///
    /// The passes' context must be current.
    unsafe fn attach_read(&self, gl: &glow::Context, texture: glow::Texture) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.read_framebuffer));
            gl.framebuffer_texture_2d(
                glow::READ_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
        }
    }

    /// # Safety
    ///
    /// The passes' context must be current.
    unsafe fn release_slot(&mut self, gl: &glow::Context, slot: usize) {
        if let Some(textures) = self.textures[slot].take() {
            // Deleting a texture detaches it from bound framebuffers. Unbound ones can
            // otherwise keep the last pane's storage alive after it closes.
            // SAFETY: guaranteed by the caller.
            unsafe {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.read_framebuffer));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.draw_framebuffer));
                textures.destroy(gl);
            }
        }
    }

    /// # Safety
    ///
    /// The passes' context must be current.
    pub(super) unsafe fn release_textures(&mut self, gl: &glow::Context) {
        for slot in 0..self.textures.len() {
            // SAFETY: guaranteed by the caller.
            unsafe { self.release_slot(gl, slot) };
        }
    }

    /// The copies in `self.textures[slot]` for `copied` in the picture's encoding, recreated when
    /// either changed.
    ///
    /// # Safety
    ///
    /// The passes' context must be current.
    unsafe fn textures_for(
        &mut self,
        gl: &glow::Context,
        slot: usize,
        copied: PictureRect,
        linear: bool,
    ) -> Result<(glow::Texture, [glow::Texture; 2]), CellRendererError> {
        let size = (copied.width, copied.height);
        if let Some(textures) = &self.textures[slot]
            && textures.copied == size
            && textures.linear == linear
        {
            return Ok((textures.half, textures.quarters));
        }
        // SAFETY: guaranteed by the caller.
        unsafe {
            self.release_slot(gl, slot);
            let textures = GlassTextures::new(gl, copied, linear)?;
            for texture in [textures.half, textures.quarters[0]] {
                self.attach_drawn(gl, texture);
                let status = gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER);
                if status != glow::FRAMEBUFFER_COMPLETE {
                    textures.destroy(gl);
                    return Err(CellRendererError::Framebuffer { status });
                }
            }
            let created = (textures.half, textures.quarters);
            self.textures[slot] = Some(textures);
            Ok(created)
        }
    }

    /// Frees every GPU object; the context must be current.
    pub(super) fn destroy(self, gl: &glow::Context) {
        self.programs.destroy(gl);
        // SAFETY: the caller keeps the context current; each object is deleted once.
        unsafe {
            gl.delete_sampler(self.sampler);
            gl.delete_framebuffer(self.read_framebuffer);
            gl.delete_framebuffer(self.draw_framebuffer);
            for textures in self.textures.into_iter().flatten() {
                textures.destroy(gl);
            }
        }
    }
}

impl GlassTextures {
    /// # Safety
    ///
    /// A context must be current.
    unsafe fn new(
        gl: &glow::Context,
        copied: PictureRect,
        linear: bool,
    ) -> Result<Self, CellRendererError> {
        let format = if linear {
            glow::SRGB8_ALPHA8
        } else {
            glow::RGBA8
        };
        let (half_width, half_height) = copied.half();
        let (quarter_width, quarter_height) = copied.quarter();
        // SAFETY: guaranteed by the caller; textures made so far are freed on failure.
        unsafe {
            let half = custom_shaders::rgba_texture(gl, half_width, half_height, format)?;
            let first =
                match custom_shaders::rgba_texture(gl, quarter_width, quarter_height, format) {
                    Ok(texture) => texture,
                    Err(error) => {
                        gl.delete_texture(half);
                        return Err(error);
                    }
                };
            match custom_shaders::rgba_texture(gl, quarter_width, quarter_height, format) {
                Ok(second) => Ok(Self {
                    half,
                    quarters: [first, second],
                    copied: (copied.width, copied.height),
                    linear,
                    kept: None,
                }),
                Err(error) => {
                    gl.delete_texture(first);
                    gl.delete_texture(half);
                    Err(error)
                }
            }
        }
    }

    /// # Safety
    ///
    /// The textures' context must be current.
    unsafe fn destroy(self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            gl.delete_texture(self.half);
            for texture in self.quarters {
                gl.delete_texture(texture);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blur(radius: f32, passes: u8) -> GlassFilter {
        GlassFilter::new(radius, passes, 1.0, 1.0)
    }

    fn spread(offsets: impl Iterator<Item = f32>) -> f32 {
        offsets
            .map(|offset| offset.mul_add(offset, offset) + 0.5)
            .sum()
    }

    const fn surface_rect(x: u32, y: u32, width: u32, height: u32) -> GlassRect {
        GlassRect {
            x,
            y,
            width,
            height,
        }
    }

    const fn picture_rect(x: u32, y: u32, width: u32, height: u32) -> PictureRect {
        PictureRect {
            x,
            y,
            width,
            height,
        }
    }

    /// A pane whose blur reaches 30 pixels around it.
    fn pane(rect: GlassRect, corner_radius: u32, strength: f32) -> GlassPane {
        GlassPane::new(rect, corner_radius, blur(10.0, 4), strength)
    }

    /// What `pane` covers and copies of a 1000 × 600 surface.
    fn covered_and_copied(pane: GlassPane) -> Option<(PictureRect, PictureRect)> {
        GlassArea::new(pane, 1000, 600).map(|area| (area.covered, area.copied))
    }

    #[test]
    fn the_strip_is_narrowed_to_its_surface_and_its_copy_reaches_no_further() {
        let strip = |width| GlassStrip::new(width, blur(10.0, 4), 1.0).pane(600);
        assert_eq!(
            covered_and_copied(strip(400)),
            Some((picture_rect(0, 0, 400, 600), picture_rect(0, 0, 430, 600)))
        );
        assert_eq!(
            covered_and_copied(strip(990)),
            Some((picture_rect(0, 0, 990, 600), picture_rect(0, 0, 1000, 600)))
        );
        assert_eq!(
            covered_and_copied(strip(4000)),
            Some((picture_rect(0, 0, 1000, 600), picture_rect(0, 0, 1000, 600)))
        );
    }

    #[test]
    fn a_strip_that_covers_nothing_or_shows_no_blur_draws_nothing() {
        let strip = |width, strength| GlassStrip::new(width, blur(10.0, 4), strength);
        assert_eq!(GlassArea::new(strip(0, 1.0).pane(600), 1000, 600), None);
        assert_eq!(GlassArea::new(strip(400, 1.0).pane(0), 1000, 0), None);
        assert_eq!(GlassArea::new(strip(400, 0.0).pane(600), 1000, 600), None);
    }

    #[test]
    fn a_panes_copy_reaches_the_blurs_reach_beyond_each_edge_within_the_surface() {
        assert_eq!(
            covered_and_copied(pane(surface_rect(100, 50, 200, 100), 0, 1.0)),
            Some((
                picture_rect(100, 450, 200, 100),
                picture_rect(70, 420, 260, 160)
            ))
        );
        assert_eq!(
            covered_and_copied(pane(surface_rect(10, 20, 975, 570), 0, 1.0)),
            Some((
                picture_rect(10, 10, 975, 570),
                picture_rect(0, 0, 1000, 600)
            ))
        );
    }

    #[test]
    fn a_pane_measured_from_the_top_covers_the_rows_gl_counts_from_the_bottom() {
        let top = GlassArea::new(pane(surface_rect(0, 0, 1000, 100), 0, 1.0), 1000, 600);
        assert_eq!(
            top.map(|area| area.covered),
            Some(picture_rect(0, 500, 1000, 100))
        );
        let bottom = GlassArea::new(pane(surface_rect(0, 500, 1000, 100), 0, 1.0), 1000, 600);
        assert_eq!(
            bottom.map(|area| area.covered),
            Some(picture_rect(0, 0, 1000, 100))
        );
        let rounded = GlassArea::new(pane(surface_rect(100, 50, 200, 100), 20, 1.0), 1000, 600);
        assert_eq!(
            rounded.map(|area| area.shape),
            Some(RoundedRect {
                center: [200.0, 500.0],
                half_size: [100.0, 50.0],
                corner_radius: 20.0,
            })
        );
    }

    #[test]
    fn a_pane_partly_beyond_the_surface_is_clipped_but_keeps_its_whole_shape() {
        let area = GlassArea::new(pane(surface_rect(900, 550, 200, 100), 20, 1.0), 1000, 600);
        assert_eq!(
            area,
            Some(GlassArea {
                covered: picture_rect(900, 0, 100, 50),
                copied: picture_rect(870, 0, 130, 80),
                shape: RoundedRect {
                    center: [1000.0, 0.0],
                    half_size: [100.0, 50.0],
                    corner_radius: 20.0,
                },
            })
        );
    }

    #[test]
    fn a_pane_that_covers_nothing_or_shows_no_blur_draws_nothing() {
        for rect in [
            surface_rect(100, 50, 0, 100),
            surface_rect(100, 50, 200, 0),
            surface_rect(1000, 50, 200, 100),
            surface_rect(100, 600, 200, 100),
            surface_rect(u32::MAX, u32::MAX, u32::MAX, u32::MAX),
        ] {
            assert_eq!(covered_and_copied(pane(rect, 0, 1.0)), None, "{rect:?}");
        }
        assert_eq!(
            covered_and_copied(pane(surface_rect(100, 50, 200, 100), 0, 0.0)),
            None
        );
    }

    #[test]
    fn a_panes_corners_are_rounded_by_at_most_half_its_shorter_side() {
        let rect = surface_rect(0, 0, 200, 61);
        assert_eq!(pane(rect, 12, 1.0).corner_radius(), 12);
        assert_eq!(pane(rect, 100, 1.0).corner_radius(), 30);
    }

    #[test]
    fn the_copies_are_half_and_quarter_size_rounded_up() {
        let copied = picture_rect(7, 9, 403, 601);
        assert_eq!(copied.half(), (202, 301));
        assert_eq!(copied.quarter(), (101, 151));
    }

    #[test]
    fn the_passes_spread_as_far_as_the_radius_asks() {
        for (radius, passes) in [(64.0, 6), (64.0, 4), (24.0, 5), (40.0, 1), (120.0, 12)] {
            let quarter = radius / QUARTER;
            let asked = quarter * quarter - DOWNSAMPLE_VARIANCE;
            let spread = spread(kawase_offsets(radius, passes));
            assert!(
                (spread - asked).abs() < asked * 1e-3,
                "{passes} passes for radius {radius} spread {spread}, not {asked}"
            );
        }
    }

    #[test]
    fn the_passes_start_close_and_widen() {
        let offsets: Vec<f32> = kawase_offsets(64.0, 6).collect();
        assert_eq!(offsets.len(), 6);
        assert_eq!(offsets[0], 0.0);
        assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_radius_narrower_than_the_least_spread_keeps_every_offset_at_zero() {
        assert!(kawase_offsets(0.0, 5).all(|offset| offset == 0.0));
        assert!(kawase_offsets(1.0, 3).all(|offset| offset == 0.0));
        assert_eq!(kawase_offsets(0.0, 1).collect::<Vec<_>>(), [0.0]);
    }

    #[test]
    fn values_are_clamped_to_their_ranges() {
        let wild = GlassFilter::new(f32::INFINITY, 0, -1.0, 9.0);
        assert_eq!(wild.blur_radius(), GlassFilter::BLUR_RADIUS_MAX);
        assert_eq!(wild.blur_passes(), 1);
        assert_eq!(wild.saturation(), 0.0);
        assert_eq!(wild.brightness(), GlassFilter::BRIGHTNESS_MAX);
        let unnumbered = GlassFilter::new(f32::NAN, u8::MAX, f32::NAN, f32::NAN);
        assert_eq!(unnumbered.blur_radius(), 0.0);
        assert_eq!(unnumbered.blur_passes(), GlassFilter::BLUR_PASSES_MAX);
        assert_eq!(unnumbered.saturation(), 0.0);
        assert_eq!(unnumbered.brightness(), 0.0);
        assert_eq!(GlassStrip::new(8, wild, 2.0).strength(), 1.0);
        assert_eq!(GlassStrip::new(8, wild, f32::NAN).strength(), 0.0);
        let rect = surface_rect(0, 0, 8, 8);
        assert_eq!(GlassPane::new(rect, 0, wild, 2.0).strength(), 1.0);
        assert_eq!(GlassPane::new(rect, 0, wild, -1.0).strength(), 0.0);
        assert_eq!(GlassPane::new(rect, 0, wild, f32::NAN).strength(), 0.0);
    }
}
