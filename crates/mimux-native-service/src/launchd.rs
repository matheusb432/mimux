use std::path::Path;

pub(super) const LABEL: &str = "com.mimux.server";

pub(super) struct LaunchAgent<'path> {
    pub server: &'path Path,
    pub port: u16,
    pub home: &'path Path,
    pub standard_out: &'path Path,
    pub standard_error: &'path Path,
}

impl LaunchAgent<'_> {
    pub fn render(&self, autostart_enabled: bool) -> String {
        let mut entries = vec![
            key_string("Label", LABEL),
            format!(
                "  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>--port</string>\n    <string>{}</string>\n  </array>",
                escape_xml(&self.server.to_string_lossy()),
                self.port
            ),
            key_bool("RunAtLoad", autostart_enabled),
            key_bool("KeepAlive", false),
            key_string("ProcessType", "Interactive"),
            key_string("StandardOutPath", &self.standard_out.to_string_lossy()),
            key_string("StandardErrorPath", &self.standard_error.to_string_lossy()),
            format!(
                "  <key>EnvironmentVariables</key>\n  <dict>\n  {}\n  {}\n  </dict>",
                key_string("PATH", &search_path(self.home)),
                // tmux and shells otherwise run in the C locale and mangle non-ASCII text.
                key_string("LC_CTYPE", "UTF-8"),
            ),
        ];
        if let Some(directory) = self.server.parent() {
            entries.push(key_string("WorkingDirectory", &directory.to_string_lossy()));
        }
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n<dict>\n{}\n</dict>\n</plist>\n",
            entries.join("\n")
        )
    }
}

// launchd's default PATH misses per-user and package-manager tools.
fn search_path(home: &Path) -> String {
    let home = home.to_string_lossy();
    [
        &format!("{home}/.local/bin"),
        &format!("{home}/.cargo/bin"),
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
        "/Applications/Tailscale.app/Contents/MacOS",
    ]
    .join(":")
}

pub(super) fn reports_running(output: &str) -> bool {
    output.lines().any(|line| line.trim() == "state = running")
}

fn key_string(key: &str, value: &str) -> String {
    format!(
        "  <key>{}</key>\n  <string>{}</string>",
        escape_xml(key),
        escape_xml(value)
    )
}

fn key_bool(key: &str, value: bool) -> String {
    let value = if value { "true" } else { "false" };
    format!("  <key>{}</key>\n  <{value}/>", escape_xml(key))
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn launch_agent_escapes_paths_and_keeps_login_start_explicit() {
        let agent = LaunchAgent {
            server: Path::new("/Applications/Mimux & tools/mimux-server"),
            port: 7681,
            home: Path::new("/Users/mips"),
            standard_out: Path::new("/Users/mips/Library/Logs/Mimux/server.log"),
            standard_error: Path::new("/Users/mips/Library/Logs/Mimux/server.error.log"),
        };

        let disabled = agent.render(false);
        let enabled = agent.render(true);

        assert!(disabled.contains("/Applications/Mimux &amp; tools/mimux-server"));
        assert!(disabled.contains("<key>RunAtLoad</key>\n  <false/>"));
        assert!(enabled.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(enabled.contains("<string>--port</string>\n    <string>7681</string>"));
        assert!(!enabled.contains("tailscale"));
        assert!(enabled.contains(
            "<key>PATH</key>\n  <string>/Users/mips/.local/bin:/Users/mips/.cargo/bin:/opt/homebrew/bin:"
        ));
    }

    #[test]
    fn launchctl_state_requires_the_running_value() {
        assert!(reports_running("state = running\n"));
        assert!(!reports_running("state = exited\nlast exit code = 0\n"));
    }

    #[test]
    fn launch_agent_uses_the_server_directory_as_its_working_directory() {
        let agent = LaunchAgent {
            server: Path::new("/opt/mimux/bin/mimux-server"),
            port: 7681,
            home: Path::new("/Users/mips"),
            standard_out: Path::new("/tmp/out"),
            standard_error: Path::new("/tmp/error"),
        };

        assert!(
            agent
                .render(false)
                .contains("<key>WorkingDirectory</key>\n  <string>/opt/mimux/bin</string>")
        );
    }

    #[test]
    fn launch_agent_label_is_stable() {
        assert_eq!(LABEL, "com.mimux.server");
        assert_eq!(
            PathBuf::from(format!("{LABEL}.plist")),
            PathBuf::from("com.mimux.server.plist")
        );
    }
}
