//! The full choice lists an appearance editor offers: every theme of the user's Ghostty `themes`
//! and the Ghostty installation's, with the colors its swatch shows; every monospace font family
//! fontconfig lists; and the shader catalog. Reading them touches files and fontconfig, so
//! [`load_appearance_choices`] reads each on a blocking thread within [`CHOICE_READ_TIMEOUT`].

use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs::File,
    io::Read as _,
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_client::local_server::shader_catalog::{self, ShaderCatalogLoad};
use mimux_models::ghostty::{FontFamily, Theme, ThemeSwatch};
use mimux_terminal_renderer::font::FontDiscovery;
use mimux_wire::ghostty::config::theme_swatch;

use crate::ghostty_sources::user_sources;

/// Bounds each list's reading, so a stuck file system or font configuration fails the list
/// instead of the editor waiting.
const CHOICE_READ_TIMEOUT: Duration = Duration::from_secs(3);
/// Theme files read from each directory at most.
const THEME_FILES_PER_DIRECTORY_MAX: usize = 2048;
/// Theme files larger than this are skipped; Ghostty's own are a few hundred bytes.
const THEME_FILE_BYTES_MAX: u64 = 64 * 1024;
/// Font families listed at most.
const FONT_FAMILIES_MAX: usize = 2048;

/// A theme name the `theme` setting accepts and the colors its swatch shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThemeChoice {
    pub theme: Theme,
    pub swatch: ThemeSwatch,
}

/// What an appearance editor offers, each list or why it was not read.
#[derive(Debug)]
pub struct AppearanceChoices {
    /// Sorted by name, ignoring case.
    pub themes: Result<Vec<ThemeChoice>, ChoiceReadError>,
    /// Sorted by name.
    pub fonts: Result<Vec<FontFamily>, ChoiceReadError>,
    pub shaders: Result<ShaderCatalogLoad, ChoiceReadError>,
}

/// Why a choice list was not read.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ChoiceReadError {
    #[error("it took longer than {} seconds", CHOICE_READ_TIMEOUT.as_secs())]
    TimedOut,
    /// Reading panicked.
    #[error("it stopped unexpectedly")]
    Stopped,
    #[error("{0}")]
    Fonts(String),
}

impl AppearanceChoices {
    /// No list, each for `error`.
    #[must_use]
    pub fn unread(error: &ChoiceReadError) -> Self {
        Self {
            themes: Err(error.clone()),
            fonts: Err(error.clone()),
            shaders: Err(error.clone()),
        }
    }
}

/// Where the shaders an editor offers come from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ShaderFiles {
    /// Ghostty's shader directory.
    Ghostty,
    /// Another directory, such as a scene's invented shaders.
    Directory(PathBuf),
}

/// Reads every list for the user's Ghostty configuration and the shader catalog that the Mimux
/// configuration at `configuration` names over `shaders`, each within [`CHOICE_READ_TIMEOUT`].
pub async fn load_appearance_choices(
    configuration: PathBuf,
    shaders: ShaderFiles,
) -> AppearanceChoices {
    let theme_directories = user_sources().theme_directories;
    let (themes, fonts, shaders) = tokio::join!(
        read_bounded(move || Ok(read_themes(&theme_directories))),
        read_bounded(read_monospace_fonts),
        read_bounded(move || {
            Ok(match shaders {
                ShaderFiles::Ghostty => shader_catalog::load_shader_catalog(&configuration),
                ShaderFiles::Directory(directory) => {
                    shader_catalog::load_shader_catalog_from(&configuration, Some(&directory))
                }
            })
        }),
    );
    AppearanceChoices {
        themes,
        fonts,
        shaders,
    }
}

async fn read_bounded<T: Send + 'static>(
    read: impl FnOnce() -> Result<T, ChoiceReadError> + Send + 'static,
) -> Result<T, ChoiceReadError> {
    let result =
        match tokio::time::timeout(CHOICE_READ_TIMEOUT, tokio::task::spawn_blocking(read)).await {
            Ok(Ok(read)) => read,
            Ok(Err(_)) => Err(ChoiceReadError::Stopped),
            Err(_) => Err(ChoiceReadError::TimedOut),
        };
    if let Err(error) = &result {
        tracing::warn!(%error, "reading an appearance choice list failed");
    }
    result
}

/// The themes in `directories`, where an earlier directory's theme hides a later one of the
/// same name, as Ghostty's theme lookup finds it first. Files that are unreadable, too large, or
/// named as no theme can be are skipped.
fn read_themes(directories: &[PathBuf]) -> Vec<ThemeChoice> {
    let mut themes: BTreeMap<String, ThemeChoice> = BTreeMap::new();
    for directory in directories {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten().take(THEME_FILES_PER_DIRECTORY_MAX) {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if themes.contains_key(&name) {
                continue;
            }
            let Ok(theme) = Theme::try_new(name.clone()) else {
                continue;
            };
            if let Some(text) = read_theme_file(&entry.path()) {
                let swatch = theme_swatch(&text);
                themes.insert(name, ThemeChoice { theme, swatch });
            }
        }
    }
    let mut themes: Vec<ThemeChoice> = themes.into_values().collect();
    themes.sort_by_cached_key(|choice| choice.theme.as_ref().to_lowercase());
    themes
}

fn read_theme_file(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(THEME_FILE_BYTES_MAX + 1)
        .read_to_string(&mut text)
        .ok()?;
    (u64::try_from(text.len()).ok()? <= THEME_FILE_BYTES_MAX).then_some(text)
}

/// The monospace font families fontconfig lists.
fn read_monospace_fonts() -> Result<Vec<FontFamily>, ChoiceReadError> {
    let families = FontDiscovery::new()
        .and_then(|discovery| discovery.monospace_families(FONT_FAMILIES_MAX))
        .map_err(|error| ChoiceReadError::Fonts(error.to_string()))?;
    Ok(families
        .into_iter()
        .filter_map(|family| FontFamily::try_new(family).ok())
        .collect())
}

/// The `choices` whose `name` contains `query`, ignoring case: exact names first, then names
/// starting with it, then the rest, each in list order. An empty query keeps every choice.
pub fn search<'a, T>(choices: &'a [T], query: &str, name: impl Fn(&T) -> &str) -> Vec<&'a T> {
    let query = query.trim().to_lowercase();
    let mut matches: Vec<(Reverse<u8>, usize, &T)> = choices
        .iter()
        .enumerate()
        .filter_map(|(position, choice)| {
            let name = name(choice).to_lowercase();
            let closeness = if name == query {
                2
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) {
                0
            } else {
                return None;
            };
            Some((Reverse(closeness), position, choice))
        })
        .collect();
    matches.sort_by_key(|(closeness, position, _)| (*closeness, *position));
    matches.into_iter().map(|(_, _, choice)| choice).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use mimux_models::rgb_color::RgbColor;

    use super::*;

    fn names(themes: &[ThemeChoice]) -> Vec<&str> {
        themes.iter().map(|choice| choice.theme.as_ref()).collect()
    }

    #[test]
    fn user_themes_hide_installed_ones_and_unusable_files_are_skipped() {
        let root = tempfile::tempdir().unwrap();
        let user = root.path().join("config/ghostty/themes");
        let installed = root.path().join("share/ghostty/themes");
        fs::create_dir_all(&user).unwrap();
        fs::create_dir_all(installed.join("Nested Directory")).unwrap();
        fs::write(user.join("Invented Dusk"), "background = #101820\n").unwrap();
        fs::write(installed.join("Invented Dusk"), "background = #ffffff\n").unwrap();
        fs::write(
            installed.join("aurora field"),
            "foreground = #e0e0e0\npalette = 2=#33aa55\n",
        )
        .unwrap();
        fs::write(installed.join("Bare"), "").unwrap();
        let oversized = "#".repeat(usize::try_from(THEME_FILE_BYTES_MAX).unwrap() + 1);
        fs::write(installed.join("Oversized"), oversized).unwrap();
        fs::write(installed.join("bad\nname"), "").unwrap();

        let themes = read_themes(&[user, installed, root.path().join("absent")]);

        assert_eq!(names(&themes), ["aurora field", "Bare", "Invented Dusk"]);
        assert_eq!(
            themes[2].swatch.background,
            RgbColor::from_rgb(0x10, 0x18, 0x20)
        );
        assert_eq!(
            themes[0].swatch.foreground,
            RgbColor::from_rgb(0xe0, 0xe0, 0xe0)
        );
        assert_eq!(
            themes[0].swatch.accents[1],
            Some(RgbColor::from_rgb(0x33, 0xaa, 0x55))
        );
    }

    #[test]
    fn search_ranks_exact_then_prefix_then_contained_names_ignoring_case() {
        let fonts = [
            "Iosevka Term",
            "Fira Code",
            "Code New Roman",
            "code",
            "Hack",
        ];
        let found = |query: &str| -> Vec<&str> {
            search(&fonts, query, |font| font)
                .into_iter()
                .copied()
                .collect()
        };
        assert_eq!(found("CODE"), ["code", "Code New Roman", "Fira Code"]);
        assert_eq!(found("  "), fonts);
        assert_eq!(found("mono"), Vec::<&str>::new());
    }
}
