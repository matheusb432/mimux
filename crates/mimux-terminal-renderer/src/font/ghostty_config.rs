//! The font grid for a decoded Ghostty configuration.
//!
//! Follows the font settings Ghostty 1.3.1's `SharedGridSet.DerivedConfig` reads (see
//! `LICENSE-GHOSTTY`); settings the configuration models do not carry keep Ghostty's defaults.

use mimux_models::ghostty::{
    FontFamily,
    config::{FontFamilies, GhosttyConfig},
};

use super::{ContentScale, FontGridConfig, FontSizeError};

impl FontGridConfig {
    /// The grid Ghostty builds for `config` on a surface at `scale`.
    ///
    /// A configuration that names no family leaves the grid to its embedded-font fallbacks, so an
    /// installed `JetBrains Mono`, the face Ghostty embeds, leads them, and fontconfig's monospace
    /// family stands in without one.
    pub fn from_ghostty_config(
        config: &GhosttyConfig,
        scale: ContentScale,
    ) -> Result<Self, FontSizeError> {
        let mut grid = Self::new(scale.font_size(config.font_size.points())?);
        let FontFamilies {
            regular,
            bold,
            italic,
            bold_italic,
        } = &config.font_family;
        grid.regular.families = family_names(regular);
        grid.bold.families = family_names(bold);
        grid.italic.families = family_names(italic);
        grid.bold_italic.families = family_names(bold_italic);
        Ok(grid)
    }
}

fn family_names(families: &[FontFamily]) -> Vec<String> {
    families
        .iter()
        .map(|family| family.as_ref().to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::ghostty::config::FontSizePoints;

    use super::*;
    use crate::font::FontSize;

    fn families(names: &[&str]) -> Vec<FontFamily> {
        names
            .iter()
            .map(|name| FontFamily::try_new((*name).to_owned()).unwrap())
            .collect()
    }

    #[test]
    fn styles_take_their_configured_families_and_the_size_at_the_scale() {
        let config = GhosttyConfig {
            font_family: FontFamilies {
                regular: families(&["Iosevka Term", "Noto Sans Mono"]),
                bold: families(&["Iosevka Term Heavy"]),
                italic: families(&["Iosevka Term"]),
                bold_italic: Vec::new(),
            },
            font_size: FontSizePoints::try_new(13.5).unwrap(),
            ..GhosttyConfig::default()
        };
        let grid =
            FontGridConfig::from_ghostty_config(&config, ContentScale::new(2.0).unwrap()).unwrap();

        assert_eq!(grid.size, FontSize::new(13.5, 192, 192).unwrap());
        assert_eq!(grid.regular.families, ["Iosevka Term", "Noto Sans Mono"]);
        assert_eq!(grid.bold.families, ["Iosevka Term Heavy"]);
        assert_eq!(grid.italic.families, ["Iosevka Term"]);
        assert!(grid.bold_italic.families.is_empty(), "reuses regular");
        let defaults = FontGridConfig::new(grid.size);
        assert_eq!(grid.fallbacks, defaults.fallbacks);
        assert_eq!(grid.metric_modifiers, defaults.metric_modifiers);
    }

    #[test]
    fn ghostty_defaults_select_the_embedded_fallbacks_at_twelve_points() {
        let grid =
            FontGridConfig::from_ghostty_config(&GhosttyConfig::default(), ContentScale::UNSCALED)
                .unwrap();

        assert_eq!(
            grid,
            FontGridConfig::new(FontSize::new(12.0, 96, 96).unwrap())
        );
    }
}
