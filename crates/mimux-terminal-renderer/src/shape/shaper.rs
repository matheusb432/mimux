//! Run segmentation and `harfrust` shaping for a terminal row.
//!
//! Run boundaries follow Ghostty 1.4.0's `src/font/shaper/run.zig` and glyph-to-cell
//! assignment follows `src/font/shaper/harfbuzz.zig` (see `LICENSE-GHOSTTY`).

use harfrust::{
    Advances, Buffer, BufferFlags, ClusterLevel, Direction, Feature, FontFuncs, GlyphExtents,
    GlyphId, Script, ShapeOptions, ShapePlan, ShaperFont, Tag,
};
use thiserror::Error;

use super::{CellWidth, FontFeature, RowCell, RunBreaks};
use crate::{
    font::{FontGrid, FontGridId, FontIndex, FontLoadError, FontSize, FontStyle, Presentation},
    key_hash::KeyHashMap,
};

const TEXT_SELECTOR: char = '\u{FE0E}';
const EMOJI_SELECTOR: char = '\u{FE0F}';
const ZERO_WIDTH_JOINER: char = '\u{200D}';
const KITTY_PLACEHOLDER: char = '\u{10EEEE}';
const REPLACEMENT: u32 = 0xFFFD;
const SPACE: u32 = 0x20;

/// A row could not be shaped.
#[derive(Debug, Error)]
pub enum ShapeError {
    /// A face could not be opened.
    #[error(transparent)]
    Load(#[from] FontLoadError),
    /// `harfrust` rejected the run.
    #[error("shaping failed: {0:?}")]
    Shaping(harfrust::ShapeError),
    /// No face covers the cell, the replacement character, or a space.
    #[error("no font can render column {column}")]
    NoFont {
        /// Column without a face.
        column: usize,
    },
}

/// A glyph placed relative to its cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShapedGlyph {
    /// Row column of the cell that draws the glyph.
    pub column: usize,
    /// Horizontal pixel offset from the cell origin, nonzero for ligature parts and marks.
    pub x_offset: i32,
    /// Vertical pixel offset, +Y up.
    pub y_offset: i32,
    /// Glyph id in the run's face, or the codepoint in a [`FontIndex::SPRITE`] run.
    pub glyph: u32,
}

/// Consecutive cells shaped with one face.
#[derive(Debug)]
pub struct ShapedRun<'a> {
    /// Face for every glyph in the run.
    pub font: FontIndex,
    /// First column.
    pub first_column: usize,
    /// Columns covered, including spacer cells.
    pub columns: usize,
    /// Glyphs in visual order.
    pub glyphs: &'a [ShapedGlyph],
}

#[derive(Clone, Copy)]
struct InputCodepoint {
    cluster: u32,
    codepoint: u32,
}

impl InputCodepoint {
    fn cache_bits(self) -> u64 {
        u64::from(self.cluster) << 32 | u64::from(self.codepoint)
    }
}

/// Codepoints and glyphs one cache generation holds before it ages out, about six screens of
/// 200 by 50 cells, or 4 MiB.
const SHAPED_RUN_CACHE_GENERATION_ITEMS_MAX: usize = 1 << 17;

/// Shaped runs by their face and codepoints, so rows redrawn with text they showed before, as
/// scrolling redraws every row, skip shaping, as Ghostty's shaper cache does.
///
/// Entries age out in two generations: a hit in the older one moves the entry to the recent one,
/// and the recent one becomes the older one once it holds its item limit.
#[derive(Default)]
struct ShapedRunCache {
    /// The grid and size the entries were shaped for.
    shaped_for: Option<(FontGridId, FontSize)>,
    recent: KeyHashMap<Box<[u64]>, Box<[ShapedGlyph]>>,
    recent_items: usize,
    older: KeyHashMap<Box<[u64]>, Box<[ShapedGlyph]>>,
}

impl ShapedRunCache {
    /// Empties the cache when the grid or its size changed since the entries were shaped;
    /// returns whether it did.
    fn reset_unless_shaped_for(&mut self, grid: FontGridId, size: FontSize) -> bool {
        if self.shaped_for == Some((grid, size)) {
            return false;
        }
        *self = Self {
            shaped_for: Some((grid, size)),
            ..Self::default()
        };
        true
    }

    /// Glyphs with columns relative to the run's first column.
    fn get(&mut self, key: &[u64]) -> Option<&[ShapedGlyph]> {
        if !self.recent.contains_key(key) {
            let (key, glyphs) = self.older.remove_entry(key)?;
            self.insert(key, glyphs);
        }
        self.recent.get(key).map(|glyphs| &**glyphs)
    }

    fn insert(&mut self, key: Box<[u64]>, glyphs: Box<[ShapedGlyph]>) {
        let items = key.len() + glyphs.len();
        if self.recent_items + items > SHAPED_RUN_CACHE_GENERATION_ITEMS_MAX {
            self.older = std::mem::take(&mut self.recent);
            self.recent_items = 0;
        }
        self.recent_items += items;
        self.recent.insert(key, glyphs);
    }
}

/// Reusable shaping state: the `harfrust` buffer, feature list, plans per face, and shaped runs.
pub struct Shaper {
    buffer: Option<Buffer>,
    features: Vec<Feature>,
    plans: KeyHashMap<(FontIndex, Option<Script>), ShapePlan>,
    runs: ShapedRunCache,
    codepoints: Vec<InputCodepoint>,
    run_key: Vec<u64>,
    glyphs: Vec<ShapedGlyph>,
}

impl Shaper {
    /// Shapes with Ghostty's default features followed by `features`.
    #[must_use]
    pub fn new(features: &[FontFeature]) -> Self {
        let features = FontFeature::DEFAULTS
            .iter()
            .chain(features)
            .map(|feature| Feature::new(Tag::new(&feature.tag), feature.value, ..))
            .collect();
        Self {
            buffer: Some(Buffer::new()),
            features,
            plans: KeyHashMap::default(),
            runs: ShapedRunCache::default(),
            codepoints: Vec::new(),
            run_key: Vec::new(),
            glyphs: Vec::new(),
        }
    }

    /// Splits `row` into runs; call [`RowRuns::next`] to shape each one.
    pub fn runs<'s, 'r>(
        &'s mut self,
        row: &'r [RowCell<'r>],
        breaks: RunBreaks,
    ) -> RowRuns<'s, 'r> {
        let end = row
            .iter()
            .rposition(|cell| cell.base.is_some())
            .map_or(0, |last| last + 1);
        RowRuns {
            shaper: self,
            row,
            breaks,
            start: 0,
            end,
        }
    }

    /// Forgets shaping plans and shaped runs. Shaping with another grid, or at another size,
    /// forgets them by itself.
    pub fn clear_plans(&mut self) {
        self.plans.clear();
        self.runs = ShapedRunCache::default();
    }

    fn shape(
        &mut self,
        grid: &mut FontGrid,
        font: FontIndex,
        first_column: usize,
    ) -> Result<(), ShapeError> {
        self.glyphs.clear();
        if font == FontIndex::SPRITE {
            // As in Ghostty, sprite runs skip shaping: each glyph is its cell's codepoint.
            self.glyphs
                .extend(self.codepoints.iter().map(|input| ShapedGlyph {
                    column: first_column + usize::try_from(input.cluster).unwrap_or(0),
                    x_offset: 0,
                    y_offset: 0,
                    glyph: input.codepoint,
                }));
            return Ok(());
        }
        if self.runs.reset_unless_shaped_for(grid.id(), grid.size()) {
            self.plans.clear();
        }
        self.run_key.clear();
        self.run_key.push(font.cache_bits());
        self.run_key
            .extend(self.codepoints.iter().map(|input| input.cache_bits()));
        if let Some(glyphs) = self.runs.get(&self.run_key) {
            self.glyphs.extend_from_slice(glyphs);
        } else {
            let mut buffer = self.buffer.take().unwrap_or_default();
            buffer.clear();
            let result = self.shape_buffer(grid, font, &mut buffer);
            self.buffer = Some(buffer);
            result?;
            self.runs.insert(
                self.run_key.as_slice().into(),
                self.glyphs.as_slice().into(),
            );
        }
        for glyph in &mut self.glyphs {
            glyph.column += first_column;
        }
        Ok(())
    }

    /// Shapes the codepoints into glyphs whose columns count from the run's first column.
    fn shape_buffer(
        &mut self,
        grid: &mut FontGrid,
        font: FontIndex,
        buffer: &mut Buffer,
    ) -> Result<(), ShapeError> {
        if self.codepoints.is_empty() {
            return Ok(());
        }
        for (index, input) in self.codepoints.iter().enumerate() {
            buffer.push(input.codepoint, u32::try_from(index).unwrap_or(u32::MAX));
        }
        buffer.set_direction(Direction::LeftToRight);
        buffer.set_cluster_level(ClusterLevel::Characters);
        buffer.set_flags(BufferFlags::default());
        buffer.guess_segment_properties();

        let Some(face) = grid.face(font)? else {
            return Ok(());
        };
        let script = buffer.script();
        let layout_scale = face.layout_scale();
        let size_scale = face.size_scale();
        let shaping_font = face.shaping_font();
        let features = &self.features;
        let plan = self.plans.entry((font, script)).or_insert_with(|| {
            ShapePlan::new(shaping_font, Direction::LeftToRight, script, None, features)
        });
        let resized = (layout_scale != size_scale).then(|| {
            SizeMetrics(
                ShaperFont::new(shaping_font).with_scale_separate(size_scale.0, size_scale.1),
            )
        });
        let shaper_font = ShaperFont::new(shaping_font)
            .with_scale_separate(layout_scale.0, layout_scale.1)
            .with_font_funcs(resized.as_ref().map(|metrics| metrics as &dyn FontFuncs));
        harfrust::shape(
            &shaper_font,
            buffer,
            ShapeOptions::new().plan(Some(plan)).features(features),
        )
        .map_err(ShapeError::Shaping)?;

        let mut run_cluster = 0_u32;
        let mut run_x = 0_i32;
        let mut run_y = 0_i32;
        let mut cell_cluster = 0_u32;
        let mut cell_x = 0_i32;
        for (info, position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            let index = usize::try_from(info.cluster).unwrap_or(usize::MAX);
            let Some(cluster) = self.codepoints.get(index).map(|input| input.cluster) else {
                continue;
            };
            let first_in_cluster = index == 0 || self.codepoints[index - 1].cluster != cluster;
            if cell_cluster != cluster && first_in_cluster && cluster > run_cluster {
                cell_cluster = cluster;
                cell_x = run_x;
            }
            self.glyphs.push(ShapedGlyph {
                column: usize::try_from(cell_cluster).unwrap_or(0),
                x_offset: run_x - cell_x + round_26_6(position.x_offset),
                y_offset: run_y + round_26_6(position.y_offset),
                glyph: info.glyph_id,
            });
            run_x += round_26_6(position.x_advance);
            run_y += round_26_6(position.y_advance);
            run_cluster = run_cluster.max(cluster);
        }
        Ok(())
    }
}

fn round_26_6(value: i32) -> i32 {
    value.saturating_add(32) >> 6
}

/// Advances and extents at a resized face's current size, for a font whose layout tables
/// still scale to the size it opened at: `HarfBuzz`'s `hb_ft` functions measure the resized
/// `FreeType` face, while its font keeps the scale it was created with.
struct SizeMetrics<'a>(ShaperFont<'a, 'static>);

impl FontFuncs for SizeMetrics<'_> {
    fn glyph_h_advance(&self, _font: &ShaperFont, glyph: GlyphId) -> i32 {
        self.0.default_glyph_h_advance(glyph)
    }

    fn glyph_h_advances(&self, _font: &ShaperFont, advances: Advances<'_>) {
        self.0.default_glyph_h_advances(advances);
    }

    fn glyph_extents(&self, _font: &ShaperFont, glyph: GlyphId) -> Option<GlyphExtents> {
        self.0.default_glyph_extents(glyph)
    }
}

/// Runs of one row, shaped one at a time.
pub struct RowRuns<'s, 'r> {
    shaper: &'s mut Shaper,
    row: &'r [RowCell<'r>],
    breaks: RunBreaks,
    start: usize,
    end: usize,
}

impl RowRuns<'_, '_> {
    /// Shapes the next run, or returns `None` after the last non-empty cell.
    pub fn next(&mut self, grid: &mut FontGrid) -> Result<Option<ShapedRun<'_>>, ShapeError> {
        let row = self.row;
        while self.start < self.end && row[self.start].style.invisible {
            self.start += 1;
        }
        if self.start >= self.end {
            return Ok(None);
        }
        let start = self.start;
        let font_style = row[start].style.font;
        self.shaper.codepoints.clear();
        let mut font = FontIndex::PRIMARY;

        let mut column = start;
        while column < self.end {
            let cell = &row[column];
            if column > start && self.breaks_at_selection(column) {
                break;
            }
            if matches!(cell.width, CellWidth::SpacerHead | CellWidth::SpacerTail) {
                column += 1;
                continue;
            }
            if self.breaks_before(start, column) {
                break;
            }
            let presentation = match cell.extra.first() {
                Some(&TEXT_SELECTOR) => Some(Presentation::Text),
                Some(&EMOJI_SELECTOR) => Some(Presentation::Emoji),
                _ => None,
            };
            if cell.extra.is_empty() && self.breaks_at_cursor(start, column) {
                break;
            }
            let (cell_font, substitute) = font_or_substitute(grid, cell, font_style, presentation)
                .ok_or(ShapeError::NoFont { column })?;
            if column == start {
                font = cell_font;
            }
            if cell_font != font {
                break;
            }
            let cluster = u32::try_from(column - start).unwrap_or(u32::MAX);
            push_cell_codepoints(&mut self.shaper.codepoints, cluster, cell, substitute);
            column += 1;
        }

        self.start = column;
        self.shaper.shape(grid, font, start)?;
        Ok(Some(ShapedRun {
            font,
            first_column: start,
            columns: column - start,
            glyphs: &self.shaper.glyphs,
        }))
    }

    /// Ligature pairs Ghostty refuses to join and style changes end a run.
    fn breaks_before(&self, start: usize, column: usize) -> bool {
        if column == start {
            return false;
        }
        let (previous, cell) = (&self.row[column - 1], &self.row[column]);
        let ligature = previous.extra.is_empty()
            && cell.extra.is_empty()
            && breaks_ligature(previous.base, cell.base);
        let restyled = previous.style != cell.style && cell.style != self.row[start].style;
        ligature || restyled
    }

    /// The cursor cell is shaped alone so ligatures never hide it.
    fn breaks_at_cursor(&self, start: usize, column: usize) -> bool {
        self.breaks.cursor_column.is_some_and(|cursor| {
            (start == cursor && column == start + 1) || (start < cursor && column == cursor)
        })
    }

    fn breaks_at_selection(&self, column: usize) -> bool {
        self.breaks.selection.is_some_and(|(first, last)| {
            (first > 0 && column == first) || (last > 0 && column == last + 1)
        })
    }
}

/// The cell's face, or a face for U+FFFD or a space to stand in for it.
fn font_or_substitute(
    grid: &mut FontGrid,
    cell: &RowCell<'_>,
    style: FontStyle,
    presentation: Option<Presentation>,
) -> Option<(FontIndex, Option<u32>)> {
    if let Some(font) = font_for_cell(grid, cell, style, presentation) {
        return Some((font, None));
    }
    [REPLACEMENT, SPACE].into_iter().find_map(|substitute| {
        grid.font_for_codepoint(substitute, style, presentation)
            .map(|font| (font, Some(substitute)))
    })
}

fn push_cell_codepoints(
    codepoints: &mut Vec<InputCodepoint>,
    cluster: u32,
    cell: &RowCell<'_>,
    substitute: Option<u32>,
) {
    let mut push = |codepoint: u32| codepoints.push(InputCodepoint { cluster, codepoint });
    match (substitute, cell.base) {
        (Some(codepoint), _) => push(codepoint),
        (None, None | Some(KITTY_PLACEHOLDER)) => push(SPACE),
        (None, Some(base)) => {
            push(u32::from(base));
            cell.extra
                .iter()
                .filter(|extra| !matches!(**extra, TEXT_SELECTOR | EMOJI_SELECTOR))
                .for_each(|extra| push(u32::from(*extra)));
        }
    }
}

/// Ghostty splits `fl`, `fi`, and `st` so those ligatures never join two cells.
fn breaks_ligature(previous: Option<char>, current: Option<char>) -> bool {
    matches!(
        (previous, current),
        (Some('f'), Some('l' | 'i')) | (Some('s'), Some('t'))
    )
}

/// The face covering every codepoint of the cell's grapheme cluster.
fn font_for_cell(
    grid: &mut FontGrid,
    cell: &RowCell<'_>,
    style: FontStyle,
    presentation: Option<Presentation>,
) -> Option<FontIndex> {
    let base = match cell.base {
        None | Some('\0' | KITTY_PLACEHOLDER) => {
            return grid.font_for_codepoint(SPACE, style, presentation);
        }
        Some(base) => u32::from(base),
    };
    let primary = grid.font_for_codepoint(base, style, presentation)?;
    if cell.extra.is_empty() {
        return Some(primary);
    }
    let joined = |codepoint: &&char| {
        !matches!(
            **codepoint,
            TEXT_SELECTOR | EMOJI_SELECTOR | ZERO_WIDTH_JOINER
        )
    };
    let mut candidates = vec![primary];
    for extra in cell.extra.iter().filter(joined) {
        candidates.push(grid.font_for_codepoint(u32::from(*extra), style, None)?);
    }
    candidates.into_iter().find(|font| {
        grid.has_codepoint(*font, base, presentation)
            && cell
                .extra
                .iter()
                .filter(joined)
                .all(|extra| grid.has_codepoint(*font, u32::from(*extra), None))
    })
}
