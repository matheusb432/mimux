//! Applies one configuration entry to a [`GhosttyConfig`] with Ghostty's repeat semantics:
//! later scalars win, repeatable keys accumulate, and an empty value restores the default.

use std::time::Duration;

use mimux_models::ghostty::{
    FontFamily, FontStyleName, ShaderPath, Theme,
    config::{
        BackgroundOpacity, CLICK_REPEAT_INTERVAL_DEFAULT, ClipboardWriteLimit, CopyOnSelect,
        CursorStyle, CustomShader, CustomShaderAnimation, FontSizePoints, FontStyleChoice,
        FreetypeLoadFlags, GhosttyConfig, ImageStorageLimit, MetricAdjustment, MetricAdjustments,
        MetricPercent, MouseScrollMultiplier, MouseShiftCapture, ScrollMultiplier, ThemeSelection,
        WindowPadding, WindowPaddingBalance, WindowPaddingColor,
    },
};

use super::{
    color, font_feature, keybind, known_keys, lines,
    number::{Radix, parse_integer},
    path::{self, PathBase},
    zig_string,
};

/// Keys Mimux applies; `config-file` is resolved while files load.
pub(super) const SUPPORTED_KEYS: &[&str] = &[
    "font-family",
    "font-family-bold",
    "font-family-italic",
    "font-family-bold-italic",
    "font-style",
    "font-style-bold",
    "font-style-italic",
    "font-style-bold-italic",
    "freetype-load-flags",
    "font-feature",
    "font-size",
    "adjust-cell-width",
    "adjust-cell-height",
    "adjust-font-baseline",
    "adjust-underline-position",
    "adjust-underline-thickness",
    "adjust-strikethrough-position",
    "adjust-strikethrough-thickness",
    "adjust-overline-position",
    "adjust-overline-thickness",
    "adjust-cursor-thickness",
    "adjust-cursor-height",
    "adjust-box-thickness",
    "adjust-icon-height",
    "theme",
    "palette",
    "background",
    "foreground",
    "cursor-color",
    "cursor-text",
    "selection-background",
    "selection-foreground",
    "background-opacity",
    "window-padding-x",
    "window-padding-y",
    "window-padding-balance",
    "window-padding-color",
    "cursor-style",
    "cursor-style-blink",
    "custom-shader",
    "custom-shader-animation",
    "custom-shader-fps",
    "keybind",
    "copy-on-select",
    "clipboard-paste-protection",
    "click-repeat-interval",
    "mouse-scroll-multiplier",
    "mouse-shift-capture",
    "gtk-horizontal-tab-scroll",
    "tab-inherit-working-directory",
    "image-storage-limit",
    "clipboard-write-limit-bytes",
    "config-file",
];

/// Keys Mimux adds to Ghostty's, among [`SUPPORTED_KEYS`].
#[cfg(test)]
pub(super) const MIMUX_ONLY_KEYS: &[&str] = &["custom-shader-fps"];

#[derive(Debug, Eq, PartialEq)]
pub(super) enum EntryError {
    /// A Ghostty key Mimux does not apply.
    IgnoredKey,
    /// A key Ghostty does not accept either.
    UnknownKey,
    MissingValue,
    InvalidValue(String),
}

pub(super) fn apply(
    config: &mut GhosttyConfig,
    key: &str,
    value: Option<&str>,
    base: &PathBase<'_>,
) -> Result<(), EntryError> {
    if !SUPPORTED_KEYS.contains(&key) {
        return Err(if known_keys::is_ghostty_key(key) {
            EntryError::IgnoredKey
        } else {
            EntryError::UnknownKey
        });
    }
    if let Some(adjustment) = metric_adjustment(&mut config.metric_adjustments, key) {
        *adjustment = match value {
            None => return Err(EntryError::MissingValue),
            Some("") => None,
            Some(value) => Some(decode_metric_adjustment(value).map_err(EntryError::InvalidValue)?),
        };
        return Ok(());
    }
    match value {
        None => apply_flag(config, key),
        Some("") => reset(config, key),
        Some(value) => apply_value(config, key, value, base).map_err(EntryError::InvalidValue),
    }
}

/// A key without `=` sets a boolean; other keys need a value.
fn apply_flag(config: &mut GhosttyConfig, key: &str) -> Result<(), EntryError> {
    match key {
        "cursor-style-blink" => config.cursor_style_blink = Some(true),
        "clipboard-paste-protection" => config.clipboard_paste_protection = true,
        "gtk-horizontal-tab-scroll" => config.gtk_horizontal_tab_scroll = true,
        "tab-inherit-working-directory" => config.tab_inherit_working_directory = true,
        "config-file" => {}
        _ => return Err(EntryError::MissingValue),
    }
    Ok(())
}

fn reset(config: &mut GhosttyConfig, key: &str) -> Result<(), EntryError> {
    let defaults = GhosttyConfig::default();
    match key {
        "font-family" => config.font_family.regular.clear(),
        "font-family-bold" => config.font_family.bold.clear(),
        "font-family-italic" => config.font_family.italic.clear(),
        "font-family-bold-italic" => config.font_family.bold_italic.clear(),
        "font-style" => config.font_style.regular = FontStyleChoice::Default,
        "font-style-bold" => config.font_style.bold = FontStyleChoice::Default,
        "font-style-italic" => config.font_style.italic = FontStyleChoice::Default,
        "font-style-bold-italic" => config.font_style.bold_italic = FontStyleChoice::Default,
        "freetype-load-flags" => config.freetype_load_flags = defaults.freetype_load_flags,
        "font-feature" => config.font_features.clear(),
        "font-size" => config.font_size = defaults.font_size,
        "theme" => config.theme = defaults.theme,
        "palette" => config.palette = defaults.palette,
        "background" => config.background = defaults.background,
        "foreground" => config.foreground = defaults.foreground,
        "cursor-color" => config.cursor_color = defaults.cursor_color,
        "cursor-text" => config.cursor_text = defaults.cursor_text,
        "selection-background" => config.selection_background = defaults.selection_background,
        "selection-foreground" => config.selection_foreground = defaults.selection_foreground,
        "background-opacity" => config.background_opacity = defaults.background_opacity,
        "window-padding-x" => config.window_padding_x = defaults.window_padding_x,
        "window-padding-y" => config.window_padding_y = defaults.window_padding_y,
        "window-padding-balance" => {
            config.window_padding_balance = defaults.window_padding_balance;
        }
        "window-padding-color" => config.window_padding_color = defaults.window_padding_color,
        "cursor-style" => config.cursor_style = defaults.cursor_style,
        "cursor-style-blink" => config.cursor_style_blink = defaults.cursor_style_blink,
        "custom-shader" => config.custom_shaders.clear(),
        "custom-shader-animation" => {
            config.custom_shader_animation = defaults.custom_shader_animation;
        }
        "custom-shader-fps" => config.custom_shader_fps = defaults.custom_shader_fps,
        "keybind" => config.keybinds.clear(),
        "copy-on-select" => config.copy_on_select = defaults.copy_on_select,
        "clipboard-paste-protection" => {
            config.clipboard_paste_protection = defaults.clipboard_paste_protection;
        }
        "click-repeat-interval" => config.click_repeat_interval = defaults.click_repeat_interval,
        "mouse-scroll-multiplier" => {
            config.mouse_scroll_multiplier = defaults.mouse_scroll_multiplier;
        }
        "mouse-shift-capture" => config.mouse_shift_capture = defaults.mouse_shift_capture,
        "gtk-horizontal-tab-scroll" => {
            config.gtk_horizontal_tab_scroll = defaults.gtk_horizontal_tab_scroll;
        }
        "tab-inherit-working-directory" => {
            config.tab_inherit_working_directory = defaults.tab_inherit_working_directory;
        }
        "image-storage-limit" => config.image_storage_limit = defaults.image_storage_limit,
        "clipboard-write-limit-bytes" => {
            config.clipboard_write_limit = defaults.clipboard_write_limit;
        }
        "config-file" => {}
        _ => return Err(EntryError::UnknownKey),
    }
    Ok(())
}

fn apply_value(
    config: &mut GhosttyConfig,
    key: &str,
    value: &str,
    base: &PathBase<'_>,
) -> Result<(), String> {
    match key {
        "font-family" => config.font_family.regular.push(font_family(value)?),
        "font-family-bold" => config.font_family.bold.push(font_family(value)?),
        "font-family-italic" => config.font_family.italic.push(font_family(value)?),
        "font-family-bold-italic" => config.font_family.bold_italic.push(font_family(value)?),
        "font-style" => config.font_style.regular = font_style(value)?,
        "font-style-bold" => config.font_style.bold = font_style(value)?,
        "font-style-italic" => config.font_style.italic = font_style(value)?,
        "font-style-bold-italic" => config.font_style.bold_italic = font_style(value)?,
        "freetype-load-flags" => config.freetype_load_flags = freetype_load_flags(value)?,
        "font-feature" => {
            let mut rejected = None;
            for feature in font_feature::decode_list(value) {
                match feature {
                    Ok(feature) => config.font_features.push(feature),
                    Err(text) => {
                        rejected.get_or_insert(text);
                    }
                }
            }
            if let Some(text) = rejected {
                return Err(format!("`{text}` is not a font feature setting"));
            }
        }
        "font-size" => {
            config.font_size =
                FontSizePoints::try_new(number(value)?).map_err(|error| error.to_string())?;
        }
        "theme" => config.theme = Some(theme(value)?),
        "palette" => {
            let (index, color) = value
                .split_once('=')
                .ok_or("a palette entry is `index=color`")?;
            let index = parse_integer(index.trim_matches([' ', '\t']), Radix::Prefixed)
                .ok_or("a palette index is 0 to 255")?;
            config.palette.set(index, rgb(color)?);
        }
        "background" => config.background = rgb(value)?,
        "foreground" => config.foreground = rgb(value)?,
        "cursor-color" => config.cursor_color = Some(terminal_color(value)?),
        "cursor-text" => config.cursor_text = Some(terminal_color(value)?),
        "selection-background" => config.selection_background = Some(terminal_color(value)?),
        "selection-foreground" => config.selection_foreground = Some(terminal_color(value)?),
        "background-opacity" => {
            config.background_opacity =
                BackgroundOpacity::clamped(number(value)?).map_err(|error| error.to_string())?;
        }
        "window-padding-x" => config.window_padding_x = padding(value)?,
        "window-padding-y" => config.window_padding_y = padding(value)?,
        "window-padding-balance" => config.window_padding_balance = padding_balance(value)?,
        "window-padding-color" => {
            config.window_padding_color = choice(
                value,
                &[
                    ("background", WindowPaddingColor::Background),
                    ("extend", WindowPaddingColor::Extend),
                    ("extend-always", WindowPaddingColor::ExtendAlways),
                ],
            )?;
        }
        "cursor-style" => {
            config.cursor_style = choice(
                value,
                &[
                    ("block", CursorStyle::Block),
                    ("bar", CursorStyle::Bar),
                    ("underline", CursorStyle::Underline),
                    ("block_hollow", CursorStyle::BlockHollow),
                ],
            )?;
        }
        "cursor-style-blink" => config.cursor_style_blink = Some(boolean(value)?),
        "custom-shader" => {
            if let Some(shader) = path::decode(value) {
                let path = path::resolve(shader.text, base)?;
                config.custom_shaders.push(CustomShader {
                    path: ShaderPath::try_new(path).map_err(|error| error.to_string())?,
                    optional: shader.optional,
                });
            }
        }
        "custom-shader-animation" => {
            config.custom_shader_animation = choice(
                value,
                &[
                    ("false", CustomShaderAnimation::Disabled),
                    ("true", CustomShaderAnimation::Focused),
                    ("always", CustomShaderAnimation::Always),
                ],
            )?;
        }
        "custom-shader-fps" => {
            config.custom_shader_fps = value.parse().map_err(|error| format!("{error}"))?;
        }
        "keybind" => config.keybinds.push(keybind::decode(value)?),
        "config-file" => {}
        _ => return apply_input_value(config, key, value),
    }
    Ok(())
}

/// The pointer, selection, and clipboard settings.
fn apply_input_value(config: &mut GhosttyConfig, key: &str, value: &str) -> Result<(), String> {
    match key {
        "copy-on-select" => {
            config.copy_on_select = choice(
                value,
                &[
                    ("none", CopyOnSelect::Disabled),
                    ("primary", CopyOnSelect::Primary),
                    ("clipboard", CopyOnSelect::Clipboard),
                    ("both", CopyOnSelect::Both),
                    ("true", CopyOnSelect::Primary),
                    ("false", CopyOnSelect::Disabled),
                ],
            )?;
        }
        "clipboard-paste-protection" => config.clipboard_paste_protection = boolean(value)?,
        "gtk-horizontal-tab-scroll" => config.gtk_horizontal_tab_scroll = boolean(value)?,
        "tab-inherit-working-directory" => {
            config.tab_inherit_working_directory = boolean(value)?;
        }
        "click-repeat-interval" => config.click_repeat_interval = click_repeat_interval(value)?,
        "mouse-scroll-multiplier" => {
            config.mouse_scroll_multiplier =
                scroll_multiplier(value, config.mouse_scroll_multiplier)?;
        }
        "mouse-shift-capture" => {
            config.mouse_shift_capture = choice(
                value,
                &[
                    ("false", MouseShiftCapture::Disabled),
                    ("true", MouseShiftCapture::Enabled),
                    ("never", MouseShiftCapture::Never),
                    ("always", MouseShiftCapture::Always),
                ],
            )?;
        }
        "image-storage-limit" => {
            config.image_storage_limit = ImageStorageLimit::from_bytes(
                parse_integer(value, Radix::Prefixed).ok_or("expected a whole number of bytes")?,
            );
        }
        "clipboard-write-limit-bytes" => {
            config.clipboard_write_limit = if value == "unlimited" {
                ClipboardWriteLimit::Unlimited
            } else {
                ClipboardWriteLimit::Bytes(
                    parse_integer(value, Radix::Prefixed)
                        .ok_or("expected a whole number of bytes or `unlimited`")?,
                )
            };
        }
        _ => return Err(format!("`{key}` is not supported")),
    }
    Ok(())
}

/// The setting an `adjust-*` key changes.
fn metric_adjustment<'a>(
    adjustments: &'a mut MetricAdjustments,
    key: &str,
) -> Option<&'a mut Option<MetricAdjustment>> {
    Some(match key {
        "adjust-cell-width" => &mut adjustments.cell_width,
        "adjust-cell-height" => &mut adjustments.cell_height,
        "adjust-font-baseline" => &mut adjustments.font_baseline,
        "adjust-underline-position" => &mut adjustments.underline_position,
        "adjust-underline-thickness" => &mut adjustments.underline_thickness,
        "adjust-strikethrough-position" => &mut adjustments.strikethrough_position,
        "adjust-strikethrough-thickness" => &mut adjustments.strikethrough_thickness,
        "adjust-overline-position" => &mut adjustments.overline_position,
        "adjust-overline-thickness" => &mut adjustments.overline_thickness,
        "adjust-cursor-thickness" => &mut adjustments.cursor_thickness,
        "adjust-cursor-height" => &mut adjustments.cursor_height,
        "adjust-box-thickness" => &mut adjustments.box_thickness,
        "adjust-icon-height" => &mut adjustments.icon_height,
        _ => return None,
    })
}

/// A percentage ending in `%` or a whole number of pixels, as Ghostty's
/// `Metrics.Modifier.parse` reads them.
fn decode_metric_adjustment(value: &str) -> Result<MetricAdjustment, String> {
    const EXPECTED: &str = "expected whole pixels such as `-2` or a percentage such as `20%`";
    match value.strip_suffix('%') {
        Some(percent) => {
            let percent = percent.parse().map_err(|_| EXPECTED.to_owned())?;
            MetricPercent::try_new(percent)
                .map(MetricAdjustment::Percent)
                .map_err(|error| error.to_string())
        }
        None => parse_integer(value, Radix::Decimal)
            .map(MetricAdjustment::Pixels)
            .ok_or_else(|| EXPECTED.to_owned()),
    }
}

/// Milliseconds, where `0` selects Ghostty's Linux default.
fn click_repeat_interval(value: &str) -> Result<Duration, String> {
    let milliseconds: u32 =
        parse_integer(value, Radix::Prefixed).ok_or("expected a whole number of milliseconds")?;
    Ok(match milliseconds {
        0 => CLICK_REPEAT_INTERVAL_DEFAULT,
        milliseconds => Duration::from_millis(u64::from(milliseconds)),
    })
}

/// `precision:N,discrete:N` setting either or both, or one number for both, as Ghostty's
/// `MouseScrollMultiplier.parseCLI` reads it; fields left out keep `current`.
fn scroll_multiplier(
    value: &str,
    current: MouseScrollMultiplier,
) -> Result<MouseScrollMultiplier, String> {
    let factor = |text: &str| {
        let number = text
            .trim_matches([' ', '\t'])
            .parse::<f64>()
            .map_err(|_| "expected a number or `precision:N,discrete:N`".to_owned())?;
        ScrollMultiplier::clamped(number).map_err(|error| error.to_string())
    };
    if !value.contains(':') {
        let both = factor(value)?;
        return Ok(MouseScrollMultiplier {
            precision: both,
            discrete: both,
        });
    }
    let mut multiplier = current;
    for part in value.split(',') {
        let (device, number) = part
            .split_once(':')
            .ok_or("expected a number or `precision:N,discrete:N`")?;
        match device.trim_matches([' ', '\t']) {
            "precision" => multiplier.precision = factor(number)?,
            "discrete" => multiplier.discrete = factor(number)?,
            device => return Err(format!("`{device}` is not `precision` or `discrete`")),
        }
    }
    Ok(multiplier)
}

fn font_family(value: &str) -> Result<FontFamily, String> {
    FontFamily::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn font_style(value: &str) -> Result<FontStyleChoice, String> {
    Ok(match value {
        "default" => FontStyleChoice::Default,
        "false" => FontStyleChoice::Disabled,
        _ => FontStyleChoice::Named(
            FontStyleName::try_new(value.to_owned()).map_err(|error| error.to_string())?,
        ),
    })
}

/// Ghostty's flag syntax: a boolean sets every flag; otherwise each comma-separated flag name,
/// negated by a `no-` prefix, applies over Ghostty's defaults.
fn freetype_load_flags(value: &str) -> Result<FreetypeLoadFlags, String> {
    if let Ok(all) = boolean(value) {
        return Ok(FreetypeLoadFlags {
            hinting: all,
            force_autohint: all,
            monochrome: all,
            autohint: all,
            light: all,
        });
    }
    let mut flags = FreetypeLoadFlags::default();
    for part in value.split(',') {
        let part = part.trim_matches([' ', '\t']);
        let (name, enabled) = part
            .strip_prefix("no-")
            .map_or((part, true), |name| (name, false));
        let flag = match name {
            "hinting" => &mut flags.hinting,
            "force-autohint" => &mut flags.force_autohint,
            "monochrome" => &mut flags.monochrome,
            "autohint" => &mut flags.autohint,
            "light" => &mut flags.light,
            _ => return Err(format!("`{name}` is not a FreeType load flag")),
        };
        *flag = enabled;
    }
    Ok(flags)
}

fn number<T: std::str::FromStr>(value: &str) -> Result<T, String> {
    value.parse().map_err(|_| "expected a number".to_owned())
}

fn rgb(value: &str) -> Result<mimux_models::rgb_color::RgbColor, String> {
    color::decode_rgb(value)
        .ok_or_else(|| "expected `#rrggbb`, `#rgb`, `rgb:r/g/b`, or an X11 color name".to_owned())
}

fn terminal_color(value: &str) -> Result<mimux_models::ghostty::config::TerminalColor, String> {
    color::decode_terminal_color(value)
        .ok_or_else(|| "expected a color, `cell-foreground`, or `cell-background`".to_owned())
}

fn padding(value: &str) -> Result<WindowPadding, String> {
    let points = |text: &str| {
        parse_integer(text.trim_matches([' ', '\t']), Radix::Decimal)
            .ok_or_else(|| "padding is one or two whole numbers of points".to_owned())
    };
    let (start, end) = value.split_once(',').unwrap_or((value, value));
    Ok(WindowPadding {
        start_points: points(start)?,
        end_points: points(end)?,
    })
}

/// `false`, `true`, or `equal`; unlike a boolean, Ghostty 1.4.0 reads no other spellings.
fn padding_balance(value: &str) -> Result<WindowPaddingBalance, String> {
    choice(
        value,
        &[
            ("false", WindowPaddingBalance::Disabled),
            ("true", WindowPaddingBalance::TopLimited),
            ("equal", WindowPaddingBalance::Equal),
        ],
    )
}

fn boolean(value: &str) -> Result<bool, String> {
    match value {
        "1" | "t" | "T" | "true" => Ok(true),
        "0" | "f" | "F" | "false" => Ok(false),
        _ => Err("expected `true` or `false`".to_owned()),
    }
}

fn choice<T: Copy>(value: &str, choices: &[(&str, T)]) -> Result<T, String> {
    choices
        .iter()
        .find_map(|(name, choice)| (*name == value).then_some(*choice))
        .ok_or_else(|| {
            let names = choices
                .iter()
                .map(|(name, _)| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("expected one of {names}")
        })
}

/// A name, or `light:NAME,dark:NAME` in either order.
fn theme(value: &str) -> Result<ThemeSelection, String> {
    let theme_name =
        |name: String| Theme::try_new(name).map_err(|error| format!("theme name: {error}"));
    if !value.contains([',', '=', ':']) {
        let name = theme_name(value.trim_matches([' ', '\t']).to_owned())?;
        return Ok(ThemeSelection {
            light: name.clone(),
            dark: name,
        });
    }
    let mut light = None;
    let mut dark = None;
    for part in split_unquoted_commas(value)? {
        let (side, name) = part
            .split_once(':')
            .ok_or("a theme pair is `light:NAME,dark:NAME`")?;
        let name = name.trim_matches([' ', '\t']);
        let name = if name.len() >= 2 && name.starts_with('"') && name.ends_with('"') {
            zig_string::decode(lines::unquote(name))
                .and_then(|name| String::from_utf8(name).ok())
                .ok_or("a quoted theme name is malformed or not UTF-8")?
        } else {
            name.to_owned()
        };
        match side.trim_matches([' ', '\t']) {
            "light" => light = Some(theme_name(name)?),
            "dark" => dark = Some(theme_name(name)?),
            side => return Err(format!("`{side}` is not `light` or `dark`")),
        }
    }
    match (light, dark) {
        (Some(light), Some(dark)) => Ok(ThemeSelection { light, dark }),
        _ => Err("a theme pair names both `light:` and `dark:`".to_owned()),
    }
}

fn split_unquoted_commas(value: &str) -> Result<Vec<&str>, String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    for (index, byte) in value.bytes().enumerate() {
        match (escaped, byte) {
            (true, _) => escaped = false,
            (false, b'\\') => escaped = true,
            (false, b'"') => quoted = !quoted,
            (false, b',') if !quoted => {
                parts.push(&value[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if quoted || escaped {
        return Err("a theme value has an unclosed quote or escape".to_owned());
    }
    parts.push(&value[start..]);
    Ok(parts)
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;

    use mimux_models::{
        ghostty::config::{FontFeature, FontFeatureTag, PaletteOverrides, TerminalColor},
        rgb_color::RgbColor,
    };

    use super::*;

    fn base() -> PathBase<'static> {
        PathBase {
            directory: Path::new("/config/ghostty"),
            home: Some(Path::new("/home/user")),
        }
    }

    fn applied(entries: &[(&str, Option<&str>)]) -> Result<GhosttyConfig, String> {
        let mut config = GhosttyConfig::default();
        for (key, value) in entries {
            apply(&mut config, key, *value, &base())
                .map_err(|error| format!("{key}: {error:?}"))?;
        }
        Ok(config)
    }

    fn rejects(key: &str, value: &str) -> bool {
        matches!(
            apply(&mut GhosttyConfig::default(), key, Some(value), &base()),
            Err(EntryError::InvalidValue(_))
        )
    }

    fn family(name: &str) -> Result<FontFamily, String> {
        FontFamily::try_new(name.to_owned()).map_err(|error| error.to_string())
    }

    fn theme_name(name: &str) -> Result<Theme, String> {
        Theme::try_new(name.to_owned()).map_err(|error| error.to_string())
    }

    fn shader(path: &str, optional: bool) -> Result<CustomShader, String> {
        Ok(CustomShader {
            path: ShaderPath::try_new(path.into()).map_err(|error| error.to_string())?,
            optional,
        })
    }

    #[test]
    fn font_styles_and_freetype_load_flags_follow_ghostty_syntax() -> Result<(), String> {
        let config = applied(&[
            ("font-style", Some("SemiBold")),
            ("font-style-bold", Some("false")),
            ("font-style-italic", Some("Light Italic")),
            ("font-style-italic", Some("default")),
            ("font-style-bold-italic", Some("Heavy")),
            ("font-style-bold-italic", Some("")),
            (
                "freetype-load-flags",
                Some("hinting,no-force-autohint,no-monochrome,autohint,no-light"),
            ),
        ])?;
        let semibold = FontStyleName::try_new("SemiBold".to_owned()).map_err(|e| e.to_string())?;
        assert_eq!(config.font_style.regular, FontStyleChoice::Named(semibold));
        assert_eq!(config.font_style.bold, FontStyleChoice::Disabled);
        assert_eq!(config.font_style.italic, FontStyleChoice::Default);
        assert_eq!(config.font_style.bold_italic, FontStyleChoice::Default);
        let defaults = FreetypeLoadFlags::default();
        assert_eq!(
            config.freetype_load_flags,
            FreetypeLoadFlags {
                light: false,
                ..defaults
            }
        );
        // Each value starts over from Ghostty's defaults, and a boolean sets every flag.
        let repeated = applied(&[
            ("freetype-load-flags", Some("no-light")),
            ("freetype-load-flags", Some(" monochrome ")),
        ])?;
        assert_eq!(
            repeated.freetype_load_flags,
            FreetypeLoadFlags {
                monochrome: true,
                ..defaults
            }
        );
        let none = applied(&[("freetype-load-flags", Some("false"))])?;
        assert_eq!(
            none.freetype_load_flags,
            FreetypeLoadFlags {
                hinting: false,
                force_autohint: false,
                monochrome: false,
                autohint: false,
                light: false,
            }
        );
        assert!(rejects("freetype-load-flags", "hinting,sharp"));
        assert!(rejects("font-style", " "));
        Ok(())
    }

    #[test]
    fn copy_on_select_takes_ghostty_1_4_values_and_boolean_aliases() -> Result<(), String> {
        for (value, copy_on_select) in [
            ("none", CopyOnSelect::Disabled),
            ("primary", CopyOnSelect::Primary),
            ("clipboard", CopyOnSelect::Clipboard),
            ("both", CopyOnSelect::Both),
            ("true", CopyOnSelect::Primary),
            ("false", CopyOnSelect::Disabled),
        ] {
            let config = applied(&[("copy-on-select", Some(value))])?;
            assert_eq!(config.copy_on_select, copy_on_select, "{value}");
        }
        let reset = applied(&[
            ("copy-on-select", Some("both")),
            ("copy-on-select", Some("")),
        ])?;
        assert_eq!(reset.copy_on_select, CopyOnSelect::Primary);
        Ok(())
    }

    #[test]
    fn metric_adjustments_take_pixels_or_percentages_and_reset_on_empty_values()
    -> Result<(), String> {
        let percent = |value| {
            MetricPercent::try_new(value)
                .map(MetricAdjustment::Percent)
                .map_err(|error| error.to_string())
        };
        let config = applied(&[
            ("adjust-cursor-height", Some("40%")),
            ("adjust-cursor-thickness", Some("+2")),
            ("adjust-cell-height", Some("-1_0")),
            ("adjust-cell-width", Some("-12.5%")),
            ("adjust-icon-height", Some("3")),
            ("adjust-icon-height", Some("")),
            ("adjust-box-thickness", Some("1")),
        ])?;
        assert_eq!(
            config.metric_adjustments,
            MetricAdjustments {
                cursor_height: Some(percent(40.0)?),
                cursor_thickness: Some(MetricAdjustment::Pixels(2)),
                cell_height: Some(MetricAdjustment::Pixels(-10)),
                cell_width: Some(percent(-12.5)?),
                box_thickness: Some(MetricAdjustment::Pixels(1)),
                ..MetricAdjustments::default()
            }
        );
        Ok(())
    }

    #[test]
    fn repeatable_keys_accumulate_and_reset_on_empty_values() -> Result<(), String> {
        let config = applied(&[
            ("font-family", Some("Old Mono")),
            ("font-family", Some("")),
            ("font-family", Some("Iosevka Term")),
            ("font-family", Some("Noto Color Emoji")),
            ("font-family-bold", Some("Iosevka Term Heavy")),
            ("font-feature", Some("-calt, -liga")),
            ("font-feature", Some("ss01")),
            ("custom-shader", Some("/discarded.glsl")),
            ("custom-shader", Some("")),
            ("custom-shader", Some("shaders/glow.glsl")),
            ("custom-shader", Some("?~/trail.glsl")),
            ("custom-shader", Some("?")),
            ("custom-shader", Some("/shaders/glow.glsl")),
        ])?;
        assert_eq!(
            config.font_family.regular,
            [family("Iosevka Term")?, family("Noto Color Emoji")?]
        );
        assert_eq!(config.font_family.bold, [family("Iosevka Term Heavy")?]);
        let feature = |tag: &[u8; 4], value| {
            FontFeatureTag::try_new(*tag)
                .map(|tag| FontFeature { tag, value })
                .map_err(|error| error.to_string())
        };
        assert_eq!(
            config.font_features,
            [
                feature(b"calt", 0)?,
                feature(b"liga", 0)?,
                feature(b"ss01", 1)?
            ]
        );
        assert_eq!(
            config.custom_shaders,
            [
                shader("/config/ghostty/shaders/glow.glsl", false)?,
                shader("/home/user/trail.glsl", true)?,
                shader("/shaders/glow.glsl", false)?,
            ]
        );
        Ok(())
    }

    #[test]
    fn scalar_keys_keep_the_last_value_and_reset_to_ghostty_defaults() -> Result<(), String> {
        let config = applied(&[
            ("font-size", Some("13.5")),
            ("background", Some("#101010")),
            ("background", Some("")),
            ("foreground", Some("dark slate gray")),
            ("cursor-color", Some("cell-foreground")),
            ("cursor-text", Some("#000")),
            ("selection-background", Some("#ffffff")),
            ("selection-background", Some("")),
            ("selection-foreground", Some("cell-background")),
            ("background-opacity", Some("0.85")),
            ("window-padding-x", Some(" 4 , 6 ")),
            ("window-padding-y", Some("8")),
            ("window-padding-balance", Some("equal")),
            ("cursor-style", Some("block_hollow")),
            ("cursor-style-blink", Some("false")),
            ("custom-shader-animation", Some("always")),
            ("custom-shader-fps", Some("off")),
            ("copy-on-select", Some("clipboard")),
            ("clipboard-paste-protection", Some("false")),
            ("click-repeat-interval", Some("250")),
            ("mouse-scroll-multiplier", Some("2")),
            ("mouse-scroll-multiplier", Some("precision: 0.5")),
            ("mouse-shift-capture", Some("always")),
            ("gtk-horizontal-tab-scroll", Some("false")),
            ("tab-inherit-working-directory", Some("false")),
            ("image-storage-limit", Some("0x1000")),
            ("window-padding-color", Some("extend-always")),
        ])?;
        assert_eq!(config.font_size.points(), 13.5);
        assert_eq!(config.background, GhosttyConfig::default().background);
        assert_eq!(config.foreground, RgbColor::from_rgb(47, 79, 79));
        assert_eq!(config.cursor_color, Some(TerminalColor::CellForeground));
        assert_eq!(
            config.cursor_text,
            Some(TerminalColor::Rgb(RgbColor::from_rgb(0, 0, 0)))
        );
        assert_eq!(config.selection_background, None);
        assert_eq!(
            config.selection_foreground,
            Some(TerminalColor::CellBackground)
        );
        assert_eq!(config.background_opacity.value(), 0.85);
        assert_eq!(
            config.window_padding_x,
            WindowPadding {
                start_points: 4,
                end_points: 6
            }
        );
        assert_eq!(
            config.window_padding_y,
            WindowPadding {
                start_points: 8,
                end_points: 8
            }
        );
        assert_eq!(config.window_padding_balance, WindowPaddingBalance::Equal);
        assert_eq!(config.cursor_style, CursorStyle::BlockHollow);
        assert_eq!(config.cursor_style_blink, Some(false));
        assert_eq!(
            config.custom_shader_animation,
            CustomShaderAnimation::Always
        );
        assert_eq!(config.copy_on_select, CopyOnSelect::Clipboard);
        assert!(!config.clipboard_paste_protection);
        assert_eq!(config.click_repeat_interval, Duration::from_millis(250));
        assert_eq!(config.mouse_scroll_multiplier.precision.value(), 0.5);
        assert_eq!(config.mouse_scroll_multiplier.discrete.value(), 2.0);
        assert_eq!(config.mouse_shift_capture, MouseShiftCapture::Always);
        assert!(!config.gtk_horizontal_tab_scroll);
        assert!(!config.tab_inherit_working_directory);
        assert_eq!(config.image_storage_limit.bytes(), 4096);
        assert_eq!(
            config.window_padding_color,
            WindowPaddingColor::ExtendAlways
        );

        let reset = applied(&[
            ("font-size", Some("20")),
            ("font-size", Some("")),
            ("cursor-style-blink", None),
            ("cursor-style-blink", Some("")),
            ("background-opacity", Some("7")),
            ("click-repeat-interval", Some("100")),
            ("click-repeat-interval", Some("0")),
            (
                "mouse-scroll-multiplier",
                Some("discrete:0,precision:20000"),
            ),
        ])?;
        assert_eq!(reset.font_size, FontSizePoints::DEFAULT);
        assert_eq!(reset.cursor_style_blink, None);
        assert_eq!(reset.background_opacity, BackgroundOpacity::OPAQUE);
        assert_eq!(reset.click_repeat_interval, CLICK_REPEAT_INTERVAL_DEFAULT);
        assert_eq!(reset.mouse_scroll_multiplier.discrete.value(), 0.01);
        assert_eq!(reset.mouse_scroll_multiplier.precision.value(), 10_000.0);
        Ok(())
    }

    #[test]
    fn clipboard_write_limits_take_bytes_or_unlimited_and_reset_to_ghostty_default()
    -> Result<(), String> {
        let limit = |value| applied(&[("clipboard-write-limit-bytes", Some(value))]);
        assert_eq!(
            limit("1_024")?.clipboard_write_limit,
            ClipboardWriteLimit::Bytes(1024)
        );
        assert_eq!(
            limit("unlimited")?.clipboard_write_limit.bytes_max(),
            usize::MAX
        );
        assert!(rejects("clipboard-write-limit-bytes", "-1"));
        let reset = applied(&[
            ("clipboard-write-limit-bytes", Some("0")),
            ("clipboard-write-limit-bytes", Some("")),
        ])?;
        assert_eq!(reset.clipboard_write_limit, ClipboardWriteLimit::default());
        Ok(())
    }

    #[test]
    fn palette_entries_accept_prefixed_indices_and_reset_together() -> Result<(), String> {
        let config = applied(&[
            ("palette", Some("0=#AABBCC")),
            ("palette", Some(" 0x0F =  red ")),
            ("palette", Some("0b1=#014589")),
        ])?;
        let mut expected = PaletteOverrides::default();
        expected.set(0, RgbColor::from_rgb(0xaa, 0xbb, 0xcc));
        expected.set(15, RgbColor::from_rgb(255, 0, 0));
        expected.set(1, RgbColor::from_rgb(0x01, 0x45, 0x89));
        assert_eq!(config.palette, expected);
        let cleared = applied(&[("palette", Some("3=#000000")), ("palette", Some(""))])?;
        assert_eq!(cleared.palette, PaletteOverrides::default());
        Ok(())
    }

    #[test]
    fn themes_decode_single_names_and_light_dark_pairs() -> Result<(), String> {
        for (value, light, dark) in [
            ("  Dusk  ", "Dusk", "Dusk"),
            (" light:Dawn,  dark : Dusk ", "Dawn", "Dusk"),
            ("dark:Dusk,light:Dawn", "Dawn", "Dusk"),
            ("light:\"Dawn, Early\",dark:Dusk", "Dawn, Early", "Dusk"),
            ("light:Dawn,dark:Dusk,dark:Night", "Dawn", "Night"),
            ("/themes/abs", "/themes/abs", "/themes/abs"),
        ] {
            assert_eq!(
                applied(&[("theme", Some(value))])?.theme,
                Some(ThemeSelection {
                    light: theme_name(light)?,
                    dark: theme_name(dark)?
                }),
                "{value}"
            );
        }
        for value in [
            "light:Dawn",
            "dark:Dusk",
            "light=Dawn,dark=Dusk",
            "dusk:a,dark:b",
            "light:\"a,dark:b",
        ] {
            assert!(rejects("theme", value), "{value}");
        }
        assert_eq!(
            applied(&[("theme", Some("Dusk")), ("theme", Some(""))])?.theme,
            None
        );
        Ok(())
    }

    #[test]
    fn invalid_values_are_rejected_without_changing_the_setting() {
        for (key, value) in [
            ("font-size", "large"),
            ("font-size", "0"),
            ("font-feature", "calt, cal"),
            ("background", "#12345"),
            ("background-opacity", "NaN"),
            ("palette", "256=#000000"),
            ("palette", "5"),
            ("palette", "5=nosuchcolor"),
            ("window-padding-x", "-1"),
            ("window-padding-x", "1,2,3"),
            ("window-padding-balance", "yes"),
            ("window-padding-balance", "t"),
            ("window-padding-balance", "Equal"),
            ("cursor-style", "Block"),
            ("custom-shader-animation", "focused"),
            ("copy-on-select", "Both"),
            ("click-repeat-interval", "-1"),
            ("click-repeat-interval", "fast"),
            ("mouse-scroll-multiplier", "wheel:3"),
            ("mouse-scroll-multiplier", "precision:x"),
            ("mouse-scroll-multiplier", "NaN"),
            ("mouse-shift-capture", "yes"),
            ("gtk-horizontal-tab-scroll", "no"),
            ("tab-inherit-working-directory", "yes"),
            ("window-padding-color", "extend_always"),
            ("adjust-cursor-height", "%"),
            ("adjust-cursor-height", "inf%"),
            ("adjust-cursor-height", "1.5"),
            ("adjust-cursor-height", "0x10"),
            ("adjust-cursor-height", "2px"),
            ("adjust-cell-width", "3000000000"),
            ("keybind", "ctrl+a=no_such_action"),
            ("font-family", "bad\u{7}font"),
        ] {
            assert!(rejects(key, value), "{key} = {value}");
        }
        let mut config = GhosttyConfig::default();
        assert!(apply(&mut config, "font-feature", Some("calt, cal"), &base()).is_err());
        assert_eq!(config.font_features.len(), 1);
        for key in ["font-size", "window-padding-balance"] {
            assert_eq!(
                apply(&mut config, key, None, &base()),
                Err(EntryError::MissingValue),
                "{key}"
            );
        }
        for value in [None, Some(""), Some("x")] {
            assert_eq!(
                apply(&mut config, "window-decoration", value, &base()),
                Err(EntryError::IgnoredKey)
            );
        }
        assert_eq!(
            apply(&mut config, "Font-Size", Some("12"), &base()),
            Err(EntryError::UnknownKey)
        );
    }

    #[test]
    fn keybind_entries_accumulate_until_an_empty_value_restores_defaults() -> Result<(), String> {
        let config = applied(&[
            ("keybind", Some("ctrl+a=new_tab")),
            ("keybind", Some("")),
            ("keybind", Some("clear")),
            ("keybind", Some("ctrl+t=new_tab")),
        ])?;
        assert_eq!(config.keybinds.len(), 2);
        assert_eq!(
            config.keybinds[0],
            mimux_models::ghostty::config::keybind::KeybindDirective::Clear
        );
        Ok(())
    }
}
