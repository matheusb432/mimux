//! Runtime path + adapter-backend resolution: the explicit-signal-wins rule
//! that keeps debug builds off the real `~/.local/state`. Spec:
//! docs/planning/specs/2026-07-12-canonical-verbs-hermetic-mode-design.md §3.

use std::path::{Path, PathBuf};

/// Storage roots the serve/hook entry points read and write under.
#[derive(Debug, PartialEq, Eq)]
pub struct ResolvedRoots {
    pub state_root: PathBuf,
    pub config_root: PathBuf,
    /// True when the debug-build silent default picked the hermetic *state*
    /// root (the axis that guards real `~/.local/state`) — the serve entry
    /// point prints a one-line stderr notice, nothing else. The config axis
    /// resolves independently and may still honor `XDG_CONFIG_HOME`.
    pub debug_default: bool,
}

/// Resolve state/config roots. Precedence per axis: `--hermetic`, then the
/// explicit `--state-dir` flag (state only), then the XDG env var, then the
/// build-profile silent default (debug: repo-local `.run/dev-state`;
/// release: the real platform dirs). Note the config axis has no flag: with
/// `--state-dir` set and no `XDG_CONFIG_HOME`, a debug build still resolves
/// config hermetically.
pub fn resolve_roots(
    hermetic: bool,
    state_dir_flag: Option<&Path>,
    env: impl Fn(&str) -> Option<String>,
    debug_build: bool,
    cwd: &Path,
    real_state: Option<PathBuf>,
    real_config: Option<PathBuf>,
) -> ResolvedRoots {
    let dev = cwd.join(".run").join("dev-state");
    let xdg = |key: &str| env(key).filter(|v| !v.is_empty()).map(PathBuf::from);

    let dev_state = dev.join("state");
    let dev_config = dev.join("config");
    let selected_state = state_dir_flag
        .map(Path::to_path_buf)
        .or_else(|| xdg("XDG_STATE_HOME"));
    let selected_config = xdg("XDG_CONFIG_HOME");

    let (state_root, config_root, debug_default) =
        match (hermetic, selected_state, selected_config, debug_build) {
            (true, _, _, _) => (dev_state, dev_config, false),
            (false, Some(state), Some(config), _) => (state, config, false),
            (false, Some(state), None, true) => (state, dev_config, false),
            (false, Some(state), None, false) => (state, real_config.unwrap_or(dev_config), false),
            (false, None, Some(config), true) => (dev_state, config, true),
            (false, None, None, true) => (dev_state, dev_config, true),
            (false, None, Some(config), false) => (real_state.unwrap_or(dev_state), config, false),
            (false, None, None, false) => (
                real_state.unwrap_or(dev_state),
                real_config.unwrap_or(dev_config),
                false,
            ),
        };

    ResolvedRoots {
        state_root,
        config_root,
        debug_default,
    }
}

/// Resolve one adapter's backend binary. `None` means the null adapter.
/// `--hermetic` always disables; an explicit flag always enables; otherwise
/// the silent default is null in debug builds and `default_bin` in release.
pub fn resolve_backend(
    explicit: Option<String>,
    hermetic: bool,
    debug_build: bool,
    default_bin: &str,
) -> Option<String> {
    if hermetic {
        return None;
    }
    match explicit {
        Some(bin) => Some(bin),
        None if debug_build => None,
        None => Some(default_bin.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const CWD: &str = "/repo";

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn dev(sub: &str) -> PathBuf {
        PathBuf::from(CWD).join(".run").join("dev-state").join(sub)
    }

    fn roots(
        hermetic: bool,
        flag: Option<&Path>,
        env: impl Fn(&str) -> Option<String>,
        debug: bool,
    ) -> ResolvedRoots {
        resolve_roots(
            hermetic,
            flag,
            env,
            debug,
            Path::new(CWD),
            Some(PathBuf::from("/home/u/.local/state")),
            Some(PathBuf::from("/home/u/.config")),
        )
    }

    #[test]
    fn hermetic_wins_over_everything() {
        let r = roots(true, Some(Path::new("/x")), |_| Some("/y".into()), false);
        assert_eq!(r.state_root, dev("state"));
        assert_eq!(r.config_root, dev("config"));
        assert!(!r.debug_default);
    }

    #[test]
    fn state_dir_flag_beats_env_and_defaults() {
        let r = roots(false, Some(Path::new("/x")), |_| Some("/y".into()), true);
        assert_eq!(r.state_root, PathBuf::from("/x"));
        assert_eq!(r.config_root, PathBuf::from("/y"));
        assert!(!r.debug_default);
    }

    #[test]
    fn xdg_env_beats_build_profile_defaults() {
        let env = |k: &str| (k == "XDG_STATE_HOME").then(|| "/xdg-state".to_string());
        let r = roots(false, None, env, true);
        assert_eq!(r.state_root, PathBuf::from("/xdg-state"));
        // config axis: no XDG_CONFIG_HOME set, debug build -> hermetic config
        assert_eq!(r.config_root, dev("config"));
        assert!(!r.debug_default);
    }

    #[test]
    fn xdg_config_env_beats_build_profile_defaults() {
        let env = |k: &str| (k == "XDG_CONFIG_HOME").then(|| "/xdg-config".to_string());
        let r = roots(false, None, env, true);
        assert_eq!(r.config_root, PathBuf::from("/xdg-config"));
        // state axis: no XDG_STATE_HOME set, debug build -> hermetic state + notice
        assert_eq!(r.state_root, dev("state"));
        assert!(r.debug_default);
    }

    #[test]
    fn state_root_and_debug_notice_share_one_environment_snapshot() {
        let state_reads = Cell::new(0);
        let env = |key: &str| match key {
            "XDG_STATE_HOME" => {
                let read = state_reads.get();
                state_reads.set(read + 1);
                (read == 0).then(|| "/xdg-state".to_owned())
            }
            _ => None,
        };

        let r = roots(false, None, env, true);

        assert_eq!(r.state_root, PathBuf::from("/xdg-state"));
        assert!(!r.debug_default);
    }

    #[test]
    fn empty_xdg_env_counts_as_unset() {
        let r = roots(false, None, |_| Some(String::new()), true);
        assert_eq!(r.state_root, dev("state"));
        assert!(r.debug_default);
    }

    #[test]
    fn silent_debug_default_is_hermetic_with_notice() {
        let r = roots(false, None, no_env, true);
        assert_eq!(r.state_root, dev("state"));
        assert_eq!(r.config_root, dev("config"));
        assert!(r.debug_default);
    }

    #[test]
    fn silent_release_default_is_the_real_dirs() {
        let r = roots(false, None, no_env, false);
        assert_eq!(r.state_root, PathBuf::from("/home/u/.local/state"));
        assert_eq!(r.config_root, PathBuf::from("/home/u/.config"));
        assert!(!r.debug_default);
    }

    #[test]
    fn release_xdg_state_uses_real_config() {
        let env = |key: &str| (key == "XDG_STATE_HOME").then(|| "/xdg-state".to_owned());
        let r = roots(false, None, env, false);
        assert_eq!(r.state_root, PathBuf::from("/xdg-state"));
        assert_eq!(r.config_root, PathBuf::from("/home/u/.config"));
        assert!(!r.debug_default);
    }

    #[test]
    fn release_xdg_config_uses_real_state() {
        let env = |key: &str| (key == "XDG_CONFIG_HOME").then(|| "/xdg-config".to_owned());
        let r = roots(false, None, env, false);
        assert_eq!(r.state_root, PathBuf::from("/home/u/.local/state"));
        assert_eq!(r.config_root, PathBuf::from("/xdg-config"));
        assert!(!r.debug_default);
    }

    #[test]
    fn release_without_platform_dirs_falls_back_to_dev_roots() {
        let r = resolve_roots(false, None, no_env, false, Path::new(CWD), None, None);
        assert_eq!(r.state_root, dev("state"));
        assert_eq!(r.config_root, dev("config"));
        assert!(!r.debug_default);
    }

    #[test]
    fn backend_hermetic_always_null() {
        assert_eq!(
            resolve_backend(Some("z".into()), true, false, "zellij"),
            None
        );
    }

    #[test]
    fn backend_explicit_wins_even_in_debug() {
        assert_eq!(
            resolve_backend(Some("/stub".into()), false, true, "zellij"),
            Some("/stub".into())
        );
    }

    #[test]
    fn backend_silent_debug_is_null_release_is_default() {
        assert_eq!(resolve_backend(None, false, true, "zellij"), None);
        assert_eq!(
            resolve_backend(None, false, false, "zellij"),
            Some("zellij".into())
        );
    }
}
