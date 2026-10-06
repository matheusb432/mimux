use std::{path::Path, process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_models::ghostty::{FontFamily, InheritedAppearance, Theme};
use num_traits::ToPrimitive as _;

use super::{launch::renderer_command, settings::Settings};

const SHADER_NAMES_MAX: usize = 32;

/// Asks the bundle which appearance its default configuration files resolve to.
pub async fn read(binary: &Path, settings: &Settings) -> anyhow::Result<InheritedAppearance> {
    std::fs::create_dir_all(settings.xdg_config_directory())?;
    let mut command = renderer_command(binary, settings)?;
    command
        .args(["+show-config", "--changes-only=false"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output())
        .await
        .context("Ghostty did not report its configuration within 10 seconds")?
        .context("starting Ghostty to read its configuration")?;
    anyhow::ensure!(
        output.status.success(),
        "Ghostty could not report its configuration ({})",
        output.status
    );
    parse(&String::from_utf8_lossy(&output.stdout))
}

fn parse(output: &str) -> anyhow::Result<InheritedAppearance> {
    let mut font = None;
    let mut font_size_points = None;
    let mut theme = None;
    let mut padding_pixels = None;
    let mut opacity_percent = None;
    let mut shader_names = Vec::new();
    let mut animate = None;
    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "font-family" if font.is_none() && !value.is_empty() => {
                font = FontFamily::try_new(value.to_owned()).ok();
            }
            "font-size" => font_size_points = Some(rounded(value, 1.0)?),
            "theme" if !value.is_empty() => theme = Theme::try_new(value.to_owned()).ok(),
            "window-padding-x" => {
                let first = value.split(',').next().unwrap_or_default().trim();
                padding_pixels = Some(first.parse().context("reading window-padding-x")?);
            }
            "background-opacity" => opacity_percent = Some(rounded(value, 100.0)?),
            "custom-shader" if !value.is_empty() && shader_names.len() < SHADER_NAMES_MAX => {
                let path = Path::new(value.trim_start_matches('?'));
                if let Some(name) = path.file_name() {
                    shader_names.push(name.to_string_lossy().into_owned());
                }
            }
            "custom-shader-animation" => animate = Some(value != "false"),
            _ => {}
        }
    }
    Ok(InheritedAppearance {
        font,
        font_size_points: font_size_points.context("Ghostty reported no font-size")?,
        theme,
        padding_pixels: padding_pixels.context("Ghostty reported no window-padding-x")?,
        opacity_percent: opacity_percent.context("Ghostty reported no background-opacity")?,
        shader_names,
        animate: animate.context("Ghostty reported no custom-shader-animation")?,
    })
}

fn rounded(value: &str, scale: f64) -> anyhow::Result<u16> {
    let number: f64 = value
        .parse()
        .with_context(|| format!("reading Ghostty number `{value}`"))?;
    (number * scale)
        .round()
        .to_u16()
        .with_context(|| format!("Ghostty number `{value}` is out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_configuration_yields_first_font_and_every_stacked_shader() -> anyhow::Result<()> {
        let inherited = parse(
            "font-family = Iosevka Term\nfont-family = Noto Color Emoji\nfont-family-bold = Iosevka Term\nfont-size = 13.5\ntheme = light:Builtin Light,dark:Builtin Dark\nbackground = #101010\nwindow-padding-x = 4,6\nwindow-padding-y = 2\nbackground-opacity = 0.85\ncustom-shader = /shaders/glow.glsl\ncustom-shader = ?/shaders/trail.glsl\ncustom-shader-animation = always\nkeybind = ctrl+a=text:=\n",
        )?;
        assert_eq!(
            inherited,
            InheritedAppearance {
                font: Some(FontFamily::try_new("Iosevka Term".to_owned())?),
                font_size_points: 14,
                theme: Some(Theme::try_new(
                    "light:Builtin Light,dark:Builtin Dark".to_owned()
                )?),
                padding_pixels: 4,
                opacity_percent: 85,
                shader_names: vec!["glow.glsl".to_owned(), "trail.glsl".to_owned()],
                animate: true,
            }
        );
        Ok(())
    }

    #[test]
    fn ghostty_defaults_leave_font_theme_and_shaders_unset() -> anyhow::Result<()> {
        let inherited = parse(
            "font-family = \nfont-size = 12\ntheme = \nwindow-padding-x = 2\nbackground-opacity = 1\ncustom-shader = \ncustom-shader-animation = false\n",
        )?;
        assert_eq!(inherited.font, None);
        assert_eq!(inherited.theme, None);
        assert_eq!(inherited.shader_names, Vec::<String>::new());
        assert_eq!(inherited.opacity_percent, 100);
        assert!(!inherited.animate);
        Ok(())
    }

    #[test]
    fn missing_or_malformed_values_are_rejected() {
        let complete = "font-size = 12\nwindow-padding-x = 2\nbackground-opacity = 1\ncustom-shader-animation = true\n";
        for (key, malformed) in [
            ("font-size", "font-size = large"),
            ("window-padding-x", "window-padding-x = -1"),
            ("background-opacity", "background-opacity = 900"),
        ] {
            let without = complete
                .lines()
                .filter(|line| !line.starts_with(key))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(parse(&without).is_err(), "{key}");
            assert!(parse(&format!("{without}\n{malformed}")).is_err(), "{key}");
        }
        assert!(parse(complete).is_ok());
    }
}
