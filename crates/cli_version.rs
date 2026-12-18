//! Compiled into each installed command so its version comes from its own build environment.

use std::sync::LazyLock;

pub(super) static VERSION: LazyLock<String> = LazyLock::new(|| {
    let release = env!("CARGO_PKG_VERSION");
    match option_env!("MIMUX_BUILD_COMMIT").map(str::trim) {
        None | Some("") => release.to_owned(),
        Some(commit) => format!("{release} ({commit})"),
    }
});
