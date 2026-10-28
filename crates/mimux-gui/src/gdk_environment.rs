//! GDK settings that GTK reads from the environment once, when it initializes.

use std::env::VarError;

/// Keeps GDK from choosing OpenGL ES for its own context, as on NVIDIA drivers, since the
/// terminal's desktop OpenGL context cannot share one (gtk#6589); Ghostty 1.3.1 sets the same.
/// Must run before GTK initializes and before any other thread starts.
pub(crate) fn disable_gles() {
    let disabling = GlesDisabling::for_gtk_minor_version(gtk4::minor_version());
    let current = match std::env::var(disabling.variable) {
        Ok(value) => Some(value),
        Err(VarError::NotPresent) => None,
        Err(VarError::NotUnicode(_)) => return,
    };
    if let Some(value) = disabling.added_to(current.as_deref()) {
        // SAFETY: `main` calls this first, while no other thread can read the environment.
        unsafe { std::env::set_var(disabling.variable, value) };
    }
}

#[derive(Debug, PartialEq, Eq)]
struct GlesDisabling {
    variable: &'static str,
    flag: &'static str,
}

impl GlesDisabling {
    /// GTK 4.16 moved the flag from `GDK_DEBUG` to `GDK_DISABLE`.
    const fn for_gtk_minor_version(minor_version: u32) -> Self {
        if minor_version >= 16 {
            Self {
                variable: "GDK_DISABLE",
                flag: "gles-api",
            }
        } else {
            Self {
                variable: "GDK_DEBUG",
                flag: "gl-disable-gles",
            }
        }
    }

    /// `current` with the flag appended, or `None` when it already holds the flag.
    fn added_to(&self, current: Option<&str>) -> Option<String> {
        // GTK splits debug flags on these separators (`g_parse_debug_string`).
        let separators = [':', ';', ',', ' ', '\t'];
        match current.map(str::trim) {
            None | Some("") => Some(self.flag.to_owned()),
            Some(flags) if flags.split(separators).any(|flag| flag == self.flag) => None,
            Some(flags) => Some(format!("{flags},{}", self.flag)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gtk_4_16_moved_the_flag_to_gdk_disable() {
        assert_eq!(
            GlesDisabling::for_gtk_minor_version(14),
            GlesDisabling {
                variable: "GDK_DEBUG",
                flag: "gl-disable-gles",
            }
        );
        assert_eq!(
            GlesDisabling::for_gtk_minor_version(16),
            GlesDisabling {
                variable: "GDK_DISABLE",
                flag: "gles-api",
            }
        );
    }

    #[test]
    fn the_flag_joins_the_users_flags_once() {
        let disabling = GlesDisabling::for_gtk_minor_version(14);

        assert_eq!(disabling.added_to(None).as_deref(), Some("gl-disable-gles"));
        assert_eq!(
            disabling.added_to(Some(" ")).as_deref(),
            Some("gl-disable-gles")
        );
        assert_eq!(
            disabling.added_to(Some("opengl")).as_deref(),
            Some("opengl,gl-disable-gles")
        );
        assert_eq!(disabling.added_to(Some("opengl:gl-disable-gles")), None);
        assert_eq!(
            disabling.added_to(Some("gl-disable-gles-later")).as_deref(),
            Some("gl-disable-gles-later,gl-disable-gles")
        );
    }
}
