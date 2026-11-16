//! Fonts compiled into the renderer, as Ghostty 1.4.0 embeds them; `fonts/PROVENANCE` gives
//! their sources and licenses.

/// A font file compiled into the renderer.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum EmbeddedFont {
    /// Symbols Nerd Font from Nerd Fonts 3.4.0: icons in the private use areas.
    SymbolsNerdFont,
    /// Noto Color Emoji 2.051.
    NotoColorEmoji,
    /// Noto Emoji 3.005, the monochrome emoji for text presentation.
    NotoEmoji,
}

impl EmbeddedFont {
    /// The fonts Ghostty 1.4.0 embeds after `JetBrains Mono`, in its order.
    pub const GHOSTTY: [Self; 3] = [Self::SymbolsNerdFont, Self::NotoColorEmoji, Self::NotoEmoji];

    /// The font file's bytes.
    pub(crate) const fn data(self) -> &'static [u8] {
        match self {
            Self::SymbolsNerdFont => include_bytes!("../../fonts/SymbolsNerdFont-Regular.ttf"),
            Self::NotoColorEmoji => include_bytes!("../../fonts/NotoColorEmoji.ttf"),
            Self::NotoEmoji => include_bytes!("../../fonts/NotoEmoji-Regular.ttf"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use sha2::{Digest as _, Sha256};

    use super::EmbeddedFont;

    #[test]
    fn embedded_fonts_match_their_pinned_checksums() {
        let checksums = include_str!("../../fonts/SHA256SUMS");
        for (font, file) in [
            (EmbeddedFont::SymbolsNerdFont, "SymbolsNerdFont-Regular.ttf"),
            (EmbeddedFont::NotoColorEmoji, "NotoColorEmoji.ttf"),
            (EmbeddedFont::NotoEmoji, "NotoEmoji-Regular.ttf"),
        ] {
            let pinned = checksums
                .lines()
                .find_map(|line| line.strip_suffix(file)?.strip_suffix("  "))
                .unwrap();
            let digest = Sha256::digest(font.data())
                .iter()
                .fold(String::new(), |mut hex, byte| {
                    write!(hex, "{byte:02x}").unwrap();
                    hex
                });
            assert_eq!(digest, pinned, "{file}");
        }
    }
}
