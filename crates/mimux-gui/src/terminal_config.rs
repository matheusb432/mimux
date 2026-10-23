//! The Ghostty configuration the window's terminals apply, read off the GTK thread at startup and
//! whenever one of its files changes, and the padding it implies at each content scale.

use std::{
    env,
    fs::File,
    io::{self, Read as _},
    num::NonZeroU32,
    path::{Path, PathBuf},
};

use mimux_gui::{
    custom_shaders::{CustomShaderLoad, load_custom_shaders, read_shader_file},
    keybindings::{KeybindingReport, Keybindings},
};
use mimux_models::ghostty::config::{ColorScheme, GhosttyConfig};
use mimux_terminal_engine::{CellPixelSize, Padding};
use mimux_terminal_renderer::{
    font::{
        ContentScale, FontGrid, FontGridConfig, FontGridError, FontSize, FontSizeError, FontStyle,
    },
    shadertoy::CustomShader,
};
use mimux_wire::ghostty::config::{
    GhosttyConfigDiagnostic, GhosttyConfigProblem, GhosttyConfigSeverity, GhosttyConfigSources,
    load,
};

use crate::surface_layout::SurfaceMetrics;

/// The window forces libadwaita's dark style, so `light:…,dark:…` themes use their dark half.
const COLOR_SCHEME: ColorScheme = ColorScheme::Dark;
/// Configuration and theme files larger than this are reported as unreadable.
const CONFIG_FILE_BYTES_MAX: u64 = 1024 * 1024;
/// `PATH` entries searched for Ghostty's executable.
const PATH_ENTRIES_MAX: usize = 256;
/// Ghostty finds its resources beside the terminfo entries it installs under `share`.
const RESOURCES_SENTINELS: [&str; 2] = ["terminfo/g/ghostty", "terminfo/x/xterm-ghostty"];
/// The character whose face names the terminal font in the log.
const FONT_SAMPLE: char = 'M';

#[derive(Debug, thiserror::Error)]
pub(crate) enum MeasureCellError {
    #[error(transparent)]
    Size(#[from] FontSizeError),
    #[error(transparent)]
    Grid(#[from] FontGridError),
    #[error("the configured font's cell is empty")]
    EmptyCell,
}

/// The decoded configuration and the cell measured for it at startup, which the window takes to
/// the GTK thread, where its [`TerminalFont`] measures the cell at each surface's content scale.
///
/// [`TerminalFont`]: crate::terminal_font::TerminalFont
pub(crate) struct TerminalConfig {
    /// Fonts, colors, padding, cursor, and shaders, with Ghostty's defaults for unset keys.
    pub(crate) ghostty: GhosttyConfig,
    /// The configured custom shaders, translated; empty when none is configured or one failed.
    pub(crate) custom_shaders: Vec<CustomShader>,
    /// Ghostty's default bindings with the configured `keybind` entries applied.
    pub(crate) keybindings: Keybindings,
    /// The cell at `initial_scale`, which lays terminals out until the window measures its own.
    initial_cell: CellPixelSize,
    initial_scale: ContentScale,
}

/// A loaded configuration and what loading it found, for the window's log.
pub(crate) struct TerminalConfigLoad {
    pub(crate) config: TerminalConfig,
    files: Vec<PathBuf>,
    /// Files whose creation would change the configuration.
    absent_files: Vec<PathBuf>,
    diagnostics: Vec<GhosttyConfigDiagnostic>,
    keybindings: KeybindingReport,
    font: MeasuredCell,
    shaders: CustomShaderLoad,
}

/// A font grid's cell and the face that renders text in it.
pub(crate) struct MeasuredCell {
    font_size: FontSize,
    pub(crate) cell: CellPixelSize,
    /// The face that renders text, when fontconfig names it.
    family: Option<String>,
}

/// Where a window's Ghostty configuration comes from, so it loads the same way again.
#[derive(Clone, Debug)]
pub(crate) enum ConfigSource {
    /// The user's Ghostty configuration and themes.
    User,
    /// Only this file and its includes, without themes; a missing file leaves Ghostty's defaults.
    File(PathBuf),
}

impl ConfigSource {
    /// Reads the configuration and measures its font's cell at `scale`. It reads files and opens
    /// fonts, so call it off the GTK thread.
    pub(crate) fn load(&self, scale: ContentScale) -> Result<TerminalConfigLoad, MeasureCellError> {
        let sources = match self {
            Self::User => user_sources(),
            Self::File(file) => GhosttyConfigSources {
                default_files: vec![file.clone()],
                color_scheme: COLOR_SCHEME,
                ..GhosttyConfigSources::default()
            },
        };
        load_config(&sources, scale)
    }
}

fn load_config(
    sources: &GhosttyConfigSources,
    scale: ContentScale,
) -> Result<TerminalConfigLoad, MeasureCellError> {
    let loaded = load(sources, read_config_file);
    let grid_config = FontGridConfig::from_ghostty_config(&loaded.config, scale)?;
    let font = MeasuredCell::from_grid(&mut FontGrid::new(&grid_config)?)?;
    let mut shaders = load_custom_shaders(&loaded.config.custom_shaders, read_shader_file);
    let (keybindings, keybinding_report) = Keybindings::from_directives(&loaded.config.keybinds);
    Ok(TerminalConfigLoad {
        config: TerminalConfig {
            ghostty: loaded.config,
            custom_shaders: std::mem::take(&mut shaders.shaders),
            keybindings,
            initial_cell: font.cell,
            initial_scale: scale,
        },
        files: loaded.files,
        absent_files: loaded.absent_files,
        diagnostics: loaded.diagnostics,
        keybindings: keybinding_report,
        font,
        shaders,
    })
}

impl TerminalConfigLoad {
    /// Every file whose change changes the configuration: the files read, the files looked for
    /// but missing, and the custom shaders.
    pub(crate) fn watched_files(&self) -> Vec<PathBuf> {
        let shaders = self
            .config
            .ghostty
            .custom_shaders
            .iter()
            .map(|shader| shader.path.as_ref().to_owned());
        let mut files: Vec<PathBuf> = Vec::new();
        for file in self
            .files
            .iter()
            .chain(&self.absent_files)
            .cloned()
            .chain(shaders)
        {
            if !files.contains(&file) {
                files.push(file);
            }
        }
        files
    }

    /// Writes the files read, every warning, one line each naming the Ghostty settings and
    /// keybinding actions the window does not apply, the measured font, and the custom shaders to
    /// standard error, which is the window's log once it opens.
    pub(crate) fn log(&self) {
        if self.files.is_empty() {
            eprintln!("ghostty configuration: no files found; using Ghostty's defaults");
        }
        for file in &self.files {
            eprintln!("ghostty configuration: read `{}`", file.display());
        }
        for diagnostic in self
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.problem.severity() == GhosttyConfigSeverity::Warning)
        {
            eprintln!("ghostty configuration: warning: {diagnostic}");
        }
        let ignored = ignored_keys(&self.diagnostics);
        if !ignored.is_empty() {
            eprintln!(
                "ghostty configuration: ignoring Ghostty settings mimux-gui does not apply: {}",
                ignored.join(", ")
            );
        }
        self.log_keybindings();
        self.font.log();
        for file in &self.shaders.translated {
            eprintln!(
                "ghostty configuration: translated custom shader `{}`",
                file.display()
            );
        }
        for problem in &self.shaders.problems {
            eprintln!("ghostty configuration: warning: {problem}");
        }
        if !self.shaders.problems.is_empty() {
            eprintln!("ghostty configuration: no custom shader runs because one failed");
        }
    }
}

impl TerminalConfigLoad {
    fn log_keybindings(&self) {
        let report = &self.keybindings;
        if report.invalid_chains > 0 {
            eprintln!(
                "ghostty configuration: warning: {} `keybind = chain=…` entries follow no binding or chain `unbind`, so they do nothing",
                report.invalid_chains
            );
        }
        if !report.unsupported_actions.is_empty() {
            eprintln!(
                "ghostty configuration: ignoring keybindings of actions mimux-gui does not perform: {}",
                report.unsupported_actions.join(", ")
            );
        }
        if report.global_bindings {
            eprintln!(
                "ghostty configuration: `global:` keybindings act only while the window has focus"
            );
        }
    }
}

impl TerminalConfig {
    /// The content scale the startup cell was measured at, the expected scale until a surface
    /// reports its own.
    pub(crate) const fn initial_scale(&self) -> ContentScale {
        self.initial_scale
    }

    /// The metrics at [`Self::initial_scale`] with the cell measured at startup.
    pub(crate) fn initial_metrics(&self) -> SurfaceMetrics {
        self.surface_metrics(self.initial_cell, self.initial_scale)
    }

    /// The metrics of surfaces at `scale` whose font measures `cell` there.
    pub(crate) fn surface_metrics(
        &self,
        cell: CellPixelSize,
        scale: ContentScale,
    ) -> SurfaceMetrics {
        let config = &self.ghostty;
        SurfaceMetrics {
            cell,
            padding: Padding {
                top: scale.padding_pixels(config.window_padding_y.start_points),
                right: scale.padding_pixels(config.window_padding_x.end_points),
                bottom: scale.padding_pixels(config.window_padding_y.end_points),
                left: scale.padding_pixels(config.window_padding_x.start_points),
            },
            padding_balance: config.window_padding_balance,
        }
    }
}

impl MeasuredCell {
    /// The cell of `grid` at its current size.
    pub(crate) fn from_grid(grid: &mut FontGrid) -> Result<Self, MeasureCellError> {
        let metrics = grid.metrics();
        let cell = match (
            NonZeroU32::new(metrics.cell_width),
            NonZeroU32::new(metrics.cell_height),
        ) {
            (Some(width), Some(height)) => CellPixelSize::new(width, height),
            _ => return Err(MeasureCellError::EmptyCell),
        };
        let family = grid
            .font_for_codepoint(u32::from(FONT_SAMPLE), FontStyle::Regular, None)
            .and_then(|font| grid.family(font));
        Ok(Self {
            font_size: grid.size(),
            cell,
            family,
        })
    }

    pub(crate) fn log(&self) {
        eprintln!(
            "terminal font: {} at {} points and {} DPI, a {}x{} pixel cell",
            self.family.as_deref().unwrap_or("an unnamed face"),
            self.font_size.points(),
            self.font_size.vertical_dpi(),
            self.cell.width(),
            self.cell.height(),
        );
    }
}

/// Ghostty's sources for this user: `$XDG_CONFIG_HOME/ghostty` and the themes of the Ghostty
/// installation on `PATH`. Without a home directory only Ghostty's defaults apply.
fn user_sources() -> GhosttyConfigSources {
    let Some(directories) = directories::BaseDirs::new() else {
        eprintln!("ghostty configuration: the home directory is unknown");
        return GhosttyConfigSources {
            color_scheme: COLOR_SCHEME,
            ..GhosttyConfigSources::default()
        };
    };
    GhosttyConfigSources::in_config_directory(
        &directories.config_dir().join("ghostty"),
        ghostty_resources_directory().as_deref(),
        Some(directories.home_dir().to_owned()),
        COLOR_SCHEME,
    )
}

/// Ghostty's resources directory as a release build of it finds it: `GHOSTTY_RESOURCES_DIR`, or
/// the resources beside the installation of the `ghostty` executable on `PATH`.
fn ghostty_resources_directory() -> Option<PathBuf> {
    if let Some(directory) = env::var_os("GHOSTTY_RESOURCES_DIR").filter(|path| !path.is_empty()) {
        return Some(directory.into());
    }
    let executable = env::split_paths(&env::var_os("PATH")?)
        .take(PATH_ENTRIES_MAX)
        .map(|directory| directory.join("ghostty"))
        .find(|candidate| candidate.is_file())?;
    resources_beside(&executable.canonicalize().ok()?)
}

/// The `share/ghostty` of the nearest directory above `executable` whose `share` holds Ghostty's
/// terminfo entries.
fn resources_beside(executable: &Path) -> Option<PathBuf> {
    executable.ancestors().skip(1).find_map(|directory| {
        let share = directory.join("share");
        RESOURCES_SENTINELS
            .iter()
            .any(|sentinel| share.join(sentinel).exists())
            .then(|| share.join("ghostty"))
    })
}

/// The distinct Ghostty keys the window does not apply, in the order they first appear.
fn ignored_keys(diagnostics: &[GhosttyConfigDiagnostic]) -> Vec<&str> {
    let mut keys = Vec::new();
    for diagnostic in diagnostics {
        if let GhosttyConfigProblem::IgnoredKey { key } = &diagnostic.problem
            && !keys.contains(&key.as_str())
        {
            keys.push(key.as_str());
        }
    }
    keys
}

fn read_config_file(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    File::open(path)?
        .take(CONFIG_FILE_BYTES_MAX + 1)
        .read_to_string(&mut text)?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > CONFIG_FILE_BYTES_MAX {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("the file is larger than {CONFIG_FILE_BYTES_MAX} bytes"),
        ));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use mimux_models::ghostty::config::CursorStyle;

    use super::*;

    struct Directories {
        _root: tempfile::TempDir,
        config: PathBuf,
        resources: PathBuf,
    }

    fn directories() -> Directories {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config/ghostty");
        let resources = root.path().join("share/ghostty");
        fs::create_dir_all(config.join("themes")).unwrap();
        fs::create_dir_all(resources.join("themes")).unwrap();
        Directories {
            _root: root,
            config,
            resources,
        }
    }

    fn sources(directories: &Directories) -> GhosttyConfigSources {
        GhosttyConfigSources::in_config_directory(
            &directories.config,
            Some(&directories.resources),
            None,
            COLOR_SCHEME,
        )
    }

    #[test]
    fn the_configuration_loads_from_its_directory_with_resource_themes_and_diagnostics() {
        let directories = directories();
        fs::write(
            directories.config.join("config"),
            "font-size = 14\ntheme = light:Paper,dark:Night\nwindow-padding-x = 3,6\nwindow-height = 40\nwindow-height = 41\n",
        )
        .unwrap();
        fs::write(
            directories.config.join("config.ghostty"),
            "window-padding-balance = true\ncustom-shader = shaders/glow.glsl\nconfig-file = ?local\n",
        )
        .unwrap();
        fs::write(
            directories.resources.join("themes/Night"),
            "cursor-style = bar\n",
        )
        .unwrap();

        let load = load_config(&sources(&directories), ContentScale::UNSCALED).unwrap();

        let config = &load.config.ghostty;
        assert_eq!(config.font_size.points(), 14.0);
        assert_eq!(config.cursor_style, CursorStyle::Bar);
        assert!(config.window_padding_balance);
        assert_eq!(load.files.len(), 3);
        assert_eq!(load.diagnostics.len(), 2);
        assert_eq!(ignored_keys(&load.diagnostics), ["window-height"]);
        // The shader file is missing, so it fails without running; it is still watched.
        let watched = load.watched_files();
        for file in [
            directories.config.join("config"),
            directories.config.join("config.ghostty"),
            directories.config.join("local"),
            directories.config.join("themes/Night"),
            directories.config.join("shaders/glow.glsl"),
            directories.resources.join("themes/Night"),
        ] {
            assert!(watched.contains(&file), "{} is not watched", file.display());
        }
        let metrics = load.config.initial_metrics();
        assert_eq!(
            [
                metrics.padding.left,
                metrics.padding.right,
                metrics.padding.top
            ],
            [4, 8, 2]
        );
        assert!(metrics.padding_balance);
        assert_eq!(load.font.font_size, FontSize::new(14.0, 96, 96).unwrap());
    }

    #[test]
    fn oversized_files_are_unreadable() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config");
        let limit = usize::try_from(CONFIG_FILE_BYTES_MAX).unwrap();
        fs::write(&path, "#".repeat(limit)).unwrap();
        assert_eq!(read_config_file(&path).unwrap().len(), limit);
        fs::write(&path, "#".repeat(limit + 1)).unwrap();
        assert_eq!(
            read_config_file(&path).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        assert_eq!(
            read_config_file(&directory.path().join("missing"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn resources_sit_beside_the_nearest_terminfo_above_the_executable() {
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("opt/ghostty/bin/ghostty");
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        assert_eq!(resources_beside(&executable), None);
        let sentinel = root
            .path()
            .join("opt/ghostty/share/terminfo/x/xterm-ghostty");
        fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        fs::write(&sentinel, "").unwrap();
        assert_eq!(
            resources_beside(&executable),
            Some(root.path().join("opt/ghostty/share/ghostty"))
        );
    }

    #[test]
    fn the_configuration_crosses_to_the_gtk_thread() {
        fn send<T: Send>() {}
        send::<TerminalConfig>();
    }
}
