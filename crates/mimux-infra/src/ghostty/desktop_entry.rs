use std::{fs, io::Write as _, path::Path};

use anyhow::Context as _;

use super::{control, settings::Settings};

const ICON_SVG: &[u8] = include_bytes!("desktop_entry/icon.svg");
const ICON_NAME: &str = "io.github.mimux.Mimux";

/// Registers the port's desktop with the application launcher, replacing a changed entry. The
/// entry's file name matches the window's app id, so the shell shows the logo and can pin the
/// window.
pub fn install(port: u16, settings: &Settings, config: &Path) -> anyhow::Result<()> {
    let (path, entry) = entry(port, settings, config)?;
    write_if_changed(&path, entry.as_bytes())
}

/// Registers the entry only when it is absent. GNOME Shell keeps a mapped window bound to the
/// entry it loaded, and a rewrite while the window is open separates the window from its pinned
/// launcher, so a running desktop defers changes to `install` after its window closes.
pub fn install_if_missing(port: u16, settings: &Settings, config: &Path) -> anyhow::Result<()> {
    let (path, entry) = entry(port, settings, config)?;
    if path.exists() {
        return Ok(());
    }
    write_if_changed(&path, entry.as_bytes())
}

fn entry(
    port: u16,
    settings: &Settings,
    config: &Path,
) -> anyhow::Result<(std::path::PathBuf, String)> {
    let data = dirs::data_dir().context("the user data directory is unavailable")?;
    let icon = data
        .join("icons/hicolor/scalable/apps")
        .join(format!("{ICON_NAME}.svg"));
    write_if_changed(&icon, ICON_SVG)?;
    let class = control::name(port);
    let config = std::path::absolute(config)?;
    let entry = contents(
        settings.executable.as_str(),
        port,
        config
            .to_str()
            .context("the configuration path is not UTF-8")?,
        icon.to_str().context("the icon path is not UTF-8")?,
        &class,
    );
    Ok((
        data.join("applications").join(format!("{class}.desktop")),
        entry,
    ))
}

fn contents(executable: &str, port: u16, config: &str, icon: &str, class: &str) -> String {
    let exec = [
        "env",
        &format!("MIMUX_CONFIG={config}"),
        executable,
        "--port",
        &port.to_string(),
        "ghostty",
        "open",
    ]
    .map(exec_argument)
    .join(" ");
    format!(
        "[Desktop Entry]\nType=Application\nName=Mimux\nComment=Terminal desktop for port {port}\nExec={exec}\nTryExec={}\nIcon={}\nTerminal=false\nStartupNotify=true\nStartupWMClass={class}\nCategories=System;TerminalEmulator;\n",
        string_value(executable),
        string_value(icon),
    )
}

/// Quotes one Exec argument, then escapes it for the entry's string value.
fn exec_argument(argument: &str) -> String {
    let reserved = |character: char| " \t\n\"'\\><~|&;$*?#()`".contains(character);
    let quoted = if argument.contains(reserved) {
        let mut quoted = String::from('"');
        for character in argument.chars() {
            if matches!(character, '"' | '`' | '$' | '\\') {
                quoted.push('\\');
            }
            quoted.push(character);
        }
        quoted.push('"');
        quoted
    } else {
        argument.to_owned()
    };
    string_value(&quoted.replace('%', "%%"))
}

fn string_value(value: &str) -> String {
    value.replace('\\', "\\\\")
}

fn write_if_changed(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
    if fs::read(path).is_ok_and(|existing| existing == contents) {
        return Ok(());
    }
    let directory = path.parent().context("desktop file has no parent")?;
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(path)
        .with_context(|| format!("writing `{}`", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_matches_the_window_class_and_quotes_unsafe_paths() {
        let entry = contents(
            "/opt/my tools/mimux",
            7690,
            "/home/dev/50% \"cfg\"/config.toml",
            "/icons/io.github.mimux.Mimux.svg",
            "io.github.mimux.Ghostty.p7690",
        );
        let lines: Vec<_> = entry.lines().collect();
        assert_eq!(lines[0], "[Desktop Entry]");
        for line in [
            r#"Exec=env "MIMUX_CONFIG=/home/dev/50%% \\"cfg\\"/config.toml" "/opt/my tools/mimux" --port 7690 ghostty open"#,
            "TryExec=/opt/my tools/mimux",
            "Icon=/icons/io.github.mimux.Mimux.svg",
            "StartupWMClass=io.github.mimux.Ghostty.p7690",
            "StartupNotify=true",
        ] {
            assert!(lines.contains(&line), "{line}\n{entry}");
        }
    }

    #[test]
    fn plain_arguments_stay_unquoted_and_backslashes_double_twice() {
        assert_eq!(exec_argument("/usr/bin/mimux"), "/usr/bin/mimux");
        assert_eq!(exec_argument(r"C:\x"), r#""C:\\\\x""#);
    }

    #[test]
    fn writing_creates_directories_and_replaces_changed_contents() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("applications/entry.desktop");
        write_if_changed(&path, b"first")?;
        write_if_changed(&path, b"second")?;
        assert_eq!(fs::read(&path)?, b"second");
        assert_eq!(fs::read_dir(path.parent().context("parent")?)?.count(), 1);
        Ok(())
    }
}
