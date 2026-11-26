//! Ordered faces per style with lazy loading and fallback size normalization.
//!
//! Follows Ghostty 1.4.0's `src/font/Collection.zig` (see `LICENSE-GHOSTTY`).

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use super::{
    FontSize, FontStyle, FreetypeLoadFlags, Presentation, SyntheticStyles,
    discovery::DiscoveredFace,
    embedded::EmbeddedFont,
    face::{Face, FontData, FontLoadError, FreetypeLibrary, Synthetic},
};
use crate::metrics::FaceMetrics;

/// Largest font file the collection reads into memory.
const FONT_FILE_BYTES_MAX: u64 = 256 * 1024 * 1024;

/// Most faces one style may hold, so runaway fallback discovery stays bounded.
const STYLE_FACES_MAX: usize = 1024;

/// A face's position in the collection.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FontIndex {
    style: FontStyle,
    position: u16,
}

impl FontIndex {
    /// The first regular face, which defines the cell metrics.
    pub const PRIMARY: Self = Self {
        style: FontStyle::Regular,
        position: 0,
    };

    /// The renderer's own sprites, such as underlines, cursors, and box-drawing characters; it
    /// names no face, because style lists never reach this position.
    pub const SPRITE: Self = Self {
        style: FontStyle::Regular,
        position: u16::MAX,
    };

    /// The style list holding the face.
    #[must_use]
    pub fn style(self) -> FontStyle {
        self.style
    }

    /// A number unique to the face, for keys that pack it beside other numbers.
    pub(crate) fn cache_bits(self) -> u64 {
        (self.style.position() as u64) << 16 | u64::from(self.position)
    }
}

/// How a fallback face's size is normalized against the primary face.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum SizeAdjustment {
    /// Keep the configured size.
    #[default]
    None,
    /// Match the CJK ideograph width, falling back to ex height.
    IcWidth,
    /// Match the lowercase height, falling back to cap height.
    ExHeight,
    /// Match the capital height, falling back to line height.
    CapHeight,
    /// Match the line height.
    LineHeight,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PresentationMode {
    /// Only faces whose glyph has this presentation.
    Explicit(Presentation),
    /// The codepoint's default presentation; primary faces accept either.
    Default(Presentation),
    /// Any presentation.
    Any,
}

enum FaceSource {
    Deferred(DiscoveredFace),
    Loaded(Face),
    Failed,
}

enum Scale {
    Pending(SizeAdjustment),
    Factor(f64),
}

/// How an unopened face reports whether a glyph is text or emoji.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PresentationSource {
    /// Fontconfig's emoji language tag, as Ghostty does for discovered faces.
    FontconfigLanguage,
    /// The rendered glyph's color, as Ghostty does for the faces it embeds; the face
    /// opens when a covered codepoint needs a presentation check.
    GlyphColor,
}

struct Entry {
    source: FaceSource,
    fallback: bool,
    scale: Scale,
    presentation_source: PresentationSource,
}

impl Entry {
    fn requested_presentation(&self, mode: PresentationMode) -> Option<Presentation> {
        match mode {
            PresentationMode::Default(presentation) if self.fallback => Some(presentation),
            PresentationMode::Default(_) | PresentationMode::Any => None,
            PresentationMode::Explicit(presentation) => Some(presentation),
        }
    }

    /// Whether answering needs the face opened first.
    fn needs_open(&self, codepoint: u32, mode: PresentationMode) -> bool {
        self.presentation_source == PresentationSource::GlyphColor
            && self.requested_presentation(mode).is_some()
            && matches!(&self.source, FaceSource::Deferred(face) if face.has_codepoint(codepoint, None))
    }

    fn has_codepoint(&self, codepoint: u32, mode: PresentationMode) -> bool {
        let presentation = self.requested_presentation(mode);
        match &self.source {
            FaceSource::Deferred(face) => face.has_codepoint(codepoint, presentation),
            FaceSource::Loaded(face) => {
                let Some(glyph) = face.glyph_index(codepoint) else {
                    return false;
                };
                presentation.is_none_or(|presentation| {
                    let color = face.has_color() && face.is_color_glyph(glyph);
                    color == (presentation == Presentation::Emoji)
                })
            }
            FaceSource::Failed => false,
        }
    }
}

enum Slot {
    Entry(Entry),
    /// Uses the entry at this style list and position.
    Alias {
        style: usize,
        position: usize,
    },
}

pub(crate) struct Collection {
    library: Rc<FreetypeLibrary>,
    styles: [Vec<Slot>; 4],
    files: HashMap<PathBuf, FontData>,
    size: FontSize,
    load_flags: FreetypeLoadFlags,
    primary_metrics: Option<FaceMetrics>,
}

impl Collection {
    pub(crate) fn new(
        size: FontSize,
        load_flags: FreetypeLoadFlags,
    ) -> Result<Self, FontLoadError> {
        Ok(Self {
            library: FreetypeLibrary::new()?,
            styles: Default::default(),
            files: HashMap::new(),
            size,
            load_flags,
            primary_metrics: None,
        })
    }

    pub(crate) fn size(&self) -> FontSize {
        self.size
    }

    pub(crate) fn style_len(&self, style: FontStyle) -> usize {
        self.styles[style.position()].len()
    }

    pub(crate) fn add_deferred(
        &mut self,
        style: FontStyle,
        face: DiscoveredFace,
        fallback: bool,
        adjustment: SizeAdjustment,
        presentation_source: PresentationSource,
    ) -> Option<FontIndex> {
        self.push(
            style,
            Slot::Entry(Entry {
                source: FaceSource::Deferred(face),
                fallback,
                scale: Scale::Pending(adjustment),
                presentation_source,
            }),
        )
    }

    /// Opens a compiled-in font as a regular fallback at its own size, as Ghostty adds the fonts
    /// it embeds.
    pub(crate) fn add_embedded(
        &mut self,
        font: EmbeddedFont,
    ) -> Result<Option<FontIndex>, FontLoadError> {
        let data: FontData = Arc::new(font.data());
        let face = Face::open(&self.library, data, 0, self.size, self.load_flags)?;
        Ok(self.push(
            FontStyle::Regular,
            Slot::Entry(Entry {
                source: FaceSource::Loaded(face),
                fallback: true,
                scale: Scale::Factor(1.0),
                presentation_source: PresentationSource::GlyphColor,
            }),
        ))
    }

    fn push(&mut self, style: FontStyle, slot: Slot) -> Option<FontIndex> {
        let list = &mut self.styles[style.position()];
        if list.len() >= STYLE_FACES_MAX {
            return None;
        }
        let position = u16::try_from(list.len()).ok()?;
        list.push(slot);
        Some(FontIndex { style, position })
    }

    fn entry(&self, index: FontIndex) -> Option<&Entry> {
        let (style, position) = self.resolve_alias(index)?;
        match self.styles[style].get(position)? {
            Slot::Entry(entry) => Some(entry),
            Slot::Alias { .. } => None,
        }
    }

    fn resolve_alias(&self, index: FontIndex) -> Option<(usize, usize)> {
        match self.styles[index.style.position()].get(usize::from(index.position))? {
            Slot::Entry(_) => Some((index.style.position(), usize::from(index.position))),
            Slot::Alias { style, position } => Some((*style, *position)),
        }
    }

    /// The family name of the face at `index`.
    pub(crate) fn family(&self, index: FontIndex) -> Option<String> {
        match &self.entry(index)?.source {
            FaceSource::Deferred(face) => Some(face.family()),
            FaceSource::Loaded(face) => Some(face.family_name()),
            FaceSource::Failed => None,
        }
    }

    /// The first face in the style list that covers the codepoint.
    pub(crate) fn index_for(
        &mut self,
        codepoint: u32,
        style: FontStyle,
        mode: PresentationMode,
    ) -> Option<FontIndex> {
        (0..self.style_len(style)).find_map(|position| {
            let index = FontIndex {
                style,
                position: u16::try_from(position).ok()?,
            };
            self.has_codepoint(index, codepoint, mode).then_some(index)
        })
    }

    pub(crate) fn has_codepoint(
        &mut self,
        index: FontIndex,
        codepoint: u32,
        mode: PresentationMode,
    ) -> bool {
        if self
            .entry(index)
            .is_some_and(|entry| entry.needs_open(codepoint, mode))
            && let Err(error) = self.face(index)
        {
            tracing::warn!(%error, "font face failed to load");
        }
        self.entry(index)
            .is_some_and(|entry| entry.has_codepoint(codepoint, mode))
    }

    /// The loaded face, opening a deferred face first. A face that fails to open
    /// stays failed and covers nothing.
    pub(crate) fn face(&mut self, index: FontIndex) -> Result<Option<&mut Face>, FontLoadError> {
        let Some((style, position)) = self.resolve_alias(index) else {
            return Ok(None);
        };
        let needs_load = matches!(
            &self.styles[style][position],
            Slot::Entry(Entry {
                source: FaceSource::Deferred(_),
                ..
            })
        );
        if needs_load {
            let loaded = self.load_deferred(style, position);
            let Slot::Entry(entry) = &mut self.styles[style][position] else {
                return Ok(None);
            };
            match loaded {
                Ok((face, factor)) => {
                    entry.source = FaceSource::Loaded(face);
                    entry.scale = Scale::Factor(factor);
                }
                Err(error) => {
                    entry.source = FaceSource::Failed;
                    return Err(error);
                }
            }
        }
        match &mut self.styles[style][position] {
            Slot::Entry(Entry {
                source: FaceSource::Loaded(face),
                ..
            }) => Ok(Some(face)),
            _ => Ok(None),
        }
    }

    fn load_deferred(
        &mut self,
        style: usize,
        position: usize,
    ) -> Result<(Face, f64), FontLoadError> {
        let Slot::Entry(Entry {
            source: FaceSource::Deferred(discovered),
            scale,
            ..
        }) = &self.styles[style][position]
        else {
            return Err(FontLoadError::MissingPath);
        };
        let path = discovered.path().ok_or(FontLoadError::MissingPath)?;
        let index = discovered.index();
        let variations = discovered.variations().to_vec();
        let primary = (FontStyle::Regular.position(), 0);
        let adjustment = match scale {
            // The primary face is what size adjustments match, so it keeps its own size.
            Scale::Pending(_) if (style, position) == primary => None,
            Scale::Pending(adjustment) => Some(*adjustment),
            Scale::Factor(_) => None,
        };
        let existing_factor = match scale {
            Scale::Factor(factor) => *factor,
            Scale::Pending(_) => 1.0,
        };

        let data = self.file(&path)?;
        let mut face = Face::open(&self.library, data, index, self.size, self.load_flags)?;
        face.set_variations(&variations)?;
        let factor = match adjustment {
            Some(adjustment) => self.scale_factor(&face.face_metrics(), adjustment),
            None => existing_factor,
        };
        #[allow(clippy::float_cmp)]
        let rescaled = factor != 1.0;
        if rescaled {
            face.set_size(self.size.scaled(factor))?;
        }
        Ok((face, factor))
    }

    fn file(&mut self, path: &Path) -> Result<FontData, FontLoadError> {
        if let Some(data) = self.files.get(path) {
            return Ok(Arc::clone(data));
        }
        let read_error = |source| FontLoadError::Read {
            path: path.to_path_buf(),
            source,
        };
        let length = fs::metadata(path).map_err(read_error)?.len();
        if length > FONT_FILE_BYTES_MAX {
            return Err(FontLoadError::FileTooLarge {
                path: path.to_path_buf(),
                limit_bytes: FONT_FILE_BYTES_MAX,
            });
        }
        let data: FontData = Arc::new(fs::read(path).map_err(read_error)?);
        self.files.insert(path.to_path_buf(), Arc::clone(&data));
        Ok(data)
    }

    /// The size factor that matches a fallback face's metric to the primary face.
    fn scale_factor(&mut self, face: &FaceMetrics, adjustment: SizeAdjustment) -> f64 {
        if adjustment == SizeAdjustment::None {
            return 1.0;
        }
        let Some(primary) = self.primary_metrics() else {
            return 1.0;
        };
        let primary_scale = 1.0 / primary.px_per_em;
        let face_scale = 1.0 / face.px_per_em;
        let mut adjustment = adjustment;
        let (primary_metric, face_metric) = loop {
            match adjustment {
                SizeAdjustment::IcWidth if face.ic_width.is_none_or(|width| width <= 0.0) => {
                    adjustment = SizeAdjustment::ExHeight;
                }
                SizeAdjustment::IcWidth => {
                    break (primary.ic_width_or_estimate(), face.ic_width_or_estimate());
                }
                SizeAdjustment::ExHeight if face.ex_height.is_none_or(|height| height <= 0.0) => {
                    adjustment = SizeAdjustment::CapHeight;
                }
                SizeAdjustment::ExHeight => {
                    break (
                        primary.ex_height_or_estimate(),
                        face.ex_height_or_estimate(),
                    );
                }
                SizeAdjustment::CapHeight if face.cap_height.is_none_or(|height| height <= 0.0) => {
                    adjustment = SizeAdjustment::LineHeight;
                }
                SizeAdjustment::CapHeight => {
                    break (
                        primary.cap_height_or_estimate(),
                        face.cap_height_or_estimate(),
                    );
                }
                SizeAdjustment::LineHeight | SizeAdjustment::None => {
                    break (primary.line_height(), face.line_height());
                }
            }
        };
        let factor = (primary_metric * primary_scale) / (face_metric * face_scale);
        if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        }
    }

    fn primary_metrics(&mut self) -> Option<FaceMetrics> {
        if self.primary_metrics.is_none() {
            let primary = FontIndex {
                style: FontStyle::Regular,
                position: 0,
            };
            let metrics = self.face(primary).ok().flatten()?.face_metrics();
            self.primary_metrics = Some(metrics);
        }
        self.primary_metrics
    }

    /// Recomputes the primary face's measurements at the current size.
    pub(crate) fn refresh_primary_metrics(&mut self) -> Result<Option<FaceMetrics>, FontLoadError> {
        self.primary_metrics = None;
        let primary = FontIndex {
            style: FontStyle::Regular,
            position: 0,
        };
        let Some(face) = self.face(primary)? else {
            return Ok(None);
        };
        let metrics = face.face_metrics();
        self.primary_metrics = Some(metrics);
        Ok(Some(metrics))
    }

    /// Fills empty bold, italic, and bold-italic lists with synthetic faces or
    /// aliases, as Ghostty's `completeStyles` does.
    pub(crate) fn complete_styles(&mut self, synthetic: SyntheticStyles) {
        if FontStyle::ALL
            .iter()
            .all(|style| self.style_len(*style) > 0)
        {
            return;
        }
        let Some(regular) = self.text_regular_position() else {
            return;
        };
        let regular = (FontStyle::Regular.position(), regular);
        let have_bold = self.style_len(FontStyle::Bold) > 0;
        let add_italic = Synthetic {
            bold: false,
            italic: true,
        };
        let add_bold = Synthetic {
            bold: true,
            italic: false,
        };

        if self.style_len(FontStyle::Italic) == 0 {
            self.add_synthetic_or_alias(FontStyle::Italic, regular, synthetic.italic, add_italic);
        }
        if !have_bold {
            self.add_synthetic_or_alias(FontStyle::Bold, regular, synthetic.bold, add_bold);
        }
        if self.style_len(FontStyle::BoldItalic) > 0 {
            return;
        }
        if !synthetic.bold_italic {
            self.push_alias(FontStyle::BoldItalic, regular);
            return;
        }
        if have_bold
            && let Some(face) = self.synthesize((FontStyle::Bold.position(), 0), add_italic)
        {
            self.push_loaded(FontStyle::BoldItalic, face);
            return;
        }
        let italic = self
            .resolve_alias(FontIndex {
                style: FontStyle::Italic,
                position: 0,
            })
            .unwrap_or(regular);
        match self.synthesize(italic, add_bold) {
            Some(face) => self.push_loaded(FontStyle::BoldItalic, face),
            None => self.push_alias(FontStyle::BoldItalic, italic),
        }
    }

    fn add_synthetic_or_alias(
        &mut self,
        style: FontStyle,
        base: (usize, usize),
        allowed: bool,
        synthetic: Synthetic,
    ) {
        if allowed && let Some(face) = self.synthesize(base, synthetic) {
            self.push_loaded(style, face);
        } else {
            self.push_alias(style, base);
        }
    }

    fn push_alias(&mut self, style: FontStyle, (target_style, position): (usize, usize)) {
        self.push(
            style,
            Slot::Alias {
                style: target_style,
                position,
            },
        );
    }

    fn push_loaded(&mut self, style: FontStyle, face: Face) {
        self.push(
            style,
            Slot::Entry(Entry {
                source: FaceSource::Loaded(face),
                fallback: false,
                scale: Scale::Factor(1.0),
                presentation_source: PresentationSource::GlyphColor,
            }),
        );
    }

    /// A copy of the face at `base` with `synthetic` added to any synthesis it has.
    fn synthesize(&mut self, base: (usize, usize), synthetic: Synthetic) -> Option<Face> {
        let (style, position) = base;
        let index = FontIndex {
            style: FontStyle::ALL[style],
            position: u16::try_from(position).ok()?,
        };
        let face = self.face(index).ok().flatten()?;
        face.synthesized(synthetic).ok()
    }

    /// The first regular face that is not a color-only font.
    fn text_regular_position(&mut self) -> Option<usize> {
        (0..self.style_len(FontStyle::Regular)).find(|position| {
            let Ok(position16) = u16::try_from(*position) else {
                return false;
            };
            let index = FontIndex {
                style: FontStyle::Regular,
                position: position16,
            };
            matches!(self.face(index), Ok(Some(face)) if !face.has_color() || face.glyph_index(u32::from('A')).is_some())
        })
    }

    /// Resizes every loaded face, keeping each fallback's normalization factor. Ghostty builds a
    /// new grid for a new size, so each face is sized as if it had opened at `size` first.
    pub(crate) fn set_size(&mut self, size: FontSize) -> Result<(), FontLoadError> {
        self.size = size;
        let loaded = self
            .styles
            .iter_mut()
            .flatten()
            .filter_map(|slot| match slot {
                Slot::Entry(Entry {
                    source: FaceSource::Loaded(face),
                    scale,
                    ..
                }) => Some((face, scale)),
                _ => None,
            });
        for (face, scale) in loaded {
            let factor = match scale {
                Scale::Factor(factor) => *factor,
                Scale::Pending(_) => 1.0,
            };
            face.set_opening_size(size)?;
            #[allow(clippy::float_cmp)]
            if factor != 1.0 {
                face.set_size(size.scaled(factor))?;
            }
        }
        Ok(())
    }
}
