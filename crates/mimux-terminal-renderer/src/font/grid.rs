//! The font grid: face selection per codepoint, cell metrics, and glyph atlases.
//!
//! Combines Ghostty 1.4.0's `SharedGridSet` collection setup, `CodepointResolver`,
//! and `SharedGrid` caches (see `LICENSE-GHOSTTY`). Ghostty embeds `JetBrains Mono`,
//! Symbols Nerd Font, and the Noto emoji fonts as fallbacks; the grid embeds the symbol and
//! emoji fonts the same way and discovers `JetBrains Mono` through fontconfig.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

use thiserror::Error;
use unicode_properties::{EmojiStatus, UnicodeEmoji};

pub use super::collection::FontIndex;
use super::{
    FontSize, FontStyle, FontVariation, FreetypeLoadFlags, Presentation, SyntheticStyles,
    collection::{Collection, PresentationMode, PresentationSource, SizeAdjustment},
    discovery::{DiscoveryError, FontDescriptor, FontDiscovery},
    embedded::EmbeddedFont,
    face::{Face, FontLoadError, RasterError, RasterOptions},
};
use crate::{
    atlas::{Atlas, AtlasFormat, AtlasInsertError, AtlasRegion, Bitmap},
    glyph::constraint::{
        CellSpan, ConstraintAlign, ConstraintHeight, ConstraintSize, GlyphConstraint,
    },
    key_hash::KeyHashMap,
    metrics::{CellMetrics, MetricModifiers},
    sprite::{Sprite, SpriteCodepoint, rasterize_sprite},
};

/// Hands every grid a distinct [`FontGridId`].
static NEXT_FONT_GRID_ID: AtomicU64 = AtomicU64::new(0);

/// Tells grids apart, so glyph placements and uploaded atlases from a replaced grid are not
/// mistaken for the current grid's.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FontGridId(u64);

/// How a style picks its faces, matching Ghostty's `font-style*` settings.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum StyleSelection {
    /// Ask fontconfig for the style's weight and slant.
    #[default]
    Default,
    /// Render this style with the regular faces.
    Disabled,
    /// Ask fontconfig for this named style, such as `Medium Italic`.
    Named(String),
}

/// Faces requested for one style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleFonts {
    /// Families in priority order; an empty list reuses the regular families.
    pub families: Vec<String>,
    /// Style selection.
    pub selection: StyleSelection,
    /// Variable font axes.
    pub variations: Vec<FontVariation>,
}

/// A codepoint range rendered with a specific family (Ghostty's `font-codepoint-map`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodepointFont {
    first: u32,
    last: u32,
    family: String,
}

/// The range is empty because it ends before it starts.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("codepoint range U+{first:X}..U+{last:X} ends before it starts")]
pub struct CodepointRangeError {
    first: u32,
    last: u32,
}

impl CodepointFont {
    /// Maps `first..=last` to `family`.
    pub fn new(first: u32, last: u32, family: String) -> Result<Self, CodepointRangeError> {
        if first > last {
            return Err(CodepointRangeError { first, last });
        }
        Ok(Self {
            first,
            last,
            family,
        })
    }

    fn contains(&self, codepoint: u32) -> bool {
        (self.first..=self.last).contains(&codepoint)
    }
}

/// A family appended after the configured faces, standing in for a font Ghostty embeds.
#[derive(Clone, Debug, PartialEq)]
pub struct FallbackFamily {
    /// Family name; the best-matching installed face of this family is used.
    pub family: String,
    /// Style list the face joins.
    pub style: FontStyle,
    /// Size normalization against the primary face.
    pub size_adjustment: SizeAdjustment,
}

/// Texture sizes for each glyph atlas.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AtlasLimits {
    initial_size: u32,
    max_size: u32,
}

/// Atlas sizes must hold at least one pixel inside the border and not shrink.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("atlas sizes must satisfy 3 <= initial ({initial_size}) <= max ({max_size})")]
pub struct AtlasLimitsError {
    initial_size: u32,
    max_size: u32,
}

impl AtlasLimits {
    /// Atlases start at `initial_size` pixels square and double up to `max_size`;
    /// a full atlas at `max_size` is cleared and refilled.
    pub fn new(initial_size: u32, max_size: u32) -> Result<Self, AtlasLimitsError> {
        if initial_size < 3 || initial_size > max_size {
            return Err(AtlasLimitsError {
                initial_size,
                max_size,
            });
        }
        Ok(Self {
            initial_size,
            max_size,
        })
    }
}

impl Default for AtlasLimits {
    /// Ghostty's 512-pixel start, capped at the 4096 pixels every GL 4.3 driver supports.
    fn default() -> Self {
        Self {
            initial_size: 512,
            max_size: 4096,
        }
    }
}

/// Everything the grid needs to choose and size faces.
#[derive(Clone, Debug, PartialEq)]
pub struct FontGridConfig {
    /// Regular faces.
    pub regular: StyleFonts,
    /// Bold faces.
    pub bold: StyleFonts,
    /// Italic faces.
    pub italic: StyleFonts,
    /// Bold italic faces.
    pub bold_italic: StyleFonts,
    /// Font size and resolution.
    pub size: FontSize,
    /// `FreeType` hinting.
    pub load_flags: FreetypeLoadFlags,
    /// Synthetic styles allowed for missing faces.
    pub synthetic: SyntheticStyles,
    /// `adjust-*` metric modifiers.
    pub metric_modifiers: MetricModifiers,
    /// Codepoint ranges pinned to families; later entries win.
    pub codepoint_fonts: Vec<CodepointFont>,
    /// Families appended after the configured faces.
    pub fallbacks: Vec<FallbackFamily>,
    /// Compiled-in fonts appended after `fallbacks`.
    pub embedded_fonts: Vec<EmbeddedFont>,
    /// Glyph atlas sizes.
    pub atlas_limits: AtlasLimits,
}

impl FontGridConfig {
    /// Ghostty's defaults for the size, with no configured families.
    #[must_use]
    pub fn new(size: FontSize) -> Self {
        Self {
            regular: StyleFonts::default(),
            bold: StyleFonts::default(),
            italic: StyleFonts::default(),
            bold_italic: StyleFonts::default(),
            size,
            load_flags: FreetypeLoadFlags::default(),
            synthetic: SyntheticStyles::default(),
            metric_modifiers: MetricModifiers::default(),
            codepoint_fonts: Vec::new(),
            fallbacks: ghostty_embedded_fallbacks(),
            embedded_fonts: EmbeddedFont::GHOSTTY.to_vec(),
            atlas_limits: AtlasLimits::default(),
        }
    }

    fn style(&self, style: FontStyle) -> &StyleFonts {
        match style {
            FontStyle::Regular => &self.regular,
            FontStyle::Bold => &self.bold,
            FontStyle::Italic => &self.italic,
            FontStyle::BoldItalic => &self.bold_italic,
        }
    }

    /// Fontconfig queries for a style, reusing the regular families when the
    /// style names none, as Ghostty's configuration does.
    fn descriptors(&self, style: FontStyle) -> Vec<FontDescriptor> {
        let fonts = self.style(style);
        let families = if fonts.families.is_empty() {
            &self.regular.families
        } else {
            &fonts.families
        };
        let named = match &fonts.selection {
            StyleSelection::Named(name) => Some(name.clone()),
            StyleSelection::Default | StyleSelection::Disabled => None,
        };
        families
            .iter()
            .map(|family| FontDescriptor {
                family: Some(family.clone()),
                style: named.clone(),
                codepoint: None,
                size_points: Some(self.size.points()),
                bold: style.is_bold() && named.is_none(),
                italic: style.is_italic() && named.is_none(),
                variations: fonts.variations.clone(),
            })
            .collect()
    }
}

/// The fonts Ghostty 1.4.0 embeds after the configured families that the grid discovers through
/// fontconfig rather than embedding: the `JetBrains Mono` styles. [`EmbeddedFont::GHOSTTY`]
/// follows them.
#[must_use]
pub fn ghostty_embedded_fallbacks() -> Vec<FallbackFamily> {
    let jetbrains = |style| FallbackFamily {
        family: "JetBrains Mono".to_owned(),
        style,
        size_adjustment: SizeAdjustment::IcWidth,
    };
    vec![
        jetbrains(FontStyle::Regular),
        jetbrains(FontStyle::Bold),
        jetbrains(FontStyle::Italic),
        jetbrains(FontStyle::BoldItalic),
    ]
}

/// The grid could not be built or resized.
#[derive(Debug, Error)]
pub enum FontGridError {
    /// Fontconfig failed.
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
    /// A face could not be opened.
    #[error(transparent)]
    Load(#[from] FontLoadError),
    /// No configured or fallback face could be opened as the primary face.
    #[error("no font is available for the terminal grid")]
    NoPrimaryFont,
}

/// A glyph could not be placed in an atlas.
#[derive(Debug, Error)]
pub enum RenderGlyphError {
    /// The face could not be opened.
    #[error(transparent)]
    Load(#[from] FontLoadError),
    /// The face's glyph could not be rasterized.
    #[error(transparent)]
    Raster(#[from] RasterError),
    /// The font index does not name a face.
    #[error("font index {0:?} names no face")]
    UnknownFont(FontIndex),
    /// The bitmap does not belong in the chosen atlas.
    #[error(transparent)]
    Atlas(AtlasInsertError),
    /// The glyph is larger than an atlas can ever be.
    #[error("a {width}x{height} glyph does not fit an empty {limit}-pixel atlas")]
    TooLarge {
        /// Glyph width.
        width: u32,
        /// Glyph height.
        height: u32,
        /// Largest atlas size.
        limit: u32,
    },
}

/// Which atlas holds a glyph.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AtlasKind {
    /// Coverage glyphs tinted with the cell's foreground.
    Grayscale,
    /// Premultiplied color glyphs.
    Color,
}

/// How a glyph is fitted to its cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphRenderOptions {
    /// Sizing and alignment.
    pub constraint: GlyphConstraint,
    /// Cells the constraint may use.
    pub constraint_span: CellSpan,
}

/// A rasterized glyph's atlas placement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderedGlyph {
    /// Atlas holding the bitmap.
    pub atlas: AtlasKind,
    /// Bitmap region; empty for glyphs that draw nothing.
    pub region: AtlasRegion,
    /// Distance from the cell's left edge to the bitmap's left edge.
    pub offset_x: i32,
    /// Distance from the cell's bottom edge up to the bitmap's top edge.
    pub offset_y: i32,
    /// Whether the glyph is text or a color emoji.
    pub presentation: Presentation,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct CodepointKey {
    codepoint: u32,
    style: FontStyle,
    presentation: Option<Presentation>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct GlyphKey {
    font: FontIndex,
    glyph: u32,
    constraint_values: [u64; 9],
    constraint_rules: (
        ConstraintSize,
        ConstraintAlign,
        ConstraintAlign,
        CellSpan,
        ConstraintHeight,
    ),
    span: CellSpan,
}

impl GlyphKey {
    fn new(font: FontIndex, glyph: u32, options: &GlyphRenderOptions) -> Self {
        let constraint = &options.constraint;
        Self {
            font,
            glyph,
            constraint_values: [
                constraint.pad_top.to_bits(),
                constraint.pad_left.to_bits(),
                constraint.pad_right.to_bits(),
                constraint.pad_bottom.to_bits(),
                constraint.relative_width.to_bits(),
                constraint.relative_height.to_bits(),
                constraint.relative_x.to_bits(),
                constraint.relative_y.to_bits(),
                constraint.max_xy_ratio.map_or(u64::MAX, f64::to_bits),
            ],
            constraint_rules: (
                constraint.size,
                constraint.align_vertical,
                constraint.align_horizontal,
                constraint.max_span,
                constraint.height,
            ),
            span: options.constraint_span,
        }
    }
}

struct GlyphAtlas {
    atlas: Atlas,
    generation: u64,
}

/// Faces, cell metrics, and glyph atlases for one font configuration and size.
///
/// The grid owns `FreeType` state and is neither `Send` nor `Sync`; keep it on the thread that
/// renders. mimux-gui builds each window's grid on that window's render thread, where Ghostty
/// 1.4.0 shares its grids between surfaces' render threads behind a lock.
pub struct FontGrid {
    id: FontGridId,
    collection: Collection,
    discovery: FontDiscovery,
    styles_enabled: [bool; 4],
    codepoint_fonts: Vec<CodepointFont>,
    pinned_families: HashMap<String, Option<FontIndex>>,
    codepoints: KeyHashMap<CodepointKey, Option<FontIndex>>,
    glyphs: KeyHashMap<GlyphKey, RenderedGlyph>,
    grayscale: GlyphAtlas,
    color: GlyphAtlas,
    atlas_limits: AtlasLimits,
    metric_modifiers: MetricModifiers,
    metrics: CellMetrics,
}

impl FontGrid {
    /// Discovers the configured faces, then the fallbacks, and lays out the cell.
    pub fn new(config: &FontGridConfig) -> Result<Self, FontGridError> {
        let discovery = FontDiscovery::new()?;
        let mut collection = Collection::new(config.size, config.load_flags)?;

        for style in FontStyle::ALL {
            let faces = config
                .descriptors(style)
                .into_iter()
                .filter_map(|descriptor| {
                    discover_configured(&discovery, style, descriptor).transpose()
                })
                .collect::<Result<Vec<_>, _>>()?;
            for face in faces {
                collection.add_deferred(
                    style,
                    face,
                    false,
                    SizeAdjustment::None,
                    PresentationSource::FontconfigLanguage,
                );
            }
        }
        collection.complete_styles(config.synthetic);

        for fallback in &config.fallbacks {
            let descriptor = FontDescriptor {
                family: Some(fallback.family.clone()),
                bold: fallback.style.is_bold(),
                italic: fallback.style.is_italic(),
                ..FontDescriptor::default()
            };
            let face = discovery
                .discover(&descriptor)?
                .find(|face| face.has_family(&fallback.family));
            if let Some(face) = face {
                collection.add_deferred(
                    fallback.style,
                    face,
                    true,
                    fallback.size_adjustment,
                    PresentationSource::GlyphColor,
                );
            } else if fallback.style == FontStyle::Regular
                && collection.style_len(FontStyle::Regular) == 0
            {
                add_monospace(&discovery, &mut collection, config.synthetic)?;
            }
        }

        if collection.style_len(FontStyle::Regular) == 0 {
            add_monospace(&discovery, &mut collection, config.synthetic)?;
        }
        for font in &config.embedded_fonts {
            collection.add_embedded(*font)?;
        }

        let face_metrics = collection
            .refresh_primary_metrics()?
            .ok_or(FontGridError::NoPrimaryFont)?;
        let metrics =
            CellMetrics::from_face_metrics(&face_metrics).with_modifiers(&config.metric_modifiers);

        let enabled = |fonts: &StyleFonts| fonts.selection != StyleSelection::Disabled;
        let limits = config.atlas_limits;
        Ok(Self {
            id: FontGridId(NEXT_FONT_GRID_ID.fetch_add(1, Ordering::Relaxed)),
            collection,
            discovery,
            styles_enabled: [
                true,
                enabled(&config.bold),
                enabled(&config.italic),
                enabled(&config.bold_italic),
            ],
            codepoint_fonts: config.codepoint_fonts.clone(),
            pinned_families: HashMap::new(),
            codepoints: KeyHashMap::default(),
            glyphs: KeyHashMap::default(),
            grayscale: GlyphAtlas {
                atlas: Atlas::new(AtlasFormat::Grayscale, limits.initial_size),
                generation: 0,
            },
            color: GlyphAtlas {
                atlas: Atlas::new(AtlasFormat::Rgba, limits.initial_size),
                generation: 0,
            },
            atlas_limits: limits,
            metric_modifiers: config.metric_modifiers.clone(),
            metrics,
        })
    }

    /// This grid's identity.
    #[must_use]
    pub fn id(&self) -> FontGridId {
        self.id
    }

    /// The cell layout.
    #[must_use]
    pub fn metrics(&self) -> &CellMetrics {
        &self.metrics
    }

    /// The current font size.
    #[must_use]
    pub fn size(&self) -> FontSize {
        self.collection.size()
    }

    /// An atlas's texture.
    #[must_use]
    pub fn atlas(&self, kind: AtlasKind) -> &Atlas {
        &self.glyph_atlas(kind).atlas
    }

    /// Counts how often an atlas was cleared; regions from an older generation are stale.
    #[must_use]
    pub fn atlas_generation(&self, kind: AtlasKind) -> u64 {
        self.glyph_atlas(kind).generation
    }

    fn glyph_atlas(&self, kind: AtlasKind) -> &GlyphAtlas {
        match kind {
            AtlasKind::Grayscale => &self.grayscale,
            AtlasKind::Color => &self.color,
        }
    }

    fn glyph_atlas_mut(&mut self, kind: AtlasKind) -> &mut GlyphAtlas {
        match kind {
            AtlasKind::Grayscale => &mut self.grayscale,
            AtlasKind::Color => &mut self.color,
        }
    }

    /// Resizes every face, recomputes the cell, and clears both atlases.
    pub fn set_size(&mut self, size: FontSize) -> Result<(), FontGridError> {
        self.collection.set_size(size)?;
        let face_metrics = self
            .collection
            .refresh_primary_metrics()?
            .ok_or(FontGridError::NoPrimaryFont)?;
        self.metrics =
            CellMetrics::from_face_metrics(&face_metrics).with_modifiers(&self.metric_modifiers);
        self.glyphs.clear();
        for kind in [AtlasKind::Grayscale, AtlasKind::Color] {
            let atlas = self.glyph_atlas_mut(kind);
            atlas.atlas.clear();
            atlas.generation += 1;
        }
        Ok(())
    }

    /// The family name of a face, for diagnostics.
    #[must_use]
    pub fn family(&self, font: FontIndex) -> Option<String> {
        self.collection.family(font)
    }

    /// The face that renders `codepoint` in `style`, or `None` when no font covers it.
    ///
    /// `presentation` requests text or emoji explicitly, as a variation selector does;
    /// `None` uses the codepoint's default presentation. As in Ghostty, a `font-codepoint-map`
    /// family covering the codepoint wins, then [`FontIndex::SPRITE`] for a [`SpriteCodepoint`],
    /// then the faces in order.
    pub fn font_for_codepoint(
        &mut self,
        codepoint: u32,
        style: FontStyle,
        presentation: Option<Presentation>,
    ) -> Option<FontIndex> {
        let key = CodepointKey {
            codepoint,
            style,
            presentation,
        };
        if let Some(cached) = self.codepoints.get(&key) {
            return *cached;
        }
        let resolved = self.resolve(codepoint, style, presentation);
        if let Some(font) = resolved
            && let Err(error) = self.collection.face(font)
        {
            tracing::warn!(%error, codepoint, "font face failed to load");
        }
        self.codepoints.insert(key, resolved);
        resolved
    }

    /// Whether the face covers `codepoint` with the requested presentation.
    pub fn has_codepoint(
        &mut self,
        font: FontIndex,
        codepoint: u32,
        presentation: Option<Presentation>,
    ) -> bool {
        let mode = presentation.map_or(PresentationMode::Any, PresentationMode::Explicit);
        self.collection.has_codepoint(font, codepoint, mode)
    }

    fn resolve(
        &mut self,
        codepoint: u32,
        style: FontStyle,
        presentation: Option<Presentation>,
    ) -> Option<FontIndex> {
        if style != FontStyle::Regular && !self.styles_enabled[style.position()] {
            return self.resolve(codepoint, FontStyle::Regular, presentation);
        }
        if let Some(font) = self.pinned_font(codepoint) {
            return Some(font);
        }
        if SpriteCodepoint::new(codepoint).is_some() {
            return Some(FontIndex::SPRITE);
        }
        let mode = match presentation {
            Some(presentation) => PresentationMode::Explicit(presentation),
            None => PresentationMode::Default(default_presentation(codepoint)),
        };
        if let Some(font) = self.collection.index_for(codepoint, style, mode) {
            return Some(font);
        }
        if style != FontStyle::Regular {
            if let Some(font) = self.resolve(codepoint, FontStyle::Regular, presentation) {
                return Some(font);
            }
        } else if let Some(font) = self.discover_fallback(codepoint, mode) {
            return Some(font);
        }
        self.collection
            .index_for(codepoint, FontStyle::Regular, PresentationMode::Any)
    }

    fn discover_fallback(&mut self, codepoint: u32, mode: PresentationMode) -> Option<FontIndex> {
        let presentation = match mode {
            PresentationMode::Explicit(presentation) | PresentationMode::Default(presentation) => {
                Some(presentation)
            }
            PresentationMode::Any => None,
        };
        let descriptor = FontDescriptor {
            codepoint: Some(codepoint),
            size_points: Some(self.collection.size().points()),
            ..FontDescriptor::default()
        };
        let face = match self.discovery.discover(&descriptor) {
            Ok(mut faces) => faces.find(|face| face.has_codepoint(codepoint, presentation)),
            Err(error) => {
                tracing::warn!(%error, codepoint, "fallback font search failed");
                None
            }
        }?;
        self.collection.add_deferred(
            FontStyle::Regular,
            face,
            true,
            SizeAdjustment::IcWidth,
            PresentationSource::FontconfigLanguage,
        )
    }

    fn pinned_font(&mut self, codepoint: u32) -> Option<FontIndex> {
        let family = self
            .codepoint_fonts
            .iter()
            .rev()
            .find(|entry| entry.contains(codepoint))?
            .family
            .clone();
        let font = if let Some(font) = self.pinned_families.get(&family) {
            *font
        } else {
            let font = self.discover_pinned(&family);
            self.pinned_families.insert(family, font);
            font
        }?;
        self.collection
            .has_codepoint(font, codepoint, PresentationMode::Any)
            .then_some(font)
    }

    fn discover_pinned(&mut self, family: &str) -> Option<FontIndex> {
        let descriptor = FontDescriptor {
            family: Some(family.to_owned()),
            ..FontDescriptor::default()
        };
        let face = self.discovery.discover(&descriptor).ok()?.next()?;
        self.collection.add_deferred(
            FontStyle::Regular,
            face,
            false,
            SizeAdjustment::IcWidth,
            PresentationSource::FontconfigLanguage,
        )
    }

    pub(crate) fn face(&mut self, font: FontIndex) -> Result<Option<&mut Face>, FontLoadError> {
        self.collection.face(font)
    }

    /// The glyph id for `codepoint` in a face.
    pub fn glyph_index(
        &mut self,
        font: FontIndex,
        codepoint: u32,
    ) -> Result<Option<u32>, FontLoadError> {
        Ok(self
            .collection
            .face(font)?
            .and_then(|face| face.glyph_index(codepoint)))
    }

    /// Rasterizes a glyph into its atlas once and returns its placement.
    ///
    /// Color glyphs replace the constraint with Ghostty's emoji constraint. When an
    /// atlas at its size limit fills up, it is cleared, its generation increases,
    /// and earlier placements from it must be requested again.
    pub fn render_glyph(
        &mut self,
        font: FontIndex,
        glyph: u32,
        options: GlyphRenderOptions,
    ) -> Result<RenderedGlyph, RenderGlyphError> {
        let key = GlyphKey::new(font, glyph, &options);
        if let Some(rendered) = self.glyphs.get(&key) {
            return Ok(*rendered);
        }
        let metrics = self.metrics;
        let face = self
            .collection
            .face(font)?
            .ok_or(RenderGlyphError::UnknownFont(font))?;
        let presentation = if face.has_color() && face.is_color_glyph(glyph) {
            Presentation::Emoji
        } else {
            Presentation::Text
        };
        let constraint = match presentation {
            Presentation::Emoji => GlyphConstraint::EMOJI,
            Presentation::Text => options.constraint,
        };
        let rasterized = face.rasterize(
            glyph,
            &RasterOptions {
                metrics: &metrics,
                constraint,
                span: options.constraint_span,
            },
        )?;
        let rendered = match rasterized {
            None => RenderedGlyph {
                atlas: atlas_kind(presentation),
                region: AtlasRegion::default(),
                offset_x: 0,
                offset_y: 0,
                presentation,
            },
            Some(rasterized) => {
                let kind = match rasterized.bitmap.format() {
                    AtlasFormat::Grayscale => AtlasKind::Grayscale,
                    AtlasFormat::Rgba => AtlasKind::Color,
                };
                RenderedGlyph {
                    atlas: kind,
                    region: self.insert(kind, &rasterized.bitmap)?,
                    offset_x: rasterized.offset_x,
                    offset_y: rasterized.offset_y,
                    presentation,
                }
            }
        };
        self.glyphs.insert(key, rendered);
        Ok(rendered)
    }

    /// Draws a sprite over `span` cells into the grayscale atlas once and returns its placement;
    /// like glyphs, placements go stale when the atlas generation changes. Glyphs of runs shaped
    /// with [`FontIndex::SPRITE`] are [`SpriteCodepoint`]s and render here rather than through
    /// [`Self::render_glyph`], spanning their cell's width.
    pub fn render_sprite(
        &mut self,
        sprite: Sprite,
        span: CellSpan,
    ) -> Result<RenderedGlyph, RenderGlyphError> {
        let options = GlyphRenderOptions {
            constraint: GlyphConstraint::NONE,
            constraint_span: span,
        };
        let key = GlyphKey::new(FontIndex::SPRITE, sprite.cache_id(), &options);
        if let Some(rendered) = self.glyphs.get(&key) {
            return Ok(*rendered);
        }
        let rasterized = rasterize_sprite(sprite, &self.metrics, span);
        let rendered = RenderedGlyph {
            atlas: AtlasKind::Grayscale,
            region: self.insert(AtlasKind::Grayscale, &rasterized.bitmap)?,
            offset_x: rasterized.offset_x,
            offset_y: rasterized.offset_y,
            presentation: Presentation::Text,
        };
        self.glyphs.insert(key, rendered);
        Ok(rendered)
    }

    /// Rasterizes the glyph for a codepoint with the face that covers it.
    pub fn render_codepoint(
        &mut self,
        codepoint: u32,
        style: FontStyle,
        presentation: Option<Presentation>,
        options: GlyphRenderOptions,
    ) -> Result<Option<RenderedGlyph>, RenderGlyphError> {
        let Some(font) = self.font_for_codepoint(codepoint, style, presentation) else {
            return Ok(None);
        };
        let Some(glyph) = self.glyph_index(font, codepoint)? else {
            return Ok(None);
        };
        self.render_glyph(font, glyph, options).map(Some)
    }

    fn insert(
        &mut self,
        kind: AtlasKind,
        bitmap: &Bitmap,
    ) -> Result<AtlasRegion, RenderGlyphError> {
        let limit = self.atlas_limits.max_size;
        let mut cleared = false;
        loop {
            let (width, height) = match self.glyph_atlas_mut(kind).atlas.insert(bitmap) {
                Ok(region) => return Ok(region),
                Err(AtlasInsertError::Full { width, height }) => (width, height),
                Err(error @ AtlasInsertError::WrongFormat { .. }) => {
                    return Err(RenderGlyphError::Atlas(error));
                }
            };
            let atlas = self.glyph_atlas_mut(kind);
            let size = atlas.atlas.size();
            if size < limit {
                atlas.atlas.grow(size.saturating_mul(2).min(limit));
                continue;
            }
            if cleared {
                return Err(RenderGlyphError::TooLarge {
                    width,
                    height,
                    limit,
                });
            }
            atlas.atlas.clear();
            atlas.generation += 1;
            cleared = true;
            self.glyphs.retain(|_, glyph| glyph.atlas != kind);
        }
    }
}

/// Adds fontconfig's monospace family as the primary face. Ghostty always has its embedded
/// `JetBrains Mono` to fall back on; without an installed copy, the regular faces would otherwise
/// start with a symbol or emoji font.
fn add_monospace(
    discovery: &FontDiscovery,
    collection: &mut Collection,
    synthetic: SyntheticStyles,
) -> Result<(), DiscoveryError> {
    let descriptor = FontDescriptor {
        family: Some("monospace".to_owned()),
        ..FontDescriptor::default()
    };
    if let Some(face) = discovery.discover(&descriptor)?.next() {
        collection.add_deferred(
            FontStyle::Regular,
            face,
            false,
            SizeAdjustment::None,
            PresentationSource::FontconfigLanguage,
        );
        collection.complete_styles(synthetic);
    }
    Ok(())
}

/// The first face fontconfig offers for a configured family; a variable font that
/// has no separate bold or italic face is retried upright, as Ghostty does.
fn discover_configured(
    discovery: &FontDiscovery,
    style: FontStyle,
    descriptor: FontDescriptor,
) -> Result<Option<super::DiscoveredFace>, DiscoveryError> {
    if let Some(face) = discovery.discover(&descriptor)?.next() {
        return Ok(Some(face));
    }
    if style == FontStyle::Regular || descriptor.variations.is_empty() {
        return Ok(None);
    }
    let upright = FontDescriptor {
        bold: false,
        italic: false,
        ..descriptor
    };
    Ok(discovery.discover(&upright)?.next())
}

fn atlas_kind(presentation: Presentation) -> AtlasKind {
    match presentation {
        Presentation::Text => AtlasKind::Grayscale,
        Presentation::Emoji => AtlasKind::Color,
    }
}

/// Unicode's `Emoji_Presentation` default for a codepoint.
fn default_presentation(codepoint: u32) -> Presentation {
    let emoji = char::from_u32(codepoint).is_some_and(|character| {
        matches!(
            character.emoji_status(),
            EmojiStatus::EmojiPresentation
                | EmojiStatus::EmojiPresentationAndModifierBase
                | EmojiStatus::EmojiPresentationAndEmojiComponent
                | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
        )
    });
    if emoji {
        Presentation::Emoji
    } else {
        Presentation::Text
    }
}
