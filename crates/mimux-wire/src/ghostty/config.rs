//! Decodes the Ghostty configuration subset Mimux's native terminal applies.
//!
//! [`load`] follows Ghostty 1.4.0: default files load in order, `config-file` includes load
//! after every file already queued, the selected theme applies beneath all user settings,
//! and later entries override earlier ones. Keys Mimux does not apply, unknown keys, and invalid
//! values become diagnostics while loading continues. The caller supplies file reads, so loading
//! stays free of filesystem access, and learns every file whose change would change the result.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fmt::{self, Display, Formatter},
    io,
    path::{Path, PathBuf},
};

use mimux_models::ghostty::{
    Theme, ThemeSwatch,
    config::{ColorScheme, FontFamilies, GhosttyConfig},
};

mod color;
mod font_feature;
mod keybind;
mod known_keys;
mod lines;
mod number;
mod path;
mod values;
mod zig_string;

use lines::ConfigEntry;
use path::PathBase;
use values::EntryError;

/// Configuration files one load reads at most before its theme.
pub const CONFIG_FILES_MAX: usize = 64;
/// How many `config-file` levels may nest below a default file.
pub const INCLUDE_DEPTH_MAX: usize = 16;
/// The files Ghostty loads from its configuration directory, in load order.
pub const DEFAULT_FILE_NAMES: [&str; 2] = ["config", "config.ghostty"];
/// The subdirectory of the configuration and resources directories holding themes.
const THEMES_DIRECTORY_NAME: &str = "themes";

/// Where configuration and themes come from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GhosttyConfigSources {
    /// Absolute default files in load order; missing files are skipped.
    pub default_files: Vec<PathBuf>,
    /// Absolute files loaded as Ghostty loads `--config-file` arguments: after the includes the
    /// default files name, and before the files those include. Missing files are skipped.
    pub config_files: Vec<PathBuf>,
    /// Directories searched in order for theme names.
    pub theme_directories: Vec<PathBuf>,
    /// The directory `~/` paths and themes expand to; `None` reports them as invalid.
    pub home_directory: Option<PathBuf>,
    /// Selects between the halves of a `light:…,dark:…` theme.
    pub color_scheme: ColorScheme,
}

impl GhosttyConfigSources {
    /// Ghostty's sources on Linux: the [default files](DEFAULT_FILE_NAMES) of
    /// `config_directory`, normally `$XDG_CONFIG_HOME/ghostty`, and themes from its `themes`
    /// and then from the `themes` of Ghostty's resources directory, when there is one.
    #[must_use]
    pub fn in_config_directory(
        config_directory: &Path,
        resources_directory: Option<&Path>,
        home_directory: Option<PathBuf>,
        color_scheme: ColorScheme,
    ) -> Self {
        Self {
            default_files: DEFAULT_FILE_NAMES
                .iter()
                .map(|name| config_directory.join(name))
                .collect(),
            config_files: Vec::new(),
            theme_directories: std::iter::once(config_directory)
                .chain(resources_directory)
                .map(|directory| directory.join(THEMES_DIRECTORY_NAME))
                .collect(),
            home_directory,
            color_scheme,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GhosttyConfigLoad {
    pub config: GhosttyConfig,
    pub diagnostics: Vec<GhosttyConfigDiagnostic>,
    /// Every configuration and theme file read, in load order.
    pub files: Vec<PathBuf>,
    /// Files looked for but missing, such as an absent default file, optional include, or theme
    /// candidate, whose creation would change the configuration.
    pub absent_files: Vec<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GhosttyConfigDiagnostic {
    /// The line responsible, when one is.
    pub location: Option<GhosttyConfigLocation>,
    pub problem: GhosttyConfigProblem,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GhosttyConfigLocation {
    pub file: PathBuf,
    /// One-based.
    pub line: usize,
}

/// How much a diagnostic matters. A full Ghostty configuration sets many keys Mimux does not
/// apply, which are informational, so they do not drown problems the user should fix.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GhosttyConfigSeverity {
    Info,
    Warning,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GhosttyConfigProblem {
    /// A Ghostty 1.4.0 setting Mimux does not apply.
    IgnoredKey {
        key: String,
    },
    /// A key Ghostty 1.4.0 does not accept either, such as a misspelling.
    UnknownKey {
        key: String,
    },
    MissingValue {
        key: String,
    },
    InvalidValue {
        key: String,
        value: String,
        reason: String,
    },
    LineTooLong,
    /// Theme files cannot set `theme` or `config-file`.
    IgnoredInTheme {
        key: String,
    },
    FileUnreadable {
        file: PathBuf,
        error: String,
    },
    /// Ghostty reports a file included a second time as a cycle and skips it.
    IncludeRepeated {
        file: PathBuf,
    },
    IncludeTooDeep {
        file: PathBuf,
    },
    FileLimit {
        file: PathBuf,
    },
    ThemeNameInvalid {
        name: String,
    },
    ThemeNotFound {
        name: String,
        searched: Vec<PathBuf>,
    },
    ThemeUnreadable {
        file: PathBuf,
        error: String,
    },
}

impl GhosttyConfigProblem {
    #[must_use]
    pub const fn severity(&self) -> GhosttyConfigSeverity {
        match self {
            Self::IgnoredKey { .. } => GhosttyConfigSeverity::Info,
            Self::UnknownKey { .. }
            | Self::MissingValue { .. }
            | Self::InvalidValue { .. }
            | Self::LineTooLong
            | Self::IgnoredInTheme { .. }
            | Self::FileUnreadable { .. }
            | Self::IncludeRepeated { .. }
            | Self::IncludeTooDeep { .. }
            | Self::FileLimit { .. }
            | Self::ThemeNameInvalid { .. }
            | Self::ThemeNotFound { .. }
            | Self::ThemeUnreadable { .. } => GhosttyConfigSeverity::Warning,
        }
    }
}

impl Display for GhosttyConfigDiagnostic {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        if let Some(location) = &self.location {
            write!(formatter, "{}:{}: ", location.file.display(), location.line)?;
        }
        self.problem.fmt(formatter)
    }
}

impl Display for GhosttyConfigProblem {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::IgnoredKey { key } => {
                write!(
                    formatter,
                    "`{key}` is a Ghostty setting Mimux does not apply"
                )
            }
            Self::UnknownKey { key } => {
                write!(formatter, "`{key}` is not a Ghostty 1.4.0 setting")
            }
            Self::MissingValue { key } => write!(formatter, "`{key}` needs a value"),
            Self::InvalidValue { key, value, reason } => {
                write!(formatter, "`{key} = {value}` is invalid: {reason}")
            }
            Self::LineTooLong => formatter.write_str("the line is longer than Ghostty reads"),
            Self::IgnoredInTheme { key } => {
                write!(formatter, "`{key}` has no effect in a theme file")
            }
            Self::FileUnreadable { file, error } => {
                write!(formatter, "cannot read `{}`: {error}", file.display())
            }
            Self::IncludeRepeated { file } => {
                write!(formatter, "`{}` is already loaded", file.display())
            }
            Self::IncludeTooDeep { file } => write!(
                formatter,
                "`{}` nests more than {INCLUDE_DEPTH_MAX} includes deep",
                file.display()
            ),
            Self::FileLimit { file } => write!(
                formatter,
                "`{}` exceeds the limit of {CONFIG_FILES_MAX} configuration files",
                file.display()
            ),
            Self::ThemeNameInvalid { name } => write!(
                formatter,
                "theme `{name}` must be a file name, an absolute path, or a path under `~/`"
            ),
            Self::ThemeNotFound { name, searched } if searched.is_empty() => {
                write!(formatter, "theme `{name}` has no theme directory to search")
            }
            Self::ThemeNotFound { name, searched } => {
                let searched = searched
                    .iter()
                    .map(|path| format!("`{}`", path.display()))
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(formatter, "theme `{name}` is not in {searched}")
            }
            Self::ThemeUnreadable { file, error } => {
                write!(formatter, "cannot read theme `{}`: {error}", file.display())
            }
        }
    }
}

/// Loads configuration through `read_file`, which returns a file's text or an error of kind
/// [`io::ErrorKind::NotFound`] for a missing file. Callers bound the size of what it reads.
pub fn load<F>(sources: &GhosttyConfigSources, read_file: F) -> GhosttyConfigLoad
where
    F: FnMut(&Path) -> io::Result<String>,
{
    let mut loader = Loader {
        sources,
        read_file,
        layers: Vec::new(),
        includes: Vec::new(),
        diagnostics: Vec::new(),
        files: Vec::new(),
        absent_files: Vec::new(),
    };
    for file in &sources.default_files {
        match loader.read(file) {
            Ok(text) => loader.add_user_layer(file.clone(), &text, 0),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => loader.report(
                None,
                GhosttyConfigProblem::FileUnreadable {
                    file: file.clone(),
                    error: error.to_string(),
                },
            ),
        }
    }
    loader
        .includes
        .extend(sources.config_files.iter().map(|file| Include {
            file: file.clone(),
            optional: true,
            depth: 0,
            origin: None,
        }));
    loader.load_includes();
    loader.finish()
}

struct Loader<'a, F> {
    sources: &'a GhosttyConfigSources,
    read_file: F,
    layers: Vec<Layer>,
    includes: Vec<Include>,
    diagnostics: Vec<GhosttyConfigDiagnostic>,
    files: Vec<PathBuf>,
    absent_files: Vec<PathBuf>,
}

struct Layer {
    file: PathBuf,
    entries: Vec<ConfigEntry>,
}

impl Layer {
    fn directory(&self) -> &Path {
        self.file.parent().unwrap_or_else(|| Path::new(""))
    }
}

#[derive(Clone)]
struct Include {
    file: PathBuf,
    optional: bool,
    depth: usize,
    /// `None` for a [configuration file](GhosttyConfigSources::config_files) the caller named.
    origin: Option<GhosttyConfigLocation>,
}

impl<F> Loader<'_, F>
where
    F: FnMut(&Path) -> io::Result<String>,
{
    fn read(&mut self, file: &Path) -> io::Result<String> {
        match (self.read_file)(file) {
            Ok(text) => {
                self.files.push(file.to_owned());
                Ok(text)
            }
            Err(error) => {
                if error.kind() == io::ErrorKind::NotFound {
                    self.absent_files.push(file.to_owned());
                }
                Err(error)
            }
        }
    }

    fn report(&mut self, location: Option<GhosttyConfigLocation>, problem: GhosttyConfigProblem) {
        self.diagnostics
            .push(GhosttyConfigDiagnostic { location, problem });
    }

    fn decode_layer(&mut self, file: PathBuf, text: &str) -> Layer {
        let decoded = lines::decode(text);
        for line in decoded.overlong_lines {
            let location = GhosttyConfigLocation {
                file: file.clone(),
                line,
            };
            self.report(Some(location), GhosttyConfigProblem::LineTooLong);
        }
        Layer {
            file,
            entries: decoded.entries,
        }
    }

    /// Queues the layer's includes as Ghostty's repeatable `config-file` list does: an empty
    /// value drops every include not yet loaded.
    fn add_user_layer(&mut self, file: PathBuf, text: &str, depth: usize) {
        let layer = self.decode_layer(file, text);
        let base = PathBase {
            directory: layer.directory(),
            home: self.sources.home_directory.as_deref(),
        };
        for entry in layer
            .entries
            .iter()
            .filter(|entry| entry.key == "config-file")
        {
            let origin = GhosttyConfigLocation {
                file: layer.file.clone(),
                line: entry.line,
            };
            let Some(value) = entry.value.as_deref() else {
                self.report(
                    Some(origin),
                    GhosttyConfigProblem::MissingValue {
                        key: entry.key.clone(),
                    },
                );
                continue;
            };
            if value.is_empty() {
                self.includes.clear();
                continue;
            }
            let Some(include) = path::decode(value) else {
                continue;
            };
            match path::resolve(include.text, &base) {
                Ok(file) => self.includes.push(Include {
                    file,
                    optional: include.optional,
                    depth: depth + 1,
                    origin: Some(origin),
                }),
                Err(reason) => self.report(
                    Some(origin),
                    GhosttyConfigProblem::InvalidValue {
                        key: entry.key.clone(),
                        value: value.to_owned(),
                        reason,
                    },
                ),
            }
        }
        self.layers.push(layer);
    }

    /// Includes queued while loading append to the list this walks, as in Ghostty.
    fn load_includes(&mut self) {
        let mut loaded = HashSet::new();
        let mut next = 0;
        while let Some(include) = self.includes.get(next).cloned() {
            next += 1;
            let Include {
                file,
                optional,
                depth,
                origin,
            } = include;
            if !loaded.insert(file.clone()) {
                self.report(origin, GhosttyConfigProblem::IncludeRepeated { file });
                continue;
            }
            if depth > INCLUDE_DEPTH_MAX {
                self.report(origin, GhosttyConfigProblem::IncludeTooDeep { file });
                continue;
            }
            if self.files.len() >= CONFIG_FILES_MAX {
                self.report(origin, GhosttyConfigProblem::FileLimit { file });
                return;
            }
            match self.read(&file) {
                Ok(text) => self.add_user_layer(file, &text, depth),
                Err(error) if optional && error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => self.report(
                    origin,
                    GhosttyConfigProblem::FileUnreadable {
                        file,
                        error: error.to_string(),
                    },
                ),
            }
        }
    }

    fn finish(mut self) -> GhosttyConfigLoad {
        let home = self.sources.home_directory.clone();
        let mut config = GhosttyConfig::default();
        let mut diagnostics = std::mem::take(&mut self.diagnostics);
        for layer in &self.layers {
            apply_layer(&mut config, layer, home.as_deref(), &mut diagnostics);
        }
        self.diagnostics = diagnostics;
        if let Some(theme) = config.theme.clone() {
            let name = theme.for_scheme(self.sources.color_scheme);
            if let Some(theme_layer) = self.read_theme(name) {
                config = self.apply_theme_beneath(&theme_layer, home.as_deref());
            }
        }
        inherit_regular_font_family(&mut config);
        GhosttyConfigLoad {
            config,
            diagnostics: self.diagnostics,
            files: self.files,
            absent_files: self.absent_files,
        }
    }

    /// Reads the theme `name`: an absolute path, a `~/` path in the home directory, or a file
    /// name in the theme directories.
    fn read_theme(&mut self, name: &Theme) -> Option<Layer> {
        let name = name.as_ref();
        let in_home = name.strip_prefix("~/").and_then(|rest| {
            let home = self.sources.home_directory.as_deref()?;
            Some(home.join(rest))
        });
        let path = in_home.as_deref().unwrap_or_else(|| Path::new(name));
        if path.is_absolute() {
            return match self.read(path) {
                Ok(text) => Some(self.decode_layer(path.to_owned(), &text)),
                Err(error) => {
                    self.report_theme_unreadable(path.to_owned(), &error);
                    None
                }
            };
        }
        if path.file_name() != Some(OsStr::new(name)) {
            self.report(
                None,
                GhosttyConfigProblem::ThemeNameInvalid {
                    name: name.to_owned(),
                },
            );
            return None;
        }
        let mut searched = Vec::new();
        for directory in &self.sources.theme_directories {
            let candidate = directory.join(name);
            match self.read(&candidate) {
                Ok(text) => return Some(self.decode_layer(candidate, &text)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => searched.push(candidate),
                Err(error) => {
                    self.report_theme_unreadable(candidate, &error);
                    return None;
                }
            }
        }
        self.report(
            None,
            GhosttyConfigProblem::ThemeNotFound {
                name: name.to_owned(),
                searched,
            },
        );
        None
    }

    fn report_theme_unreadable(&mut self, file: PathBuf, error: &io::Error) {
        self.report(
            None,
            GhosttyConfigProblem::ThemeUnreadable {
                file,
                error: error.to_string(),
            },
        );
    }

    /// Replays user settings over the theme, as Ghostty does. Relative theme paths resolve
    /// against the first default file's directory, where Ghostty's replay expands them.
    fn apply_theme_beneath(&mut self, theme_layer: &Layer, home: Option<&Path>) -> GhosttyConfig {
        let mut themed = GhosttyConfig::default();
        let directory = self
            .layers
            .first()
            .map_or_else(|| theme_layer.directory(), Layer::directory);
        let base = PathBase { directory, home };
        let mut diagnostics = std::mem::take(&mut self.diagnostics);
        for entry in &theme_layer.entries {
            let location = || GhosttyConfigLocation {
                file: theme_layer.file.clone(),
                line: entry.line,
            };
            if matches!(entry.key.as_str(), "theme" | "config-file") {
                diagnostics.push(GhosttyConfigDiagnostic {
                    location: Some(location()),
                    problem: GhosttyConfigProblem::IgnoredInTheme {
                        key: entry.key.clone(),
                    },
                });
                continue;
            }
            if let Err(error) =
                values::apply(&mut themed, &entry.key, entry.value.as_deref(), &base)
            {
                diagnostics.push(entry_diagnostic(location(), entry, error));
            }
        }
        self.diagnostics = diagnostics;
        let mut replay_diagnostics = Vec::new();
        for layer in &self.layers {
            apply_layer(&mut themed, layer, home, &mut replay_diagnostics);
        }
        themed
    }
}

fn apply_layer(
    config: &mut GhosttyConfig,
    layer: &Layer,
    home: Option<&Path>,
    diagnostics: &mut Vec<GhosttyConfigDiagnostic>,
) {
    let base = PathBase {
        directory: layer.directory(),
        home,
    };
    for entry in &layer.entries {
        if let Err(error) = values::apply(config, &entry.key, entry.value.as_deref(), &base) {
            let location = GhosttyConfigLocation {
                file: layer.file.clone(),
                line: entry.line,
            };
            diagnostics.push(entry_diagnostic(location, entry, error));
        }
    }
}

fn entry_diagnostic(
    location: GhosttyConfigLocation,
    entry: &ConfigEntry,
    error: EntryError,
) -> GhosttyConfigDiagnostic {
    let key = entry.key.clone();
    let problem = match error {
        EntryError::IgnoredKey => GhosttyConfigProblem::IgnoredKey { key },
        EntryError::UnknownKey => GhosttyConfigProblem::UnknownKey { key },
        EntryError::MissingValue => GhosttyConfigProblem::MissingValue { key },
        EntryError::InvalidValue(reason) => GhosttyConfigProblem::InvalidValue {
            key,
            value: entry.value.clone().unwrap_or_default(),
            reason,
        },
    };
    GhosttyConfigDiagnostic {
        location: Some(location),
        problem,
    }
}

/// The colors a theme file sets for its swatch, with Ghostty's defaults for the background and
/// foreground it leaves unset. Lines a theme cannot apply are skipped.
#[must_use]
pub fn theme_swatch(text: &str) -> ThemeSwatch {
    let mut config = GhosttyConfig::default();
    let base = PathBase {
        directory: Path::new(""),
        home: None,
    };
    for entry in lines::decode(text).entries {
        if matches!(entry.key.as_str(), "theme" | "config-file") {
            continue;
        }
        // A swatch shows what applies; the theme's diagnostics belong to loading it.
        let _ = values::apply(&mut config, &entry.key, entry.value.as_deref(), &base);
    }
    ThemeSwatch {
        background: config.background,
        foreground: config.foreground,
        accents: std::array::from_fn(|position| {
            u8::try_from(position + 1)
                .ok()
                .and_then(|index| config.palette.get(index))
        }),
    }
}

/// Ghostty searches the regular families for styles that name none of their own.
fn inherit_regular_font_family(config: &mut GhosttyConfig) {
    let FontFamilies {
        regular,
        bold,
        italic,
        bold_italic,
    } = &mut config.font_family;
    for styled in [bold, italic, bold_italic] {
        if styled.is_empty() {
            styled.clone_from(regular);
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
