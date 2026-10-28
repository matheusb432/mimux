//! Where this user's Ghostty configuration and themes live, found as Ghostty 1.3.1 finds them on
//! Linux, for the window's configuration and the appearance choices it offers.

use std::{
    env,
    path::{Path, PathBuf},
};

use mimux_models::ghostty::config::ColorScheme;
use mimux_wire::ghostty::config::GhosttyConfigSources;

/// The window forces libadwaita's dark style, so `light:…,dark:…` themes use their dark half.
pub const COLOR_SCHEME: ColorScheme = ColorScheme::Dark;
/// `PATH` entries searched for Ghostty's executable.
const PATH_ENTRIES_MAX: usize = 256;
/// Ghostty finds its resources beside the terminfo entries it installs under `share`.
const RESOURCES_SENTINELS: [&str; 2] = ["terminfo/g/ghostty", "terminfo/x/xterm-ghostty"];

/// Ghostty's sources for this user: `$XDG_CONFIG_HOME/ghostty` and the themes of the Ghostty
/// installation on `PATH`. Without a home directory only Ghostty's defaults apply.
#[must_use]
pub fn user_sources() -> GhosttyConfigSources {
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

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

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
}
