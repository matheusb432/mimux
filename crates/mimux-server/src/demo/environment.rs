//! The environment of the demo's server, built from scratch: it points every home, data,
//! configuration, state, runtime, and temporary folder into the demo's folder, and takes
//! [`INHERITED_VARIABLES`] from outside.

use std::{
    ffi::{OsStr, OsString},
    path::Path,
};

use super::layout::DemoLayout;

/// Variables the server takes from the environment `demo` runs in: where to find tools, the
/// locale and time zone, and, on Windows, the system's own folders.
#[cfg(unix)]
const INHERITED_VARIABLES: &[&str] = &[
    "PATH",
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TZ",
    "RUST_BACKTRACE",
];
#[cfg(windows)]
const INHERITED_VARIABLES: &[&str] = &[
    "PATH",
    "PATHEXT",
    "TZ",
    "RUST_BACKTRACE",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
];

/// The variables of the demo's server: the inherited ones `inherited` holds, every folder of a
/// user's data, configuration, state, and session in `layout`, and `shell` for its terminals.
pub(super) fn server_environment(
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
    layout: &DemoLayout,
    shell: &Path,
) -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = inherited
        .into_iter()
        .filter(|(name, _)| {
            name.to_str()
                .is_some_and(|name| INHERITED_VARIABLES.contains(&name))
        })
        .collect();
    let search_path = environment
        .iter()
        .find(|(name, _)| name == "PATH")
        .map_or_default(|(_, value)| value.clone());
    environment.retain(|(name, _)| name != "PATH");
    let variable = |name: &str, value: &dyn AsRef<OsStr>| {
        (OsString::from(name), value.as_ref().to_os_string())
    };
    environment.extend([
        variable("PATH", &tools_first(&layout.tool_stand_ins(), &search_path)),
        variable("HOME", &layout.home()),
        variable("XDG_CONFIG_HOME", &layout.config_home()),
        variable("XDG_DATA_HOME", &layout.data_home()),
        variable("XDG_STATE_HOME", &layout.state_home()),
        variable("XDG_CACHE_HOME", &layout.cache_home()),
        variable("XDG_RUNTIME_DIR", &layout.runtime()),
        variable("MIMUX_CONFIG", &layout.config_file()),
        variable("MIMUX_RUNTIME_DIR", &layout.runtime()),
        variable("TMUX_TMPDIR", &layout.runtime()),
        variable("SHELL", &shell),
    ]);
    let absent_bus = format!("unix:path={}", layout.absent_bus().display());
    #[cfg(unix)]
    environment.extend([
        variable("TMPDIR", &layout.temporary()),
        variable("DBUS_SYSTEM_BUS_ADDRESS", &absent_bus),
        variable("DBUS_SESSION_BUS_ADDRESS", &absent_bus),
    ]);
    #[cfg(windows)]
    environment.extend([
        variable("USERPROFILE", &layout.home()),
        variable("APPDATA", &layout.config_home()),
        variable("LOCALAPPDATA", &layout.data_home()),
        variable("TEMP", &layout.temporary()),
        variable("TMP", &layout.temporary()),
    ]);
    #[cfg(windows)]
    let _ = absent_bus;
    environment
}

/// `search_path` with `tools` first.
fn tools_first(tools: &Path, search_path: &OsStr) -> OsString {
    std::env::join_paths(
        std::iter::once(tools.to_path_buf()).chain(std::env::split_paths(search_path)),
    )
    .unwrap_or_else(|_| search_path.to_os_string())
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn value<'a>(environment: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsStr> {
        environment
            .iter()
            .find(|(variable, _)| variable == name)
            .map(|(_, value)| value.as_os_str())
    }

    #[test]
    fn the_server_environment_points_into_the_demo_folder_and_keeps_tools_and_locale() {
        let layout = DemoLayout::new(PathBuf::from("/tmp/mimux-demo-x"));
        let inherited = [
            ("PATH", "/usr/bin:/bin"),
            ("LANG", "C.UTF-8"),
            ("HOME", "/home/user"),
            ("XDG_DATA_HOME", "/home/user/.local/share"),
            ("MIMUX_CONFIG", "/home/user/.config/mimux/config.toml"),
            ("MIMUX_PORT", "7681"),
            ("SSH_AUTH_SOCK", "/run/user/1000/ssh"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
            ("CLAUDE_CONFIG_DIR", "/home/user/.claude"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));

        let environment = server_environment(inherited, &layout, Path::new("/bin/bash"));

        assert_eq!(
            value(&environment, "PATH"),
            Some(OsStr::new("/tmp/mimux-demo-x/bin:/usr/bin:/bin"))
        );
        assert_eq!(value(&environment, "LANG"), Some(OsStr::new("C.UTF-8")));
        for absent in ["MIMUX_PORT", "SSH_AUTH_SOCK", "CLAUDE_CONFIG_DIR"] {
            assert_eq!(value(&environment, absent), None, "{absent}");
        }
        for (name, _) in &environment {
            if ["PATH", "LANG", "SHELL"].iter().any(|kept| name == kept) {
                continue;
            }
            let value = value(&environment, name.to_str().unwrap()).unwrap();
            assert!(
                value.to_str().unwrap().contains("/tmp/mimux-demo-x/"),
                "{name:?} names {value:?}"
            );
        }
        assert_eq!(
            environment.len(),
            environment
                .iter()
                .map(|(name, _)| name)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            "each variable appears once"
        );
    }
}
