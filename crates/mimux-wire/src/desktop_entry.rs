//! Freedesktop desktop entries that register Mimux windows with the application launcher.

use std::path::PathBuf;

/// The Mimux logo, installed at [`ICON_PATH`] beneath the user data directory.
pub const ICON_SVG: &[u8] = include_bytes!("desktop_entry/icon.svg");
/// Location of the installed logo relative to the user data directory.
pub const ICON_PATH: &str = "icons/hicolor/scalable/apps/io.github.mimux.Mimux.svg";

/// One launcher entry. GNOME Shell matches a window to the entry whose file name, without the
/// `.desktop` suffix, equals the window's application id, so the shell shows the entry's icon
/// and pins the window as one app.
#[derive(Clone, Copy, Debug)]
pub struct DesktopEntry<'a> {
    pub name: &'a str,
    pub comment: &'a str,
    /// Program and arguments, unquoted.
    pub exec: &'a [&'a str],
    pub try_exec: &'a str,
    pub icon: &'a str,
    /// The window's application id, which also names the entry file.
    pub window_class: &'a str,
    /// Keeps the entry out of application menus while the shell still matches windows to it,
    /// for windows that another program launches.
    pub hidden: bool,
}

impl DesktopEntry<'_> {
    /// Entry location relative to the user data directory.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        PathBuf::from("applications").join(format!("{}.desktop", self.window_class))
    }

    #[must_use]
    pub fn encode(&self) -> String {
        let exec = self
            .exec
            .iter()
            .map(|argument| exec_argument(argument))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "[Desktop Entry]\nType=Application\nName={}\nComment={}\nExec={exec}\nTryExec={}\nIcon={}\nTerminal=false\nStartupNotify=true\nStartupWMClass={}\nCategories=System;TerminalEmulator;\n{}",
            string_value(self.name),
            string_value(self.comment),
            string_value(self.try_exec),
            string_value(self.icon),
            string_value(self.window_class),
            if self.hidden { "NoDisplay=true\n" } else { "" },
        )
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_matches_the_window_class_and_quotes_unsafe_paths() {
        let entry = DesktopEntry {
            name: "Mimux",
            comment: "Terminal desktop for port 7690",
            exec: &[
                "env",
                "MIMUX_CONFIG=/home/dev/50% \"cfg\"/config.toml",
                "/opt/my tools/mimux",
                "--port",
                "7690",
            ],
            try_exec: "/opt/my tools/mimux",
            icon: "/icons/io.github.mimux.Mimux.svg",
            window_class: "io.github.mimux.Ghostty.p7690",
            hidden: false,
        };
        let encoded = entry.encode();
        assert!(!encoded.contains("NoDisplay"));
        assert!(
            DesktopEntry {
                hidden: true,
                ..entry
            }
            .encode()
            .ends_with("NoDisplay=true\n")
        );
        let lines: Vec<_> = encoded.lines().collect();
        assert_eq!(lines[0], "[Desktop Entry]");
        for line in [
            r#"Exec=env "MIMUX_CONFIG=/home/dev/50%% \\"cfg\\"/config.toml" "/opt/my tools/mimux" --port 7690"#,
            "TryExec=/opt/my tools/mimux",
            "Icon=/icons/io.github.mimux.Mimux.svg",
            "StartupWMClass=io.github.mimux.Ghostty.p7690",
            "StartupNotify=true",
        ] {
            assert!(lines.contains(&line), "{line}\n{encoded}");
        }
        assert_eq!(
            entry.path(),
            PathBuf::from("applications/io.github.mimux.Ghostty.p7690.desktop")
        );
    }

    #[test]
    fn plain_arguments_stay_unquoted_and_backslashes_double_twice() {
        assert_eq!(exec_argument("/usr/bin/mimux"), "/usr/bin/mimux");
        assert_eq!(exec_argument(r"C:\x"), r#""C:\\\\x""#);
    }
}
