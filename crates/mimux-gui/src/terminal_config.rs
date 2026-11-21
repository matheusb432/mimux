//! The Ghostty configuration the window's terminals apply, read off the GTK thread at startup and
//! whenever one of its files changes, and the padding it implies at each content scale. The
//! user's files load first and the appearance choices last; the values those files alone resolve
//! to are what the Appearance panel and the settings picker show as Ghostty's own.

use std::{
    fs::File,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    io::{self, Read as _},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use mimux_gui::{
    custom_shaders::{CustomShaderLoad, TranslatedShaders, load_custom_shaders, read_shader_file},
    ghostty_sources::{COLOR_SCHEME, user_sources},
    keybindings::{KeybindingReport, Keybindings},
    port_directory,
};
use mimux_models::{
    connections::ConfiguredServerPort,
    ghostty::{
        DesktopWindow, InheritedAppearance, Theme,
        config::{GhosttyConfig, ThemeSelection},
    },
};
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

/// Configuration and theme files larger than this are reported as unreadable.
const CONFIG_FILE_BYTES_MAX: u64 = 1024 * 1024;
/// The character whose face names the terminal font in the log.
const FONT_SAMPLE: char = 'M';
/// Inherited shaders the Appearance panel learns at most.
const INHERITED_SHADERS_MAX: usize = 32;

#[derive(Debug, thiserror::Error)]
pub(crate) enum MeasureCellError {
    #[error(transparent)]
    Size(#[from] FontSizeError),
    #[error(transparent)]
    Grid(#[from] FontGridError),
    #[error("the configured font's cell is empty")]
    EmptyCell,
}

/// The decoded configuration and the cell measured for it at startup, which the window hands its
/// terminal's render thread, where a [`TerminalFont`] measures the cell at the surface's content
/// scale.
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
    inputs: ConfigInputs,
    files: Vec<PathBuf>,
    /// Files whose creation would change the configuration.
    absent_files: Vec<PathBuf>,
    diagnostics: Vec<GhosttyConfigDiagnostic>,
    keybindings: KeybindingReport,
    font: MeasuredCell,
    shaders: CustomShaderLoad,
    /// How long translating the custom shaders took.
    shader_translation_duration: Duration,
    earlier: EarlierLoads,
}

/// What loads made that a later load reuses: the shader translations, which the shader workshop
/// shares, and the last measured font cell, kept for a configuration whose font settings did not
/// change. Clones share them.
#[derive(Clone, Debug, Default)]
pub(crate) struct EarlierLoads {
    translations: TranslatedShaders,
    font: Arc<Mutex<Option<(FontGridConfig, MeasuredCell)>>>,
}

impl EarlierLoads {
    /// Reuses `translations`, such as a launch's made ahead.
    pub(crate) fn from_translations(translations: TranslatedShaders) -> Self {
        Self {
            translations,
            font: Arc::default(),
        }
    }

    /// The cell a grid of `config` measures, measured again only when `config` differs from the
    /// last one measured.
    fn measured(&self, config: &FontGridConfig) -> Result<MeasuredCell, MeasureCellError> {
        let mut font = self.font.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((measured_config, cell)) = font.as_ref()
            && measured_config == config
        {
            return Ok(cell.clone());
        }
        let cell = MeasuredCell::from_grid(&mut FontGrid::new(config)?)?;
        *font = Some((config.clone(), cell.clone()));
        Ok(cell)
    }
}

/// A digest of what a load read from each configuration and shader file, and of the files it found
/// missing, so a reload can tell whether its files changed since an earlier load.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ConfigInputs(u64);

/// A font grid's cell and the face that renders text in it.
#[derive(Clone, Debug)]
pub(crate) struct MeasuredCell {
    font_size: FontSize,
    pub(crate) cell: CellPixelSize,
    /// The face that renders text, when fontconfig names it.
    family: Option<String>,
}

/// Where a window's Ghostty configuration comes from, so it loads the same way again.
#[derive(Clone, Debug)]
pub(crate) enum ConfigSource {
    /// The user's Ghostty configuration and themes, then the appearance choices in `appearance`;
    /// a missing file holds no choices.
    User { appearance: PathBuf },
    /// Only this file and its includes, without themes; a missing file leaves Ghostty's defaults.
    File(PathBuf),
}

impl ConfigSource {
    /// The user's configuration with the appearance choices of `window` for `port`, beside
    /// Mimux's `configuration`.
    pub(crate) fn user(
        configuration: &Path,
        port: ConfiguredServerPort,
        window: DesktopWindow,
    ) -> Self {
        Self::User {
            appearance: port_directory::appearance_config_path(configuration, port, window),
        }
    }

    /// Reads the configuration and measures its font's cell at `scale`. It reads files and opens
    /// fonts, so call it off the GTK thread.
    pub(crate) fn load(&self, scale: ContentScale) -> Result<TerminalConfigLoad, MeasureCellError> {
        self.load_reusing(scale, &EarlierLoads::default())
    }

    /// Loads as [`Self::load`] does, reusing what `earlier` loads made: the translations of the
    /// shader contents it reads, and the font cell when the font settings are the same.
    pub(crate) fn load_reusing(
        &self,
        scale: ContentScale,
        earlier: &EarlierLoads,
    ) -> Result<TerminalConfigLoad, MeasureCellError> {
        load_config(&self.sources(), scale, earlier)
    }

    /// Translates the custom shaders the configuration names now on a thread of its own, so a
    /// load that follows takes their translations; that load translates any shader whose contents
    /// changed meanwhile, such as one the window's appearance choices name once rewritten.
    pub(crate) fn prefetch_shaders(&self) -> ShaderPrefetch {
        let sources = self.sources();
        let translating = std::thread::Builder::new()
            .name("mimux-gui-shaders".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let configured = load(&sources, read_config_file).config.custom_shaders;
                PrefetchedShaders {
                    translated: TranslatedShaders::translate(&configured, read_shader_file),
                    duration: Some(started.elapsed()),
                }
            })
            .inspect_err(|error| eprintln!("translating custom shaders ahead failed: {error}"))
            .ok();
        ShaderPrefetch(translating)
    }

    /// The file holding the window's appearance choices, which the appearance editor replaces in
    /// one step.
    pub(crate) fn appearance_file(&self) -> Option<&Path> {
        match self {
            Self::User { appearance } => Some(appearance),
            Self::File(_) => None,
        }
    }

    /// The `mimux-gui shader-workshop` arguments that name this source, which
    /// [`Self::from_workshop_arguments`] reads back.
    pub(crate) fn workshop_arguments(&self) -> Vec<std::ffi::OsString> {
        match self {
            Self::User { appearance } => vec!["--appearance".into(), appearance.into()],
            Self::File(file) => vec!["--config".into(), file.into()],
        }
    }

    /// The source `mimux-gui shader-workshop`'s arguments name: only `file`, or the user's
    /// configuration with the appearance choices in `appearance`; `None` without either.
    pub(crate) fn from_workshop_arguments(
        appearance: Option<PathBuf>,
        file: Option<PathBuf>,
    ) -> Option<Self> {
        match (appearance, file) {
            (_, Some(file)) => Some(Self::File(file)),
            (Some(appearance), None) => Some(Self::User { appearance }),
            (None, None) => None,
        }
    }

    fn sources(&self) -> GhosttyConfigSources {
        match self {
            Self::User { appearance } => with_appearance_choices(user_sources(), appearance),
            Self::File(file) => GhosttyConfigSources {
                default_files: vec![file.clone()],
                color_scheme: COLOR_SCHEME,
                ..GhosttyConfigSources::default()
            },
        }
    }
}

/// Custom shaders translating on a thread of their own, ahead of a load; by default none, so the
/// load translates them itself.
#[derive(Default)]
pub(crate) struct ShaderPrefetch(Option<std::thread::JoinHandle<PrefetchedShaders>>);

/// The custom shaders a [`ShaderPrefetch`] translated, and how long that took.
#[derive(Debug, Default)]
pub(crate) struct PrefetchedShaders {
    pub(crate) translated: TranslatedShaders,
    /// `None` when the thread did not start or panicked.
    pub(crate) duration: Option<Duration>,
}

impl ShaderPrefetch {
    /// Waits for the translations; none when the thread did not start or panicked.
    pub(crate) fn wait(self) -> PrefetchedShaders {
        self.0
            .and_then(|translating| translating.join().ok())
            .unwrap_or_default()
    }
}

fn load_config(
    sources: &GhosttyConfigSources,
    scale: ContentScale,
    earlier: &EarlierLoads,
) -> Result<TerminalConfigLoad, MeasureCellError> {
    let mut inputs = DefaultHasher::new();
    let loaded = load(sources, |path| {
        digested(&mut inputs, path, read_config_file(path))
    });
    let grid_config = FontGridConfig::from_ghostty_config(&loaded.config, scale)?;
    let font = earlier.measured(&grid_config)?;
    let translation_started = Instant::now();
    let mut shaders = load_custom_shaders(
        &loaded.config.custom_shaders,
        |path| digested(&mut inputs, path, read_shader_file(path)),
        &earlier.translations,
    );
    let shader_translation_duration = translation_started.elapsed();
    let (keybindings, keybinding_report) = Keybindings::from_directives(&loaded.config.keybinds);
    Ok(TerminalConfigLoad {
        config: TerminalConfig {
            ghostty: loaded.config,
            custom_shaders: std::mem::take(&mut shaders.shaders),
            keybindings,
            initial_cell: font.cell,
            initial_scale: scale,
        },
        inputs: ConfigInputs(inputs.finish()),
        files: loaded.files,
        absent_files: loaded.absent_files,
        diagnostics: loaded.diagnostics,
        keybindings: keybinding_report,
        font,
        shaders,
        shader_translation_duration,
        earlier: earlier.clone(),
    })
}

/// Adds what reading `path` gave to `inputs` and passes it on.
fn digested<T: AsRef<[u8]>>(
    inputs: &mut DefaultHasher,
    path: &Path,
    read: io::Result<T>,
) -> io::Result<T> {
    path.hash(inputs);
    match &read {
        Ok(contents) => contents.as_ref().hash(inputs),
        Err(error) => error.kind().hash(inputs),
    }
    read
}

impl TerminalConfigLoad {
    pub(crate) const fn inputs(&self) -> ConfigInputs {
        self.inputs
    }

    /// How long translating the custom shaders took.
    pub(crate) const fn shader_translation_duration(&self) -> Duration {
        self.shader_translation_duration
    }

    /// What this load and the loads before it made, which a later load reuses.
    pub(crate) fn earlier(&self) -> EarlierLoads {
        self.earlier.clone()
    }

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

    /// The metrics of surfaces at `scale` whose font measures `cell` there, with no column over
    /// their start edge.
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
            inset_left: 0,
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

/// What the user's Ghostty configuration resolves the appearance values to without the appearance
/// choices, which the Appearance panel and the settings picker show as Ghostty's under each
/// `custom ↺`. It reads files, so call it off the GTK thread.
pub(crate) fn inherited_appearance() -> InheritedAppearance {
    inherited_from(&load(&user_sources(), read_config_file).config)
}

/// The values the panel shows as Ghostty's: the first regular font family, the theme as its
/// setting writes it, the left padding, and the shaders that run, which leaves out an optional
/// one whose file is missing, so it reads whether the files of optional shaders exist.
pub(crate) fn inherited_from(config: &GhosttyConfig) -> InheritedAppearance {
    InheritedAppearance {
        font: config.font_family.regular.first().cloned(),
        font_size_points: rounded(f64::from(config.font_size.points())),
        theme: config.theme.as_ref().and_then(theme_setting),
        padding_points: u16::try_from(config.window_padding_x.start_points).unwrap_or(u16::MAX),
        opacity_percent: rounded(config.background_opacity.value() * 100.0),
        shaders: config
            .custom_shaders
            .iter()
            .filter(|shader| !shader.optional || shader.path.as_ref().is_file())
            .take(INHERITED_SHADERS_MAX)
            .cloned()
            .collect(),
        animate: config.custom_shader_animation,
        shader_fps: config.custom_shader_fps,
    }
}

/// One theme, or a theme for each color scheme as `light:…,dark:…`.
fn theme_setting(selection: &ThemeSelection) -> Option<Theme> {
    if selection.follows_scheme() {
        Theme::try_new(format!("light:{},dark:{}", selection.light, selection.dark)).ok()
    } else {
        Some(selection.dark.clone())
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "font sizes and opacity percentages are small and positive, and `as` saturates"
)]
fn rounded(value: f64) -> u16 {
    value.round() as u16
}

/// Loads the appearance choices as Ghostty loads a `--config-file`: after the user's files and the
/// files they include, so the choices override both, and before files those includes include,
/// which can override the choices.
fn with_appearance_choices(
    mut sources: GhosttyConfigSources,
    appearance: &Path,
) -> GhosttyConfigSources {
    sources.config_files.push(appearance.to_owned());
    sources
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

    use mimux_models::ghostty::{
        self, Appearance, FontFamily, ShaderStack, WindowAppearance,
        config::{CursorStyle, CustomShader, CustomShaderAnimation, WindowPaddingBalance},
    };
    use mimux_wire::ghostty::appearance_config_text;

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

        let load = load_config(
            &sources(&directories),
            ContentScale::UNSCALED,
            &EarlierLoads::default(),
        )
        .unwrap();

        let config = &load.config.ghostty;
        assert_eq!(config.font_size.points(), 14.0);
        assert_eq!(config.cursor_style, CursorStyle::Bar);
        assert_eq!(
            config.window_padding_balance,
            WindowPaddingBalance::TopLimited
        );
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
        assert_eq!(metrics.padding_balance, WindowPaddingBalance::TopLimited);
        assert_eq!(load.font.font_size, FontSize::new(14.0, 96, 96).unwrap());
    }

    #[test]
    fn the_inputs_change_only_with_what_the_files_hold() {
        let directories = directories();
        let sources = sources(&directories);
        let inputs = || {
            load_config(&sources, ContentScale::UNSCALED, &EarlierLoads::default())
                .unwrap()
                .inputs()
        };
        let config = directories.config.join("config");
        let ripple = directories.config.join("ripple.glsl");

        let missing = inputs();
        assert_eq!(inputs(), missing);
        fs::write(&config, "font-size = 13\ncustom-shader = ripple.glsl\n").unwrap();
        let written = inputs();
        assert_ne!(written, missing);
        fs::write(&config, "font-size = 13\ncustom-shader = ripple.glsl\n").unwrap();
        assert_eq!(inputs(), written);
        fs::write(
            &ripple,
            "void mainImage(out vec4 c, in vec2 p) { c = vec4(0.0); }\n",
        )
        .unwrap();
        let shaded = inputs();
        assert_ne!(shaded, written);
        fs::write(
            &ripple,
            "void mainImage(out vec4 c, in vec2 p) { c = vec4(1.0); }\n",
        )
        .unwrap();
        assert_ne!(inputs(), shaded);
    }

    #[test]
    fn the_appearance_choices_load_after_the_user_files_and_a_missing_file_holds_none() {
        let directories = directories();
        fs::write(
            directories.config.join("config"),
            "font-size = 13\nwindow-padding-x = 5\ncustom-shader = shaders/ripple.glsl\n",
        )
        .unwrap();
        let appearance = directories
            .config
            .with_file_name("mimux/gui/7681/appearance-quake.ghostty");
        let sources = with_appearance_choices(sources(&directories), &appearance);

        let unchosen = load(&sources, read_config_file);
        assert_eq!(unchosen.config.font_size.points(), 13.0);
        assert_eq!(unchosen.diagnostics, []);
        assert!(unchosen.absent_files.contains(&appearance));

        fs::create_dir_all(appearance.parent().unwrap()).unwrap();
        let mut choices = Appearance::uniform(WindowAppearance {
            font_size: Some(ghostty::FontSize::try_new(18).unwrap()),
            ..WindowAppearance::default()
        });
        choices.quake.shaders = Some(ShaderStack::default());
        fs::write(
            &appearance,
            appearance_config_text(&choices, DesktopWindow::Quake),
        )
        .unwrap();
        let chosen = load(&sources, read_config_file);
        assert_eq!(chosen.config.font_size.points(), 18.0);
        assert_eq!(chosen.config.custom_shaders, []);
        assert_eq!(chosen.config.window_padding_x.start_points, 5);
        assert_eq!(chosen.files.last(), Some(&appearance));
    }

    #[test]
    fn the_inherited_appearance_is_what_the_user_files_resolve_to() {
        let directories = directories();
        fs::create_dir_all(directories.config.join("shaders")).unwrap();
        fs::write(directories.config.join("shaders/trail.glsl"), "").unwrap();
        fs::write(
            directories.config.join("config"),
            "font-family = Invented Mono\nfont-family = Invented Symbols\nfont-size = 13.6\ntheme = light:Paper,dark:Night\nwindow-padding-x = 5,9\nbackground-opacity = 0.85\ncustom-shader = shaders/ripple.glsl\ncustom-shader = ?/opt/invented/glow.glsl\ncustom-shader = ?shaders/trail.glsl\ncustom-shader-animation = always\n",
        )
        .unwrap();
        let shader = |name: &str, optional: bool| CustomShader {
            path: ghostty::ShaderPath::try_new(directories.config.join("shaders").join(name))
                .unwrap(),
            optional,
        };

        assert_eq!(
            inherited_from(&load(&sources(&directories), read_config_file).config),
            InheritedAppearance {
                font: Some(FontFamily::try_new("Invented Mono".to_owned()).unwrap()),
                font_size_points: 14,
                theme: Some(Theme::try_new("light:Paper,dark:Night".to_owned()).unwrap()),
                padding_points: 5,
                opacity_percent: 85,
                // A missing optional shader does not run; a missing required one fails.
                shaders: vec![shader("ripple.glsl", false), shader("trail.glsl", true)],
                animate: CustomShaderAnimation::Always,
                shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
            }
        );

        fs::write(
            directories.config.join("config"),
            "theme = Night\ncustom-shader-animation = false\n",
        )
        .unwrap();
        let single_theme = inherited_from(&load(&sources(&directories), read_config_file).config);
        assert_eq!(
            single_theme.theme,
            Some(Theme::try_new("Night".to_owned()).unwrap())
        );
        assert_eq!(single_theme.animate, CustomShaderAnimation::Disabled);

        assert_eq!(
            inherited_from(&GhosttyConfig::default()),
            InheritedAppearance {
                font: None,
                font_size_points: 12,
                theme: None,
                padding_points: 2,
                opacity_percent: 100,
                shaders: Vec::new(),
                animate: CustomShaderAnimation::Focused,
                shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
            }
        );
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
    fn the_configuration_crosses_to_the_gtk_thread() {
        fn send<T: Send>() {}
        send::<TerminalConfig>();
    }
}
