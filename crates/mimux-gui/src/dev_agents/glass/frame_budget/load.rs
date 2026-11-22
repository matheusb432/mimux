//! The loads of [the frame budget scene](super): the program the terminal runs, the shader over it,
//! and whether the glass moves.

use std::{ffi::OsString, fmt::Write as _, ops::RangeInclusive, path::Path};

use anyhow::Context as _;
use mimux_gui::tab_terminal::ProgramCommand;

use super::super::{SceneShader, panels};
use crate::invocation::FrameLoad;

/// How often a burst of glyphs the terminal has not drawn before arrives, as the burst script's
/// `sleep` takes it.
const GLYPH_BURST_INTERVAL: &str = "0.5";
const GLYPH_BURSTS_PER_SECOND: u64 = 2;
/// Each burst's lines of ideographs, which are two cells wide, and its emoji.
const BURST_IDEOGRAPH_LINES: usize = 8;
const BURST_IDEOGRAPHS_PER_LINE: usize = 40;
const BURST_EMOJI: usize = 16;
/// Bursts arrive from the window's start, so the run's first seconds spend some.
const GLYPH_BURST_SECONDS_EXTRA: u64 = 10;
/// Ideographs and syllables in the order bursts use them: CJK Unified Ideographs, their
/// Extension A, and Hangul syllables.
const IDEOGRAPH_RANGES: [RangeInclusive<u32>; 3] =
    [0x4E00..=0x9FFF, 0x3400..=0x4DBF, 0xAC00..=0xD7A3];
/// Pictograph blocks, most of whose characters fonts draw as emoji; the unassigned ones still
/// send the font looking for a fallback face.
const EMOJI_RANGES: [RangeInclusive<u32>; 5] = [
    0x1F300..=0x1F5FF,
    0x1F600..=0x1F64F,
    0x1F680..=0x1F6FF,
    0x1F900..=0x1F9FF,
    0x1FA70..=0x1FAFF,
];
/// The flood's lines, which the program writes again and again.
const FLOOD_LINES: usize = 4096;

/// The shader the terminal runs under `load`.
pub(super) const fn shader(load: FrameLoad) -> SceneShader {
    match load {
        FrameLoad::Shader | FrameLoad::Glass | FrameLoad::Combined => SceneShader::Landscape,
        FrameLoad::Idle | FrameLoad::Flood | FrameLoad::Glyphs => SceneShader::Plain,
    }
}

/// Whether the terminal's program writes output on its own under `load`, beyond what it printed
/// as it started.
pub(super) const fn writes_on_its_own(load: FrameLoad) -> bool {
    matches!(
        load,
        FrameLoad::Flood | FrameLoad::Combined | FrameLoad::Glyphs
    )
}

/// Whether the Agents column and the palette open and close in turn under `load`.
pub(super) const fn moves_glass(load: FrameLoad) -> bool {
    matches!(load, FrameLoad::Glass | FrameLoad::Combined)
}

/// The program the terminal runs under `load` for a run of `seconds`, writing what it reads
/// into `directory`.
pub(super) fn program(
    load: FrameLoad,
    directory: &Path,
    seconds: u64,
) -> anyhow::Result<ProgramCommand> {
    let arguments: Vec<OsString> = match load {
        FrameLoad::Idle | FrameLoad::Shader | FrameLoad::Glass => vec![
            OsString::from("printf '%b%b' \"$0\" \"$1\"; exec sleep 100000"),
            OsString::from(panels::dense_text()),
            OsString::from(panels::STATUS_LINE),
        ],
        FrameLoad::Flood | FrameLoad::Combined => {
            let flood = directory.join("flood.txt");
            std::fs::write(&flood, flood_text()).context("writing the flood's text")?;
            vec![
                OsString::from("while :; do cat \"$0\"; done"),
                flood.into_os_string(),
            ]
        }
        FrameLoad::Glyphs => {
            let bursts = directory.join("bursts");
            std::fs::create_dir_all(&bursts).context("making the bursts' directory")?;
            let count = (seconds + GLYPH_BURST_SECONDS_EXTRA) * GLYPH_BURSTS_PER_SECOND;
            for (index, burst) in glyph_bursts(usize::try_from(count)?)?.iter().enumerate() {
                std::fs::write(bursts.join(format!("{index:06}.txt")), burst)
                    .context("writing a burst of glyphs")?;
            }
            vec![
                OsString::from(format!(
                    "for burst in \"$0\"/*; do cat \"$burst\"; sleep {GLYPH_BURST_INTERVAL}; done; \
                     exec sleep 100000"
                )),
                bursts.into_os_string(),
            ]
        }
    };
    Ok(ProgramCommand::new(
        OsString::from("/bin/sh"),
        std::iter::once(OsString::from("-c"))
            .chain(arguments)
            .collect(),
    ))
}

/// Invented log lines in several colors, each with its own numbers.
fn flood_text() -> String {
    const LEVELS: [(&str, &str); 4] = [
        ("32", "INFO "),
        ("36", "DEBUG"),
        ("33", "WARN "),
        ("35", "TRACE"),
    ];
    const MODULES: [&str; 6] = [
        "queue::tenant",
        "invoice::rounding",
        "ledger::replay",
        "export::csv",
        "retry::backoff",
        "billing::cycle",
    ];
    let mut text = String::new();
    for line in 0..FLOOD_LINES {
        let (color, level) = LEVELS[line % LEVELS.len()];
        let module = MODULES[(line / 3) % MODULES.len()];
        let millis = (line * 7919) % 100_000;
        // Writing to a string cannot fail.
        let _ = write!(
            text,
            "\x1b[2m12:{:02}:{:02}.{:03}\x1b[0m \x1b[{color}m{level}\x1b[0m \x1b[1m{module}\x1b[0m \
             settled batch {line:05} for tenant {:03} in {}.{:03}s with {} invoices\r\n",
            (line / 3600) % 60,
            (line / 60) % 60,
            millis % 1000,
            line % 997,
            millis / 1000,
            millis % 1000,
            (line * 31) % 4096,
        );
    }
    text
}

/// `count` bursts of text, each of ideographs and emoji that no earlier burst holds.
fn glyph_bursts(count: usize) -> anyhow::Result<Vec<String>> {
    let mut ideographs = IDEOGRAPH_RANGES
        .into_iter()
        .flatten()
        .filter_map(char::from_u32);
    let mut emoji = EMOJI_RANGES
        .into_iter()
        .flatten()
        .filter_map(char::from_u32);
    let mut bursts = Vec::with_capacity(count);
    for _ in 0..count {
        let mut burst = String::new();
        for _ in 0..BURST_IDEOGRAPH_LINES {
            let line: String = ideographs
                .by_ref()
                .take(BURST_IDEOGRAPHS_PER_LINE)
                .collect();
            anyhow::ensure!(
                line.chars().count() == BURST_IDEOGRAPHS_PER_LINE,
                "the bursts ran out of ideographs after {} bursts",
                bursts.len()
            );
            burst.push_str(&line);
            burst.push_str("\r\n");
        }
        let line: String = emoji.by_ref().take(BURST_EMOJI).collect();
        anyhow::ensure!(
            line.chars().count() == BURST_EMOJI,
            "the bursts ran out of emoji after {} bursts",
            bursts.len()
        );
        burst.push_str(&line);
        burst.push_str("\r\n");
        bursts.push(burst);
    }
    Ok(bursts)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_burst_holds_glyphs_no_earlier_burst_held() {
        let count = 60;
        let bursts = glyph_bursts(count).unwrap();
        assert_eq!(bursts.len(), count);
        let mut seen = HashSet::new();
        for burst in &bursts {
            let glyphs: Vec<char> = burst.chars().filter(|glyph| !glyph.is_ascii()).collect();
            assert_eq!(
                glyphs.len(),
                BURST_IDEOGRAPH_LINES * BURST_IDEOGRAPHS_PER_LINE + BURST_EMOJI
            );
            assert!(glyphs.into_iter().all(|glyph| seen.insert(glyph)));
        }
    }

    #[test]
    fn bursts_beyond_the_emoji_blocks_are_refused() {
        assert!(glyph_bursts(1000).is_err());
    }

    #[test]
    fn the_flood_writes_whole_lines_that_differ() {
        let text = flood_text();
        let lines: Vec<&str> = text.split_terminator("\r\n").collect();
        assert_eq!(lines.len(), FLOOD_LINES);
        assert_eq!(lines.iter().collect::<HashSet<_>>().len(), FLOOD_LINES);
    }
}
