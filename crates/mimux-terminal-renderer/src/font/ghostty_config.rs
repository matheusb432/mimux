//! The font grid for a decoded Ghostty configuration.
//!
//! Follows the font settings Ghostty 1.4.0's `SharedGridSet.DerivedConfig` reads (see
//! `LICENSE-GHOSTTY`); settings the configuration models do not carry keep Ghostty's defaults.

use mimux_models::ghostty::{
    FontFamily,
    config::{
        FontFamilies, FontStyleChoice, FontStyles, GhosttyConfig, MetricAdjustment,
        MetricAdjustments,
    },
};

use super::{ContentScale, FontGridConfig, FontSizeError, FreetypeLoadFlags, StyleSelection};
use crate::metrics::{MetricKey, MetricModifier, MetricModifiers};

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
        let FontStyles {
            regular,
            bold,
            italic,
            bold_italic,
        } = &config.font_style;
        grid.regular.selection = style_selection(regular);
        grid.bold.selection = style_selection(bold);
        grid.italic.selection = style_selection(italic);
        grid.bold_italic.selection = style_selection(bold_italic);
        let flags = config.freetype_load_flags;
        grid.load_flags = FreetypeLoadFlags {
            hinting: flags.hinting,
            force_autohint: flags.force_autohint,
            monochrome: flags.monochrome,
            autohint: flags.autohint,
            light: flags.light,
        };
        grid.metric_modifiers = metric_modifiers(&config.metric_adjustments);
        Ok(grid)
    }
}

fn metric_modifiers(adjustments: &MetricAdjustments) -> MetricModifiers {
    let MetricAdjustments {
        cell_width,
        cell_height,
        font_baseline,
        underline_position,
        underline_thickness,
        strikethrough_position,
        strikethrough_thickness,
        overline_position,
        overline_thickness,
        cursor_thickness,
        cursor_height,
        box_thickness,
        icon_height,
    } = *adjustments;
    let mut modifiers = MetricModifiers::default();
    for (key, adjustment) in [
        (MetricKey::CellWidth, cell_width),
        (MetricKey::CellHeight, cell_height),
        (MetricKey::CellBaseline, font_baseline),
        (MetricKey::UnderlinePosition, underline_position),
        (MetricKey::UnderlineThickness, underline_thickness),
        (MetricKey::StrikethroughPosition, strikethrough_position),
        (MetricKey::StrikethroughThickness, strikethrough_thickness),
        (MetricKey::OverlinePosition, overline_position),
        (MetricKey::OverlineThickness, overline_thickness),
        (MetricKey::CursorThickness, cursor_thickness),
        (MetricKey::CursorHeight, cursor_height),
        (MetricKey::BoxThickness, box_thickness),
        (MetricKey::IconHeight, icon_height),
    ] {
        if let Some(adjustment) = adjustment {
            modifiers.set(key, metric_modifier(adjustment));
        }
    }
    modifiers
}

fn metric_modifier(adjustment: MetricAdjustment) -> MetricModifier {
    match adjustment {
        MetricAdjustment::Percent(percent) => MetricModifier::from_percent(percent.value()),
        MetricAdjustment::Pixels(pixels) => MetricModifier::Pixels(pixels),
    }
}

fn style_selection(choice: &FontStyleChoice) -> StyleSelection {
    match choice {
        FontStyleChoice::Default => StyleSelection::Default,
        FontStyleChoice::Disabled => StyleSelection::Disabled,
        FontStyleChoice::Named(name) => StyleSelection::Named(name.as_ref().to_owned()),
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
    use mimux_models::ghostty::{
        FontStyleName,
        config::{self, FontSizePoints},
    };

    use super::*;
    use crate::font::FontSize;

    fn families(names: &[&str]) -> Vec<FontFamily> {
        names
            .iter()
            .map(|name| FontFamily::try_new((*name).to_owned()).unwrap())
            .collect()
    }

    #[test]
    fn styles_and_hinting_follow_their_settings() {
        let semibold = FontStyleName::try_new("SemiBold".to_owned()).unwrap();
        let config = GhosttyConfig {
            font_style: FontStyles {
                regular: FontStyleChoice::Named(semibold),
                bold: FontStyleChoice::Disabled,
                ..FontStyles::default()
            },
            freetype_load_flags: config::FreetypeLoadFlags {
                light: false,
                ..config::FreetypeLoadFlags::default()
            },
            ..GhosttyConfig::default()
        };
        let grid =
            FontGridConfig::from_ghostty_config(&config, ContentScale::new(1.0).unwrap()).unwrap();

        assert_eq!(
            grid.regular.selection,
            StyleSelection::Named("SemiBold".to_owned())
        );
        assert_eq!(grid.bold.selection, StyleSelection::Disabled);
        assert_eq!(grid.italic.selection, StyleSelection::Default);
        assert_eq!(
            grid.load_flags,
            FreetypeLoadFlags {
                light: false,
                ..FreetypeLoadFlags::default()
            }
        );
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
    fn adjustments_become_the_metric_modifiers_they_name() {
        let config = GhosttyConfig {
            metric_adjustments: MetricAdjustments {
                cursor_height: Some(MetricAdjustment::Percent(
                    config::MetricPercent::try_new(-25.0).unwrap(),
                )),
                font_baseline: Some(MetricAdjustment::Pixels(2)),
                ..MetricAdjustments::default()
            },
            ..GhosttyConfig::default()
        };
        let grid = FontGridConfig::from_ghostty_config(&config, ContentScale::UNSCALED).unwrap();

        let mut expected = MetricModifiers::default();
        expected.set(MetricKey::CellBaseline, MetricModifier::Pixels(2));
        expected.set(MetricKey::CursorHeight, MetricModifier::Factor(0.75));
        assert_eq!(grid.metric_modifiers, expected);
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
