use std::{
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_application::ghostty::ports::DesktopSettings;
use mimux_models::ghostty::Appearance;
use mimux_wire::ghostty::SavedSettings;

/// Executable text that can be embedded in a Ghostty configuration command.
#[derive(Clone, Debug)]
pub(super) struct GhosttyExecutable(String);

impl GhosttyExecutable {
    pub(super) fn try_new(value: String) -> anyhow::Result<Self> {
        anyhow::ensure!(
            value.len() <= 4096 && !value.chars().any(char::is_control),
            "executable contains control characters or is too long"
        );
        Ok(Self(value))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

pub struct Settings {
    pub(super) directory: PathBuf,
    pub(super) executable: GhosttyExecutable,
    port: u16,
}

impl Settings {
    pub fn new(config: &Path, port: u16) -> anyhow::Result<Self> {
        let directory = directory(config, port)?;
        fs::create_dir_all(&directory)?;
        let directory = directory.canonicalize()?;
        Ok(Self {
            directory,
            port,
            // Retain the launch path before Linux marks a replaced executable as deleted.
            executable: GhosttyExecutable::try_new(
                std::env::current_exe()?
                    .into_os_string()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Mimux executable path is not UTF-8"))?,
            )?,
        })
    }

    pub(super) fn config_path(&self) -> PathBuf {
        self.directory.join("ghostty.conf")
    }

    /// The renderer's `XDG_CONFIG_HOME`: the imported `ghostty` directory beside links to the
    /// user's other configuration entries.
    pub(super) fn xdg_config_directory(&self) -> PathBuf {
        self.directory.join("xdg")
    }
}

/// Receives the detached companion's output after it confirms startup.
pub fn companion_log_path(config: &Path, port: u16) -> anyhow::Result<PathBuf> {
    Ok(directory(config, port)?.join("companion.log"))
}

/// Starts an empty log, keeping the previous launch's as `<name>.1` so the output of a desktop
/// that crashed survives the relaunch that follows.
pub fn create_log(path: &Path) -> std::io::Result<fs::File> {
    let mut previous = path.as_os_str().to_owned();
    previous.push(".1");
    match fs::rename(path, previous) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    fs::File::create(path)
}

fn directory(config: &Path, port: u16) -> anyhow::Result<PathBuf> {
    Ok(config
        .parent()
        .context("configuration has no parent")?
        .join("ghostty")
        .join(port.to_string()))
}

impl DesktopSettings for Settings {
    fn load(&self) -> anyhow::Result<SavedSettings> {
        match fs::read(self.directory.join("desktop.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("reading saved desktop settings"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(SavedSettings::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn save(&self, settings: &SavedSettings) -> anyhow::Result<()> {
        persist(
            &self.directory.join("desktop.json"),
            &serde_json::to_vec_pretty(settings)?,
        )
    }

    fn shader_file_size(&self, path: &Path) -> anyhow::Result<Option<u64>> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(metadata.is_file().then_some(metadata.len())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write_config(&self, appearance: &Appearance) -> anyhow::Result<()> {
        let exe = self.executable.as_str().replace(char::from(39), "'\\''");
        // Controller tabs start their terminals when first shown, so Ghostty's quit after its
        // last started terminal would end the desktop with unopened tabs; the companion quits it.
        let mut contents = format!(
            "# Managed by mimux ghostty settings; loads after the imported Ghostty configuration.\ncommand = shell:exec '{exe}' --port {port} ghostty settings\ninitial-command =\nclass = {class}\ngtk-single-instance = true\ntitle = Mimux\nlinux-cgroup = never\nconfirm-close-surface = false\nquit-after-last-window-closed = false\nshell-integration = none\nkeybind = ctrl+shift+n=ignore\nkeybind = ctrl+shift+o=ignore\nkeybind = ctrl+shift+e=ignore\n",
            port = self.port,
            class = super::control::name(self.port),
        );
        write_appearance(&mut contents, appearance)?;
        persist(&self.config_path(), contents.as_bytes())
    }
}

/// Repeatable keys start with an empty value so a choice replaces the imported list.
fn write_appearance(contents: &mut String, appearance: &Appearance) -> std::fmt::Result {
    if let Some(font) = &appearance.font {
        writeln!(contents, "font-family =\nfont-family = {font}")?;
    }
    if let Some(size) = &appearance.font_size {
        writeln!(contents, "font-size = {size}")?;
    }
    if let Some(theme) = &appearance.theme {
        writeln!(contents, "theme = {theme}")?;
    }
    if let Some(padding) = &appearance.padding {
        writeln!(
            contents,
            "window-padding-x = {padding}\nwindow-padding-y = {padding}"
        )?;
    }
    if let Some(opacity) = &appearance.opacity {
        writeln!(
            contents,
            "background-opacity = {:.2}",
            f64::from(*opacity.as_ref()) / 100.0
        )?;
    }
    if let Some(stack) = &appearance.shaders {
        writeln!(contents, "custom-shader =")?;
        for path in stack.paths() {
            writeln!(contents, "custom-shader = {}", path.as_ref().display())?;
        }
    }
    if let Some(animate) = appearance.animate {
        writeln!(contents, "custom-shader-animation = {animate}")?;
    }
    Ok(())
}

fn persist(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().context("settings have no parent")?)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

#[must_use]
pub fn shaders() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(path) = std::env::var_os("MIMUX_GHOSTTY_SHADER_DIR") {
        scan(&PathBuf::from(path), 0, &mut paths);
    } else if let Some(directory) = dirs::config_dir() {
        scan(&directory.join("ghostty/shaders"), 0, &mut paths);
    }
    paths.sort();
    paths.dedup();
    paths
}

fn scan(directory: &Path, depth: usize, paths: &mut Vec<PathBuf>) {
    if depth > 3 || paths.len() >= 512 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten().take(512) {
        if paths.len() >= 512 {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            scan(&path, depth + 1, paths);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "glsl")
        {
            paths.push(path);
        }
    }
}

pub async fn font_families() -> Vec<String> {
    let mut command = tokio::process::Command::new("fc-list");
    command.args([":", "family"]).kill_on_drop(true);
    let mut fonts = vec!["monospace".to_owned()];
    if let Ok(Ok(output)) =
        tokio::time::timeout(std::time::Duration::from_secs(3), command.output()).await
        && output.status.success()
    {
        fonts.extend(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.split(',').next())
                .filter(|font| !font.is_empty())
                .take(2048)
                .map(str::to_owned),
        );
    }
    fonts.sort();
    fonts.dedup();
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_validation_keeps_the_buffer_and_rejects_config_control_text() -> anyhow::Result<()>
    {
        let raw = "/mimux's bin/mimux".to_owned();
        let pointer = raw.as_ptr();
        let executable = GhosttyExecutable::try_new(raw)?;
        assert_eq!(executable.as_str().as_ptr(), pointer);
        for raw in ["/mimux\ncommand = injected".to_owned(), "x".repeat(4097)] {
            assert!(GhosttyExecutable::try_new(raw).is_err());
        }
        assert!(GhosttyExecutable::try_new("x".repeat(4096)).is_ok());
        Ok(())
    }

    fn settings(directory: &Path) -> Settings {
        Settings {
            directory: directory.to_owned(),
            executable: GhosttyExecutable::try_new("/mimux's bin/mimux".to_owned()).unwrap(),
            port: 3000,
        }
    }

    fn appearance_lines(appearance: &Appearance) -> anyhow::Result<Vec<String>> {
        let directory = tempfile::tempdir()?;
        let settings = settings(directory.path());
        settings.write_config(&Appearance::default())?;
        let managed_lines = fs::read_to_string(settings.config_path())?.lines().count();
        settings.write_config(appearance)?;
        Ok(fs::read_to_string(settings.config_path())?
            .lines()
            .skip(managed_lines)
            .map(str::to_owned)
            .collect())
    }

    #[test]
    fn config_keeps_managed_keys_and_writes_only_chosen_appearance() -> anyhow::Result<()> {
        use mimux_models::ghostty::{
            FontFamily, FontSize, Opacity, Padding, ShaderPath, ShaderStack, Theme,
        };

        let directory = tempfile::tempdir()?;
        let settings = settings(directory.path());
        settings.write_config(&Appearance::default())?;
        let managed = fs::read_to_string(settings.config_path())?;
        for line in [
            "class = io.github.mimux.Ghostty.p3000",
            "gtk-single-instance = true",
            "initial-command =",
            "quit-after-last-window-closed = false",
        ] {
            assert!(managed.lines().any(|managed| managed == line), "{line}");
        }
        for key in [
            "font-family",
            "font-size",
            "theme",
            "window-padding",
            "custom-shader",
        ] {
            assert!(!managed.contains(key), "{key}");
        }

        let shader = std::path::absolute("glow.glsl")?;
        let trail = std::path::absolute("trail.glsl")?;
        let chosen = Appearance {
            font: Some(FontFamily::try_new("Iosevka".to_owned())?),
            font_size: Some(FontSize::try_new(14)?),
            theme: Some(Theme::try_new("Dracula".to_owned())?),
            padding: Some(Padding::try_new(4)?),
            opacity: Some(Opacity::try_new(85)?),
            shaders: Some(ShaderStack::try_new(vec![
                ShaderPath::try_new(shader.clone())?,
                ShaderPath::try_new(trail.clone())?,
            ])?),
            animate: Some(false),
        };
        assert_eq!(
            appearance_lines(&chosen)?,
            [
                "font-family =".to_owned(),
                "font-family = Iosevka".to_owned(),
                "font-size = 14".to_owned(),
                "theme = Dracula".to_owned(),
                "window-padding-x = 4".to_owned(),
                "window-padding-y = 4".to_owned(),
                "background-opacity = 0.85".to_owned(),
                "custom-shader =".to_owned(),
                format!("custom-shader = {}", shader.display()),
                format!("custom-shader = {}", trail.display()),
                "custom-shader-animation = false".to_owned(),
            ]
        );
        assert_eq!(
            appearance_lines(&Appearance {
                shaders: Some(ShaderStack::default()),
                ..Appearance::default()
            })?,
            ["custom-shader ="]
        );
        Ok(())
    }

    #[test]
    fn new_logs_keep_the_previous_launch() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let log = directory.path().join("companion.log");
        writeln!(create_log(&log)?, "first launch")?;
        writeln!(create_log(&log)?, "second launch")?;
        create_log(&log)?;

        assert_eq!(fs::read_to_string(&log)?, "");
        assert_eq!(
            fs::read_to_string(directory.path().join("companion.log.1"))?,
            "second launch\n"
        );
        Ok(())
    }

    #[test]
    fn saved_settings_round_trip_independently_of_preview_config() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let settings = settings(directory.path());
        assert_eq!(settings.load()?.appearance, Appearance::default());
        let preview = Appearance {
            font_size: Some(mimux_models::ghostty::FontSize::try_new(18)?),
            ..Appearance::default()
        };
        settings.write_config(&preview)?;
        let preview_config = fs::read_to_string(settings.config_path())?;
        assert!(preview_config.contains(
            "command = shell:exec '/mimux'\\''s bin/mimux' --port 3000 ghostty settings"
        ));
        assert!(preview_config.contains("font-size = 18\n"));

        let saved = SavedSettings {
            profile: Some(7),
            ..SavedSettings::default()
        };
        settings.save(&saved)?;
        assert_eq!(settings.load()?.profile, Some(7));
        assert_eq!(settings.load()?.appearance, saved.appearance);
        assert_eq!(fs::read_to_string(settings.config_path())?, preview_config);

        settings.save(&SavedSettings {
            appearance: preview.clone(),
            ..saved
        })?;
        assert_eq!(settings.load()?.appearance, preview);
        Ok(())
    }

    #[test]
    fn failed_persistence_preserves_destination_and_cleans_temporary_file() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let settings = settings(directory.path());
        let destination = directory.path().join("desktop.json");
        fs::create_dir(&destination)?;
        fs::write(destination.join("sentinel"), "preserved")?;

        assert!(settings.save(&SavedSettings::default()).is_err());
        assert_eq!(
            fs::read_to_string(destination.join("sentinel"))?,
            "preserved"
        );
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }
}
