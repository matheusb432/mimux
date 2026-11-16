//! One loaded font face: `FreeType` for metrics and rasterizing, `harfrust` for shaping.
//!
//! Measurement and rasterizing follow Ghostty 1.4.0's `src/font/face/freetype.zig`
//! (see `LICENSE-GHOSTTY`) so cells and glyph bitmaps match Ghostty's `FreeType` output.
//! `FreeType` comes from the system shared library that GTK also loads.

use std::{
    ffi::{CStr, c_char},
    ptr,
    rc::Rc,
    sync::Arc,
};

use thiserror::Error;

use super::{FontSize, FontVariation, FreetypeLoadFlags, strike_resize::resize_strike};
use crate::{
    atlas::{AtlasFormat, Bitmap},
    glyph::constraint::{CellSpan, ConstraintSize, GlyphConstraint, GlyphRect},
    metrics::{CellMetrics, FaceMetrics},
};

/// Font file bytes shared by `FreeType` and `harfrust`: a file read into memory, or a font
/// compiled into the renderer.
pub(crate) type FontData = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A font file could not be opened as a face.
#[derive(Debug, Error)]
pub enum FontLoadError {
    /// `FreeType` failed to initialize.
    #[error("FreeType could not start (error {0})")]
    Library(freetype_sys::FT_Error),
    /// The font file could not be read.
    #[error("cannot read font file {path}")]
    Read {
        /// Font file.
        path: std::path::PathBuf,
        /// Read failure.
        #[source]
        source: std::io::Error,
    },
    /// The font file exceeds the size limit.
    #[error("font file {path} is larger than {limit_bytes} bytes")]
    FileTooLarge {
        /// Font file.
        path: std::path::PathBuf,
        /// Size limit.
        limit_bytes: u64,
    },
    /// Fontconfig reported a font without a file.
    #[error("fontconfig reported a font without a file")]
    MissingPath,
    /// `FreeType` rejected the face.
    #[error("FreeType could not open face {index} (error {code})")]
    Open {
        /// Face index in the file.
        index: u32,
        /// `FreeType` error code.
        code: freetype_sys::FT_Error,
    },
    /// The face has no Unicode character map.
    #[error("the face has no Unicode character map (error {0})")]
    Charmap(freetype_sys::FT_Error),
    /// `FreeType` rejected the size.
    #[error("FreeType could not set the size (error {0})")]
    Size(freetype_sys::FT_Error),
    /// `FreeType` rejected the variation axes.
    #[error("FreeType could not apply variations (error {0})")]
    Variations(freetype_sys::FT_Error),
    /// The font data does not fit `FreeType`'s length type.
    #[error("the font data is too large for FreeType")]
    DataTooLarge,
    /// `harfrust` cannot parse the face.
    #[error("harfrust cannot read face {0}")]
    Shaping(u32),
}

/// A glyph could not be rasterized.
#[derive(Debug, Error)]
pub enum RasterError {
    /// `FreeType` could not load the glyph.
    #[error("FreeType could not load glyph {glyph} (error {code})")]
    Load {
        /// Glyph id.
        glyph: u32,
        /// `FreeType` error code.
        code: freetype_sys::FT_Error,
    },
    /// `FreeType` could not render or convert the glyph.
    #[error("FreeType could not render glyph {glyph} (error {code})")]
    Render {
        /// Glyph id.
        glyph: u32,
        /// `FreeType` error code.
        code: freetype_sys::FT_Error,
    },
    /// The glyph is neither an outline nor a bitmap.
    #[error("glyph {glyph} has unsupported FreeType format {format:#x}")]
    UnsupportedFormat {
        /// Glyph id.
        glyph: u32,
        /// `FreeType` glyph format tag.
        format: freetype_sys::FT_Glyph_Format,
    },
    /// `FreeType` produced a pixel mode the atlases cannot store.
    #[error("glyph {glyph} rendered unsupported pixel mode {mode}")]
    UnsupportedPixelMode {
        /// Glyph id.
        glyph: u32,
        /// `FreeType` pixel mode.
        mode: c_char,
    },
    /// The rendered buffer did not match its dimensions.
    #[error(transparent)]
    Bitmap(#[from] crate::atlas::BitmapSizeError),
}

/// An initialized `FreeType` library shared by the faces it opened.
pub(crate) struct FreetypeLibrary {
    raw: freetype_sys::FT_Library,
}

impl FreetypeLibrary {
    pub(crate) fn new() -> Result<Rc<Self>, FontLoadError> {
        let mut raw = ptr::null_mut();
        // SAFETY: FT_Init_FreeType writes a library handle on success.
        let code = unsafe { freetype_sys::FT_Init_FreeType(&raw mut raw) };
        if code != 0 {
            return Err(FontLoadError::Library(code));
        }
        Ok(Rc::new(Self { raw }))
    }
}

impl Drop for FreetypeLibrary {
    fn drop(&mut self) {
        // SAFETY: every face holds an `Rc` to the library, so none outlives it.
        unsafe {
            freetype_sys::FT_Done_FreeType(self.raw);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Synthetic {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
}

/// Placement and constraint for rasterizing one glyph into a grid cell.
pub(crate) struct RasterOptions<'a> {
    pub(crate) metrics: &'a CellMetrics,
    pub(crate) constraint: GlyphConstraint,
    pub(crate) span: CellSpan,
}

/// A glyph bitmap and its offset from the cell's bottom-left corner to the bitmap's
/// top-left corner, with +Y up.
pub(crate) struct RasterizedGlyph {
    pub(crate) bitmap: Bitmap,
    pub(crate) offset_x: i32,
    pub(crate) offset_y: i32,
}

pub(crate) struct Face {
    raw: freetype_sys::FT_Face,
    data: FontData,
    index: u32,
    shaping: harfrust::Font,
    /// `HarfBuzz`'s scale as Ghostty's shaper sees it. Ghostty's `hb_ft` font reads the
    /// `FreeType` size once, when the face opens, and resizing never updates it.
    layout_scale: (i32, i32),
    load_flags: FreetypeLoadFlags,
    synthetic: Synthetic,
    size: FontSize,
    variations: Vec<FontVariation>,
    library: Rc<FreetypeLibrary>,
}

impl Drop for Face {
    fn drop(&mut self) {
        // SAFETY: the face was opened by `library`, which this struct keeps alive.
        unsafe {
            freetype_sys::FT_Done_Face(self.raw);
        }
    }
}

impl Face {
    pub(crate) fn open(
        library: &Rc<FreetypeLibrary>,
        data: FontData,
        index: u32,
        size: FontSize,
        load_flags: FreetypeLoadFlags,
    ) -> Result<Self, FontLoadError> {
        let bytes = (*data).as_ref();
        let length = freetype_sys::FT_Long::try_from(bytes.len())
            .map_err(|_| FontLoadError::DataTooLarge)?;
        let mut raw = ptr::null_mut();
        // SAFETY: the bytes stay alive in `data` for as long as the face exists.
        let code = unsafe {
            freetype_sys::FT_New_Memory_Face(
                library.raw,
                bytes.as_ptr(),
                length,
                freetype_sys::FT_Long::from(index),
                &raw mut raw,
            )
        };
        if code != 0 {
            return Err(FontLoadError::Open { index, code });
        }
        let Some(shaping) = harfrust::Font::new(Arc::clone(&data), index & 0xFFFF) else {
            // SAFETY: the face opened above is not referenced anywhere else.
            unsafe {
                freetype_sys::FT_Done_Face(raw);
            }
            return Err(FontLoadError::Shaping(index));
        };
        let mut face = Self {
            raw,
            data,
            index,
            shaping,
            layout_scale: (0, 0),
            load_flags,
            synthetic: Synthetic::default(),
            size,
            variations: Vec::new(),
            library: Rc::clone(library),
        };
        // SAFETY: `raw` is a live face.
        let code =
            unsafe { freetype_sys::FT_Select_Charmap(face.raw, freetype_sys::FT_ENCODING_UNICODE) };
        if code != 0 {
            return Err(FontLoadError::Charmap(code));
        }
        face.set_opening_size(size)?;
        Ok(face)
    }

    /// Opens a second copy of this face with `synthetic` emboldening or slanting added.
    pub(crate) fn synthesized(&self, synthetic: Synthetic) -> Result<Self, FontLoadError> {
        let mut face = Self::open(
            &self.library,
            Arc::clone(&self.data),
            self.index,
            self.size,
            self.load_flags,
        )?;
        face.set_variations(&self.variations)?;
        face.synthetic = Synthetic {
            bold: self.synthetic.bold || synthetic.bold,
            italic: self.synthetic.italic || synthetic.italic,
        };
        Ok(face)
    }

    fn record(&self) -> &freetype_sys::FT_FaceRec {
        // SAFETY: `raw` stays valid until drop.
        unsafe { &*self.raw }
    }

    fn size_metrics(&self) -> freetype_sys::FT_Size_Metrics {
        // SAFETY: an opened face always has an active size object.
        unsafe { (*self.record().size).metrics }
    }

    /// Resizes the `FreeType` face, keeping the layout scale from when it opened.
    pub(crate) fn set_size(&mut self, size: FontSize) -> Result<(), FontLoadError> {
        self.apply_size(size)?;
        self.size = size;
        Ok(())
    }

    /// Sizes the face as if it had just opened at `size`, so its layout scale follows.
    pub(crate) fn set_opening_size(&mut self, size: FontSize) -> Result<(), FontLoadError> {
        self.set_size(size)?;
        self.layout_scale = self.size_scale();
        Ok(())
    }

    fn apply_size(&self, size: FontSize) -> Result<(), FontLoadError> {
        let record = self.record();
        let code = if record.face_flags & freetype_sys::FT_FACE_FLAG_SCALABLE != 0 {
            #[allow(clippy::cast_possible_truncation)]
            let points_26_6 = (f64::from(size.points()) * 64.0).round() as freetype_sys::FT_F26Dot6;
            // SAFETY: `raw` is a live face.
            unsafe {
                freetype_sys::FT_Set_Char_Size(
                    self.raw,
                    0,
                    points_26_6,
                    freetype_sys::FT_UInt::from(size.horizontal_dpi()),
                    freetype_sys::FT_UInt::from(size.vertical_dpi()),
                )
            }
        } else {
            let pixels = f64::from(size.points()) * f64::from(size.vertical_dpi()) / 72.0;
            #[allow(clippy::cast_possible_truncation)]
            let pixels = pixels.round() as i32;
            let strikes = usize::try_from(record.num_fixed_sizes).unwrap_or(0);
            // Ghostty's signed difference prefers the largest strike when none is larger.
            let best = (0..strikes)
                .min_by_key(|strike| {
                    // SAFETY: FreeType allocates `num_fixed_sizes` strike records.
                    let width = unsafe { (*record.available_sizes.add(*strike)).width };
                    pixels - i32::from(width)
                })
                .and_then(|strike| freetype_sys::FT_Int::try_from(strike).ok())
                .unwrap_or(0);
            // SAFETY: `raw` is a live face; the index names one of its strikes.
            unsafe { freetype_sys::FT_Select_Size(self.raw, best) }
        };
        if code == 0 {
            Ok(())
        } else {
            Err(FontLoadError::Size(code))
        }
    }

    pub(crate) fn set_variations(
        &mut self,
        variations: &[FontVariation],
    ) -> Result<(), FontLoadError> {
        if variations.is_empty()
            || self.record().face_flags & freetype_sys::FT_FACE_FLAG_MULTIPLE_MASTERS == 0
        {
            return Ok(());
        }
        let mut master = ptr::null_mut();
        // SAFETY: `raw` is a live face; FreeType allocates `master` on success.
        let code = unsafe { freetype_sys::FT_Get_MM_Var(self.raw, &raw mut master) };
        if code != 0 {
            return Err(FontLoadError::Variations(code));
        }
        // SAFETY: `master` is valid until FT_Done_MM_Var below.
        let axes = unsafe {
            let master = &*master;
            std::slice::from_raw_parts(master.axis, usize::try_from(master.num_axis).unwrap_or(0))
        };
        let mut coordinates = vec![0; axes.len().min(32)];
        let count = freetype_sys::FT_UInt::try_from(coordinates.len()).unwrap_or(0);
        // SAFETY: `coordinates` holds `count` elements.
        let mut code = unsafe {
            freetype_sys::FT_Get_Var_Design_Coordinates(self.raw, count, coordinates.as_mut_ptr())
        };
        if code == 0 {
            for (axis, coordinate) in axes.iter().zip(&mut coordinates) {
                *coordinate = requested_coordinate(axis.tag, variations).unwrap_or(*coordinate);
            }
            // SAFETY: `coordinates` holds `count` elements.
            code = unsafe {
                freetype_sys::FT_Set_Var_Design_Coordinates(
                    self.raw,
                    count,
                    coordinates.as_mut_ptr(),
                )
            };
        }
        // SAFETY: `master` came from FT_Get_MM_Var on this library.
        unsafe {
            freetype_sys::FT_Done_MM_Var(self.library.raw, master);
        }
        if code != 0 {
            return Err(FontLoadError::Variations(code));
        }
        self.variations = variations.to_vec();
        self.shaping = self
            .shaping
            .instance_builder()
            .variations(
                variations
                    .iter()
                    .map(|variation| (harfrust::Tag::new(&variation.axis), variation.value)),
            )
            .build();
        Ok(())
    }

    pub(crate) fn shaping_font(&self) -> &harfrust::Font {
        &self.shaping
    }

    /// The scale Ghostty's shaper applies to layout tables: horizontal and vertical pixels per
    /// em in 26.6 fixed point at the size the face opened at. A fallback resized to match the
    /// primary face keeps it, while its advances and extents follow [`Self::size_scale`].
    pub(crate) fn layout_scale(&self) -> (i32, i32) {
        self.layout_scale
    }

    /// Horizontal and vertical pixels per em in 26.6 fixed point at the current size, the scale
    /// `HarfBuzz`'s `FreeType` integration gives a font it creates for this face.
    pub(crate) fn size_scale(&self) -> (i32, i32) {
        let metrics = self.size_metrics();
        let units_per_em = i64::from(self.units_per_em());
        let scale = |fixed: freetype_sys::FT_Fixed| {
            let scaled = (fixed * units_per_em + (1 << 15)) >> 16;
            i32::try_from(scaled).unwrap_or(i32::MAX)
        };
        (scale(metrics.x_scale), scale(metrics.y_scale))
    }

    pub(crate) fn family_name(&self) -> String {
        let name = self.record().family_name;
        if name.is_null() {
            return String::new();
        }
        // SAFETY: FreeType keeps a NUL-terminated family name for the face's lifetime.
        unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned()
    }

    pub(crate) fn glyph_index(&self, codepoint: u32) -> Option<u32> {
        // SAFETY: `raw` is a live face.
        let glyph = unsafe {
            freetype_sys::FT_Get_Char_Index(self.raw, freetype_sys::FT_ULong::from(codepoint))
        };
        (glyph != 0).then_some(glyph)
    }

    pub(crate) fn has_color(&self) -> bool {
        self.record().face_flags & freetype_sys::FT_FACE_FLAG_COLOR != 0
    }

    pub(crate) fn is_color_glyph(&self, glyph: u32) -> bool {
        let mut flags = freetype_sys::FT_LOAD_RENDER | FT_LOAD_NO_SVG;
        if self.has_color() {
            flags |= freetype_sys::FT_LOAD_COLOR;
        }
        // SAFETY: `raw` is a live face.
        if unsafe { freetype_sys::FT_Load_Glyph(self.raw, glyph, flags) } != 0 {
            return false;
        }
        self.slot().bitmap.pixel_mode == FT_PIXEL_MODE_BGRA
    }

    fn slot(&self) -> &freetype_sys::FT_GlyphSlotRec {
        // SAFETY: an opened face always owns a glyph slot.
        unsafe { &*self.record().glyph }
    }

    fn slot_mut(&mut self) -> &mut freetype_sys::FT_GlyphSlotRec {
        // SAFETY: an opened face always owns a glyph slot; `&mut self` makes access exclusive.
        unsafe { &mut *self.record().glyph }
    }

    fn load_flags(&self, constrained: bool) -> freetype_sys::FT_Int32 {
        let flags = self.load_flags;
        let mut raw = FT_LOAD_NO_SVG;
        if self.has_color() {
            raw |= freetype_sys::FT_LOAD_COLOR;
        }
        if !flags.hinting || constrained {
            raw |= freetype_sys::FT_LOAD_NO_HINTING;
        }
        if flags.force_autohint {
            raw |= freetype_sys::FT_LOAD_FORCE_AUTOHINT;
        }
        if !flags.autohint {
            raw |= freetype_sys::FT_LOAD_NO_AUTOHINT;
        }
        raw | if flags.monochrome {
            freetype_sys::FT_LOAD_TARGET_MONO
        } else if flags.light {
            freetype_sys::FT_LOAD_TARGET_LIGHT
        } else {
            freetype_sys::FT_LOAD_TARGET_NORMAL
        }
    }

    fn load_glyph(&self, glyph: u32, constrained: bool) -> Result<(), RasterError> {
        // SAFETY: `raw` is a live face.
        let code =
            unsafe { freetype_sys::FT_Load_Glyph(self.raw, glyph, self.load_flags(constrained)) };
        if code == 0 {
            Ok(())
        } else {
            Err(RasterError::Load { glyph, code })
        }
    }

    fn units_per_em(&self) -> u16 {
        // SAFETY: `raw` is a live face; FreeType owns the returned table.
        let head = unsafe { freetype_sys::FT_Get_Sfnt_Table(self.raw, freetype_sys::FT_SFNT_HEAD) }
            .cast::<HeadPrefix>();
        if !head.is_null() {
            // SAFETY: a non-null 'head' table pointer is a TT_Header.
            return unsafe { (*head).units_per_em };
        }
        let record = self.record();
        if record.face_flags & freetype_sys::FT_FACE_FLAG_SCALABLE != 0 {
            record.units_per_EM
        } else {
            self.size_metrics().y_ppem
        }
    }

    /// Reads the measurements Ghostty derives cell metrics from.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn face_metrics(&self) -> FaceMetrics {
        let size_metrics = self.size_metrics();
        let px_per_em = f64::from(size_metrics.y_ppem);
        let px_per_unit = px_per_em / f64::from(self.units_per_em().max(1));

        // SAFETY: `raw` is a live face; FreeType owns the returned tables.
        let (os2, hhea, post) = unsafe {
            let os2 = freetype_sys::FT_Get_Sfnt_Table(self.raw, freetype_sys::FT_SFNT_OS2)
                .cast::<freetype_sys::TT_OS2>();
            let hhea = freetype_sys::FT_Get_Sfnt_Table(self.raw, freetype_sys::FT_SFNT_HHEA)
                .cast::<HheaPrefix>();
            let post = freetype_sys::FT_Get_Sfnt_Table(self.raw, freetype_sys::FT_SFNT_POST)
                .cast::<freetype_sys::TT_Postscript>();
            (
                os2.as_ref().filter(|os2| os2.version != 0xFFFF).copied(),
                hhea.as_ref().copied(),
                post.as_ref().copied(),
            )
        };

        let (ascent, descent, line_gap) = vertical_metrics(os2, hhea, size_metrics, px_per_unit);

        let (underline_position, underline_thickness) = post.map_or((None, None), |post| {
            let broken = post.underlineThickness == 0;
            let position = (!(broken && post.underlinePosition == 0))
                .then(|| f64::from(post.underlinePosition) * px_per_unit);
            let thickness = (!broken).then(|| f64::from(post.underlineThickness) * px_per_unit);
            (position, thickness)
        });
        let (strikethrough_position, strikethrough_thickness) = os2.map_or((None, None), |os2| {
            let broken = os2.yStrikeoutSize == 0;
            let position = (!(broken && os2.yStrikeoutPosition == 0))
                .then(|| f64::from(os2.yStrikeoutPosition) * px_per_unit);
            let thickness = (!broken).then(|| f64::from(os2.yStrikeoutSize) * px_per_unit);
            (position, thickness)
        });

        let mut widest = 0.0_f64;
        let mut top = 0.0_f64;
        let mut bottom = 0.0_f64;
        for character in u32::from(b' ')..127 {
            let Some(glyph) = self.glyph_index(character) else {
                continue;
            };
            if self.load_glyph(glyph, false).is_err() {
                continue;
            }
            let slot = self.slot();
            widest = widest.max(f26dot6(slot.advance.x));
            let rect = glyph_rect(slot);
            top = top.max(rect.y + rect.height);
            bottom = bottom.min(rect.y);
        }
        if widest == 0.0 {
            widest = f26dot6(size_metrics.max_advance);
        }
        let ascii_height = Some(top - bottom).filter(|height| *height > 0.0);

        let (cap_height, ex_height) = match os2 {
            Some(os2) if os2.version >= 2 => (
                Some(f64::from(os2.sCapHeight) * px_per_unit),
                Some(f64::from(os2.sxHeight) * px_per_unit),
            ),
            _ => (
                self.measured_height(u32::from(b'H')),
                self.measured_height(u32::from(b'x')),
            ),
        };

        let ic_width = self.glyph_index(0x6C34).and_then(|glyph| {
            self.load_glyph(glyph, false).ok()?;
            let slot = self.slot();
            let advance = f26dot6(slot.advance.x);
            (glyph_rect(slot).width <= advance).then_some(advance)
        });

        FaceMetrics {
            px_per_em,
            cell_width: widest,
            ascent,
            descent,
            line_gap,
            underline_position,
            underline_thickness,
            strikethrough_position,
            strikethrough_thickness,
            cap_height,
            ex_height,
            ascii_height,
            ic_width,
        }
    }

    fn measured_height(&self, codepoint: u32) -> Option<f64> {
        let glyph = self.glyph_index(codepoint)?;
        self.load_glyph(glyph, false).ok()?;
        Some(glyph_rect(self.slot()).height)
    }

    /// Rasterizes a glyph positioned in its cell, or `None` when it draws nothing.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn rasterize(
        &mut self,
        glyph: u32,
        options: &RasterOptions<'_>,
    ) -> Result<Option<RasterizedGlyph>, RasterError> {
        let constraint = options.constraint;
        self.load_glyph(glyph, constraint.does_anything())?;

        if self.synthetic.bold {
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let amount =
                (self.size_metrics().height as f64 * 64.0 / 2048.0).ceil() as freetype_sys::FT_Pos;
            // SAFETY: the slot holds the outline loaded above.
            unsafe {
                freetype_sys::FT_Outline_Embolden(&raw mut self.slot_mut().outline, amount);
            }
        }

        let rect = glyph_rect(self.slot());
        if rect.width < 0.25 || rect.height < 0.25 {
            return Ok(None);
        }

        let metrics = options.metrics;
        let cell_width = f64::from(metrics.cell_width);
        let cell_height = f64::from(metrics.cell_height);
        let cell_baseline = f64::from(metrics.cell_baseline);

        let constrained = constraint.constrain(
            GlyphRect {
                y: rect.y + cell_baseline,
                ..rect
            },
            metrics,
            options.span,
        );
        let GlyphRect {
            mut x,
            mut y,
            mut width,
            mut height,
        } = constrained;

        if constraint.size != ConstraintSize::Stretch && metrics.face_width < cell_width {
            x += ((cell_width - metrics.face_width) / 2.0).round();
        }

        let format = self.slot().format;
        if format == freetype_sys::FT_GLYPH_FORMAT_BITMAP {
            width = cell_width - (cell_width - width - x).round() - x.round();
            height = cell_height - (cell_height - height - y).round() - y.round();
            x = x.round();
            y = y.round();
        }

        let (bitmap, left, top) = match format {
            freetype_sys::FT_GLYPH_FORMAT_OUTLINE => {
                self.transform_outline(
                    rect,
                    GlyphRect {
                        x,
                        y,
                        width,
                        height,
                    },
                    cell_baseline,
                );
                let mode = if self.load_flags.monochrome {
                    freetype_sys::FT_RENDER_MODE_MONO
                } else {
                    freetype_sys::FT_RENDER_MODE_NORMAL
                };
                // SAFETY: the slot holds the transformed outline.
                let code = unsafe { freetype_sys::FT_Render_Glyph(self.slot_mut(), mode) };
                if code != 0 {
                    return Err(RasterError::Render { glyph, code });
                }
                let slot = self.slot();
                let bitmap = copy_dense(self.library.raw, &slot.bitmap, glyph)?;
                (bitmap, slot.bitmap_left, slot.bitmap_top)
            }
            freetype_sys::FT_GLYPH_FORMAT_BITMAP => {
                let source = copy_dense(self.library.raw, &self.slot().bitmap, glyph)?;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let (target_width, target_height) = (
                    width.round().max(0.0) as u32,
                    height.round().max(0.0) as u32,
                );
                let bitmap = resize_strike(&source, target_width, target_height)?;
                #[allow(clippy::cast_possible_truncation)]
                let top = (y - cell_baseline + height).floor() as i32;
                #[allow(clippy::cast_possible_truncation)]
                let left = x.floor() as i32;
                (bitmap, left, top)
            }
            other => {
                return Err(RasterError::UnsupportedFormat {
                    glyph,
                    format: other,
                });
            }
        };
        if bitmap.width() == 0 || bitmap.height() == 0 {
            return Ok(None);
        }
        let rows = i32::try_from(bitmap.height()).unwrap_or(i32::MAX);
        let cell_baseline = i32::try_from(metrics.cell_baseline).unwrap_or(i32::MAX);
        let bottom = top + cell_baseline - rows;
        Ok(Some(RasterizedGlyph {
            bitmap,
            offset_x: left,
            offset_y: bottom + rows,
        }))
    }

    /// Moves and scales outline points from `original` to `target`, and slants them
    /// for synthetic italics, in f64 for better precision than `FreeType`'s 16.16 matrix.
    fn transform_outline(&mut self, original: GlyphRect, target: GlyphRect, cell_baseline: f64) {
        let scale_x = target.width / original.width;
        let scale_y = target.height / original.height;
        let skew = if self.synthetic.italic {
            12.0_f64.to_radians().tan()
        } else {
            0.0
        };
        let outline = &mut self.slot_mut().outline;
        let count = usize::try_from(outline.n_points).unwrap_or(0);
        if outline.points.is_null() || count == 0 {
            return;
        }
        // SAFETY: FreeType allocates `n_points` points for the loaded outline.
        let points = unsafe { std::slice::from_raw_parts_mut(outline.points, count) };
        for point in points {
            let x = (f26dot6(point.x) - original.x) * scale_x + target.x;
            let y = (f26dot6(point.y) - original.y) * scale_y + target.y - cell_baseline;
            point.x = to_f26dot6(x + y * skew);
            point.y = to_f26dot6(y);
        }
    }
}

const USE_TYPO_METRICS: u16 = 1 << 7;

/// The 16.16 design coordinate requested for a variation axis.
fn requested_coordinate(
    axis: freetype_sys::FT_ULong,
    variations: &[FontVariation],
) -> Option<freetype_sys::FT_Fixed> {
    let variation = variations.iter().find(|variation| {
        freetype_sys::FT_ULong::from(u32::from_be_bytes(variation.axis)) == axis
    })?;
    #[allow(clippy::cast_possible_truncation)]
    Some((f64::from(variation.value) * 65536.0) as freetype_sys::FT_Fixed)
}

fn vertical_metrics(
    os2: Option<freetype_sys::TT_OS2>,
    hhea: Option<HheaPrefix>,
    size_metrics: freetype_sys::FT_Size_Metrics,
    px_per_unit: f64,
) -> (f64, f64, f64) {
    let Some(hhea) = hhea else {
        let ascender = f26dot6(size_metrics.ascender);
        let descender = f26dot6(size_metrics.descender);
        let height = f26dot6(size_metrics.height);
        return (ascender, descender, height + descender - ascender);
    };
    let scaled = |ascent: i32, descent: i32, gap: i32| {
        (
            f64::from(ascent) * px_per_unit,
            f64::from(descent) * px_per_unit,
            f64::from(gap) * px_per_unit,
        )
    };
    let hhea_metrics = scaled(
        hhea.ascender.into(),
        hhea.descender.into(),
        hhea.line_gap.into(),
    );
    let Some(os2) = os2 else {
        return hhea_metrics;
    };
    let typo_metrics = scaled(
        os2.sTypoAscender.into(),
        os2.sTypoDescender.into(),
        os2.sTypoLineGap.into(),
    );
    if os2.fsSelection & USE_TYPO_METRICS != 0 {
        return typo_metrics;
    }
    if hhea.ascender != 0 || hhea.descender != 0 {
        return hhea_metrics;
    }
    if os2.sTypoAscender != 0 || os2.sTypoDescender != 0 {
        return typo_metrics;
    }
    (
        f64::from(os2.usWinAscent) * px_per_unit,
        -f64::from(os2.usWinDescent) * px_per_unit,
        0.0,
    )
}

/// The outline's exact bounding box, or the slot metrics for bitmap glyphs.
fn glyph_rect(slot: &freetype_sys::FT_GlyphSlotRec) -> GlyphRect {
    if slot.format == freetype_sys::FT_GLYPH_FORMAT_OUTLINE {
        let mut bbox = freetype_sys::FT_BBox::default();
        // SAFETY: the slot holds a loaded outline.
        unsafe {
            freetype_sys::FT_Outline_Get_BBox(&raw const slot.outline, &raw mut bbox);
        }
        return GlyphRect {
            x: f26dot6(bbox.xMin),
            y: f26dot6(bbox.yMin),
            width: f26dot6(bbox.xMax - bbox.xMin),
            height: f26dot6(bbox.yMax - bbox.yMin),
        };
    }
    let metrics = slot.metrics;
    GlyphRect {
        x: f26dot6(metrics.horiBearingX),
        y: f26dot6(metrics.horiBearingY - metrics.height),
        width: f26dot6(metrics.width),
        height: f26dot6(metrics.height),
    }
}

#[allow(clippy::cast_precision_loss)]
fn f26dot6(value: freetype_sys::FT_Pos) -> f64 {
    value as f64 / 64.0
}

#[allow(clippy::cast_possible_truncation)]
fn to_f26dot6(value: f64) -> freetype_sys::FT_Pos {
    (value * 64.0).round() as freetype_sys::FT_Pos
}

/// Copies a `FreeType` bitmap into a dense grayscale or premultiplied RGBA bitmap,
/// expanding fewer-than-256 gray levels to the full range.
fn copy_dense(
    library: freetype_sys::FT_Library,
    source: &freetype_sys::FT_Bitmap,
    glyph: u32,
) -> Result<Bitmap, RasterError> {
    let mode = source.pixel_mode;
    if mode == FT_PIXEL_MODE_BGRA {
        return copy_rows(source, AtlasFormat::Rgba, glyph);
    }
    if mode == FT_PIXEL_MODE_GRAY {
        let mut bitmap = copy_rows(source, AtlasFormat::Grayscale, glyph)?;
        expand_gray_levels(&mut bitmap, source.num_grays);
        return Ok(bitmap);
    }
    if !matches!(
        mode,
        FT_PIXEL_MODE_MONO | FT_PIXEL_MODE_GRAY2 | FT_PIXEL_MODE_GRAY4
    ) {
        return Err(RasterError::UnsupportedPixelMode { glyph, mode });
    }
    let mut converted = ConvertedBitmap::new(library);
    // SAFETY: both bitmaps are initialized; FreeType allocates the target buffer.
    let code = unsafe { FT_Bitmap_Convert(library, source, &raw mut converted.bitmap, 1) };
    if code != 0 {
        return Err(RasterError::Render { glyph, code });
    }
    let mut bitmap = copy_rows(&converted.bitmap, AtlasFormat::Grayscale, glyph)?;
    expand_gray_levels(&mut bitmap, converted.bitmap.num_grays);
    Ok(bitmap)
}

fn copy_rows(
    source: &freetype_sys::FT_Bitmap,
    format: AtlasFormat,
    glyph: u32,
) -> Result<Bitmap, RasterError> {
    let width = u32::try_from(source.width).unwrap_or(0);
    let height = u32::try_from(source.rows).unwrap_or(0);
    let row_bytes = width as usize * format.bytes_per_pixel();
    let pitch = usize::try_from(source.pitch).map_err(|_| RasterError::UnsupportedPixelMode {
        glyph,
        mode: source.pixel_mode,
    })?;
    let mut pixels = Vec::with_capacity(row_bytes * height as usize);
    if row_bytes > 0 && height > 0 && !source.buffer.is_null() {
        // SAFETY: FreeType bitmaps hold `rows` rows of `pitch` bytes each.
        let buffer = unsafe { std::slice::from_raw_parts(source.buffer, pitch * height as usize) };
        for row in buffer.chunks_exact(pitch) {
            pixels.extend_from_slice(&row[..row_bytes]);
        }
    }
    if format == AtlasFormat::Rgba {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    let pixels = if pixels.len() == row_bytes * height as usize {
        pixels
    } else {
        Vec::new()
    };
    let (width, height) = if pixels.is_empty() {
        (0, 0)
    } else {
        (width, height)
    };
    Ok(Bitmap::new(width, height, format, pixels)?)
}

fn expand_gray_levels(bitmap: &mut Bitmap, levels: i16) {
    if !(2..256).contains(&levels) {
        return;
    }
    let factor = u8::try_from(255 / (levels - 1)).unwrap_or(1);
    let (width, height, format) = (bitmap.width(), bitmap.height(), bitmap.format());
    let mut pixels = bitmap.pixels().to_vec();
    for pixel in &mut pixels {
        *pixel = pixel.saturating_mul(factor);
    }
    if let Ok(expanded) = Bitmap::new(width, height, format, pixels) {
        *bitmap = expanded;
    }
}

/// A bitmap allocated by `FT_Bitmap_Convert`, released on drop.
struct ConvertedBitmap {
    library: freetype_sys::FT_Library,
    bitmap: freetype_sys::FT_Bitmap,
}

impl ConvertedBitmap {
    fn new(library: freetype_sys::FT_Library) -> Self {
        let mut bitmap = freetype_sys::FT_Bitmap {
            rows: 0,
            width: 0,
            pitch: 0,
            buffer: ptr::null_mut(),
            num_grays: 0,
            pixel_mode: 0,
            palette_mode: 0,
            palette: ptr::null_mut(),
        };
        // SAFETY: FT_Bitmap_Init only writes the struct.
        unsafe {
            FT_Bitmap_Init(&raw mut bitmap);
        }
        Self { library, bitmap }
    }
}

impl Drop for ConvertedBitmap {
    fn drop(&mut self) {
        // SAFETY: the bitmap was initialized and possibly filled by this library.
        unsafe {
            FT_Bitmap_Done(self.library, &raw mut self.bitmap);
        }
    }
}

const FT_LOAD_NO_SVG: freetype_sys::FT_Int32 = 1 << 24;
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
const FT_PIXEL_MODE_MONO: c_char = freetype_sys::FT_PIXEL_MODE_MONO as c_char;
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
const FT_PIXEL_MODE_GRAY: c_char = freetype_sys::FT_PIXEL_MODE_GRAY as c_char;
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
const FT_PIXEL_MODE_GRAY2: c_char = freetype_sys::FT_PIXEL_MODE_GRAY2 as c_char;
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
const FT_PIXEL_MODE_GRAY4: c_char = freetype_sys::FT_PIXEL_MODE_GRAY4 as c_char;
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
const FT_PIXEL_MODE_BGRA: c_char = freetype_sys::FT_PIXEL_MODE_BGRA as c_char;

/// The leading fields of `FreeType`'s `TT_HoriHeader`.
#[repr(C)]
#[derive(Clone, Copy)]
struct HheaPrefix {
    _version: freetype_sys::FT_Fixed,
    ascender: freetype_sys::FT_Short,
    descender: freetype_sys::FT_Short,
    line_gap: freetype_sys::FT_Short,
}

/// The leading fields of `FreeType`'s `TT_Header`.
#[repr(C)]
struct HeadPrefix {
    _versions: [freetype_sys::FT_Fixed; 2],
    _checksum_and_magic: [freetype_sys::FT_Long; 2],
    _flags: freetype_sys::FT_UShort,
    units_per_em: freetype_sys::FT_UShort,
}

// Bitmap helpers missing from freetype-sys, resolved from the same system libfreetype.
unsafe extern "C" {
    fn FT_Bitmap_Init(bitmap: *mut freetype_sys::FT_Bitmap);
    fn FT_Bitmap_Convert(
        library: freetype_sys::FT_Library,
        source: *const freetype_sys::FT_Bitmap,
        target: *mut freetype_sys::FT_Bitmap,
        alignment: freetype_sys::FT_Int,
    ) -> freetype_sys::FT_Error;
    fn FT_Bitmap_Done(
        library: freetype_sys::FT_Library,
        bitmap: *mut freetype_sys::FT_Bitmap,
    ) -> freetype_sys::FT_Error;
}
