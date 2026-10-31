//! Chrome text in Maple Mono, the terminal's font, found through fontconfig and rasterized with
//! swash. The built-in bitmap font stands in when fontconfig cannot find Maple Mono.

use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use anyhow::Context;
use font8x8::{BASIC_FONTS, UnicodeFonts};
use swash::{
    FontRef,
    scale::{Render, ScaleContext, Source},
    zeno::Format,
};

use super::whole_px;
use crate::canvas::{Canvas, Rgba, to_f32};

const FAMILY: &str = "Maple Mono";
const FONT_FILE_BYTES_MAX: u64 = 32 * 1024 * 1024;
const FC_MATCH_OUTPUT_BYTES_MAX: u64 = 4096;
const FC_MATCH_TIMEOUT: Duration = Duration::from_secs(5);
const FC_MATCH_POLL_INTERVAL: Duration = Duration::from_millis(5);
const BITMAP_GLYPH_PX: usize = 8;
/// Shown in place of a character the face cannot draw.
const REPLACEMENT: char = '?';

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in super::super) enum Weight {
    Regular,
    Bold,
}

/// The Maple Mono files the chrome draws with, read once per process.
struct MapleMono {
    regular: Vec<u8>,
    bold: Vec<u8>,
}

impl MapleMono {
    fn font(&self, weight: Weight) -> Option<FontRef<'_>> {
        let bytes = match weight {
            Weight::Regular => &self.regular,
            Weight::Bold => &self.bold,
        };
        FontRef::from_index(bytes, 0)
    }
}

fn maple_mono() -> Option<&'static MapleMono> {
    static MAPLE_MONO: OnceLock<Option<MapleMono>> = OnceLock::new();
    MAPLE_MONO
        .get_or_init(|| match load_maple_mono() {
            Ok(fonts) => Some(fonts),
            Err(error) => {
                eprintln!("drawing the desk chrome with the bitmap font: {error:#}");
                None
            }
        })
        .as_ref()
}

fn load_maple_mono() -> anyhow::Result<MapleMono> {
    let deadline = Instant::now() + FC_MATCH_TIMEOUT;
    let regular = read_font(&find_font_file(
        &format!("{FAMILY}:style=Regular"),
        deadline,
    )?)?;
    let bold = find_font_file(&format!("{FAMILY}:style=Bold"), deadline)
        .and_then(|path| read_font(&path))
        .unwrap_or_else(|error| {
            eprintln!("drawing bold chrome text in Maple Mono Regular: {error:#}");
            regular.clone()
        });
    Ok(MapleMono { regular, bold })
}

fn read_font(path: &PathBuf) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .with_context(|| format!("could not open {}", path.display()))?
        .take(FONT_FILE_BYTES_MAX)
        .read_to_end(&mut bytes)
        .with_context(|| format!("could not read {}", path.display()))?;
    anyhow::ensure!(
        FontRef::from_index(&bytes, 0).is_some(),
        "{} is not a font swash can read",
        path.display()
    );
    Ok(bytes)
}

/// Asks fontconfig for the file it would draw `pattern` with, as long as that file is Maple Mono
/// rather than a fallback family. Every lookup shares one deadline, so a stalled fontconfig delays
/// the first chrome by at most `FC_MATCH_TIMEOUT`.
fn find_font_file(pattern: &str, deadline: Instant) -> anyhow::Result<PathBuf> {
    let mut child = Command::new("fc-match")
        .arg("--format=%{family}\n%{file}")
        .arg(pattern)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("could not run fc-match")?;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("fc-match did not answer within the {FC_MATCH_TIMEOUT:?} font lookup");
        }
        thread::sleep(FC_MATCH_POLL_INTERVAL);
    }
    let mut output = String::new();
    child
        .stdout
        .take()
        .context("fc-match has no output pipe")?
        .take(FC_MATCH_OUTPUT_BYTES_MAX)
        .read_to_string(&mut output)?;
    family_file(&output).with_context(|| format!("fontconfig has no {FAMILY} for {pattern}"))
}

/// The file in `fc-match` output whose family list names Maple Mono.
fn family_file(output: &str) -> Option<PathBuf> {
    let (families, file) = output.split_once('\n')?;
    families
        .split(',')
        .any(|family| family.trim() == FAMILY)
        .then(|| PathBuf::from(file.trim()))
        .filter(|path| !path.as_os_str().is_empty())
}

struct GlyphRaster {
    left_px: i32,
    top_px: i32,
    width_px: usize,
    coverage: Vec<u8>,
}

enum Face {
    Outline {
        fonts: &'static MapleMono,
        context: Box<ScaleContext>,
        size_px: f32,
        ascent_px: f32,
        descent_px: f32,
    },
    Bitmap {
        dot_px: usize,
    },
}

/// Lays out and draws single lines of chrome text at one size, in whole-pixel monospace cells so
/// glyphs land on the pixel grid at every scale.
pub(in super::super) struct Typesetter {
    face: Face,
    advance_px: usize,
    glyphs: HashMap<(Weight, char), Option<GlyphRaster>>,
}

impl Typesetter {
    pub(in super::super) fn new(size_px: f32) -> Self {
        let outline = maple_mono().and_then(|fonts| {
            let font = fonts.font(Weight::Regular)?;
            let metrics = font.metrics(&[]).scale(size_px);
            let advance = font
                .glyph_metrics(&[])
                .scale(size_px)
                .advance_width(font.charmap().map('0'));
            Some((fonts, metrics, advance))
        });
        let (face, advance_px) = outline.map_or_else(
            || {
                let dot_px = whole_px(size_px / 11.0).max(1);
                (Face::Bitmap { dot_px }, BITMAP_GLYPH_PX * dot_px)
            },
            |(fonts, metrics, advance)| {
                let face = Face::Outline {
                    fonts,
                    context: Box::new(ScaleContext::new()),
                    size_px,
                    ascent_px: metrics.ascent,
                    descent_px: metrics.descent,
                };
                (face, whole_px(advance).max(1))
            },
        );
        Self {
            face,
            advance_px,
            glyphs: HashMap::new(),
        }
    }

    pub(in super::super) fn width_px(&self, text: &str) -> usize {
        text.chars().count() * self.advance_px
    }

    /// Draws `text` vertically centered in the line of `line_height_px` starting at `line_top_px`.
    pub(in super::super) fn draw(
        &mut self,
        canvas: &mut Canvas,
        (left_px, line_top_px): (usize, usize),
        line_height_px: usize,
        text: &str,
        weight: Weight,
        color: Rgba,
    ) {
        let baseline_px = self.baseline_px(line_top_px, line_height_px);
        let mut pen_px = left_px;
        for character in text.chars() {
            if character != ' ' {
                self.draw_glyph(canvas, (pen_px, baseline_px), character, weight, color);
            }
            pen_px += self.advance_px;
        }
    }

    fn baseline_px(&self, line_top_px: usize, line_height_px: usize) -> usize {
        let (ascent_px, descent_px) = match &self.face {
            Face::Outline {
                ascent_px,
                descent_px,
                ..
            } => (*ascent_px, *descent_px),
            Face::Bitmap { dot_px } => (to_f32(7 * dot_px), to_f32(*dot_px)),
        };
        let slack_px = to_f32(line_height_px) - ascent_px - descent_px;
        line_top_px + whole_px(slack_px / 2.0 + ascent_px)
    }

    fn draw_glyph(
        &mut self,
        canvas: &mut Canvas,
        (pen_px, baseline_px): (usize, usize),
        character: char,
        weight: Weight,
        color: Rgba,
    ) {
        let key = (weight, character);
        if !self.glyphs.contains_key(&key) {
            let raster = self
                .rasterize(character, weight)
                .or_else(|| self.rasterize(REPLACEMENT, weight));
            self.glyphs.insert(key, raster);
        }
        let Some(Some(glyph)) = self.glyphs.get(&key) else {
            return;
        };
        let origin_x = i64::try_from(pen_px).unwrap_or(i64::MAX) + i64::from(glyph.left_px);
        let origin_y = i64::try_from(baseline_px).unwrap_or(i64::MAX) - i64::from(glyph.top_px);
        let inked = glyph
            .coverage
            .iter()
            .enumerate()
            .filter(|(_, coverage)| **coverage != 0);
        for (index, &coverage) in inked {
            let column = i64::try_from(index % glyph.width_px).unwrap_or(i64::MAX);
            let row = i64::try_from(index / glyph.width_px).unwrap_or(i64::MAX);
            let (Ok(x_px), Ok(y_px)) = (
                usize::try_from(origin_x + column),
                usize::try_from(origin_y + row),
            ) else {
                continue;
            };
            let (x, y) = (to_f32(x_px), to_f32(y_px));
            let ink = color.faded(f32::from(coverage) / 255.0);
            canvas.fill_rect(x, y, x + 1.0, y + 1.0, ink);
        }
    }

    fn rasterize(&mut self, character: char, weight: Weight) -> Option<GlyphRaster> {
        match &mut self.face {
            Face::Outline {
                fonts,
                context,
                size_px,
                ..
            } => {
                let font = fonts.font(weight)?;
                let glyph_id = font.charmap().map(character);
                if glyph_id == 0 {
                    return None;
                }
                let mut scaler = context.builder(font).size(*size_px).hint(true).build();
                let image = Render::new(&[Source::Outline])
                    .format(Format::Alpha)
                    .render(&mut scaler, glyph_id)?;
                let width_px = usize::try_from(image.placement.width).ok()?;
                (width_px > 0).then_some(GlyphRaster {
                    left_px: image.placement.left,
                    top_px: image.placement.top,
                    width_px,
                    coverage: image.data,
                })
            }
            Face::Bitmap { dot_px } => bitmap_glyph(character, weight, *dot_px),
        }
    }
}

/// An 8x8 bitmap glyph blown up to `dot_px` squares, bold doubling each dot rightward.
fn bitmap_glyph(character: char, weight: Weight, dot_px: usize) -> Option<GlyphRaster> {
    let rows = BASIC_FONTS.get(character)?;
    let width_px = BITMAP_GLYPH_PX * dot_px;
    let mut coverage = vec![0; width_px * width_px];
    for (row, bits) in rows.into_iter().enumerate() {
        for column in 0..BITMAP_GLYPH_PX {
            let is_set = bits & (1 << column) != 0
                || (weight == Weight::Bold && column > 0 && bits & (1 << (column - 1)) != 0);
            if !is_set {
                continue;
            }
            for y_px in row * dot_px..(row + 1) * dot_px {
                let start = y_px * width_px + column * dot_px;
                coverage[start..start + dot_px].fill(u8::MAX);
            }
        }
    }
    Some(GlyphRaster {
        left_px: 0,
        top_px: i32::try_from(7 * dot_px).ok()?,
        width_px,
        coverage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_match_in_the_maple_mono_family_counts() {
        assert_eq!(
            family_file("Maple Mono\n/fonts/MapleMono-Regular.ttf"),
            Some(PathBuf::from("/fonts/MapleMono-Regular.ttf"))
        );
        assert_eq!(
            family_file("Maple Mono,Maple Mono SemiBold\n/fonts/MapleMono-SemiBold.ttf"),
            Some(PathBuf::from("/fonts/MapleMono-SemiBold.ttf"))
        );
        assert_eq!(family_file("DejaVu Sans\n/fonts/DejaVuSans.ttf"), None);
        assert_eq!(family_file("Maple Mono NF\n/fonts/MapleMonoNF.ttf"), None);
        assert_eq!(family_file("Maple Mono\n"), None);
        assert_eq!(family_file(""), None);
    }

    #[test]
    fn bitmap_glyphs_scale_whole_dots_and_bold_widens_strokes() -> anyhow::Result<()> {
        let regular = bitmap_glyph('l', Weight::Regular, 2).context("an l glyph")?;
        let bold = bitmap_glyph('l', Weight::Bold, 2).context("a bold l glyph")?;
        assert_eq!(regular.width_px, 16);
        assert_eq!(regular.coverage.len(), 16 * 16);
        assert!(
            regular
                .coverage
                .iter()
                .all(|&dot| dot == 0 || dot == u8::MAX)
        );
        let inked = |glyph: &GlyphRaster| glyph.coverage.iter().filter(|&&dot| dot != 0).count();
        assert_eq!(inked(&regular) % 4, 0);
        assert!(inked(&bold) > inked(&regular));
        Ok(())
    }
}
