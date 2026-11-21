//! GDK settings that GTK reads from the environment once, when it initializes.

use std::env::VarError;

/// Names the renderer GTK draws windows with; a user who sets it keeps GDK's Vulkan.
const GSK_RENDERER_VARIABLE: &str = "GSK_RENDERER";
/// GTK splits debug flags on these separators (`g_parse_debug_string`).
const FLAG_SEPARATORS: [char; 5] = [':', ';', ',', ' ', '\t'];

/// Keeps GDK on desktop OpenGL rather than the OpenGL ES it picks when allowed, as on NVIDIA's and
/// Mesa's drivers. The terminal draws on its render thread in a context of its own that shares
/// nothing with GDK's, so this only chooses the API GTK draws windows with, and OpenGL ES measured
/// no better showing the terminal's frames. Unless `GSK_RENDERER` names a renderer, it also turns
/// GDK's Vulkan off, as Ghostty 1.4.0 does: on NVIDIA's driver, GTK's Vulkan renderer showing the
/// terminal's DMABUF frames missed most refreshes at 144 Hz and spent several times the CPU per
/// frame of its OpenGL renderer. Must run before GTK initializes and before any other thread
/// starts.
pub(crate) fn disable_gles_and_vulkan() {
    let flags = DisableFlags::for_gtk_minor_version(gtk4::minor_version());
    let renderer_chosen =
        std::env::var_os(GSK_RENDERER_VARIABLE).is_some_and(|renderer| !renderer.is_empty());
    let current = match std::env::var(flags.variable) {
        Ok(value) => Some(value),
        Err(VarError::NotPresent) => None,
        Err(VarError::NotUnicode(_)) => return,
    };
    if let Some(value) = flags.added_to(current.as_deref(), renderer_chosen) {
        // SAFETY: `main` calls this first, while no other thread can read the environment.
        unsafe { std::env::set_var(flags.variable, value) };
    }
}

/// The variable and flags that turn GDK's OpenGL ES and Vulkan off.
#[derive(Debug, PartialEq, Eq)]
struct DisableFlags {
    variable: &'static str,
    gles: &'static str,
    vulkan: &'static str,
}

impl DisableFlags {
    /// GTK 4.16 moved the flags from `GDK_DEBUG` to `GDK_DISABLE`.
    const fn for_gtk_minor_version(minor_version: u32) -> Self {
        if minor_version >= 16 {
            Self {
                variable: "GDK_DISABLE",
                gles: "gles-api",
                vulkan: "vulkan",
            }
        } else {
            Self {
                variable: "GDK_DEBUG",
                gles: "gl-disable-gles",
                vulkan: "vulkan-disable",
            }
        }
    }

    /// `current` with the GLES flag and, unless the user chose a renderer, the Vulkan flag
    /// appended; `None` when it already holds them.
    fn added_to(&self, current: Option<&str>, renderer_chosen: bool) -> Option<String> {
        let current = current.map_or_default(str::trim);
        let held: Vec<&str> = current.split(FLAG_SEPARATORS).collect();
        let missing: Vec<&str> = [Some(self.gles), (!renderer_chosen).then_some(self.vulkan)]
            .into_iter()
            .flatten()
            .filter(|flag| !held.contains(flag))
            .collect();
        if missing.is_empty() {
            return None;
        }
        let missing = missing.join(",");
        Some(if current.is_empty() {
            missing
        } else {
            format!("{current},{missing}")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gtk_4_16_moved_the_flags_to_gdk_disable() {
        assert_eq!(
            DisableFlags::for_gtk_minor_version(14),
            DisableFlags {
                variable: "GDK_DEBUG",
                gles: "gl-disable-gles",
                vulkan: "vulkan-disable",
            }
        );
        assert_eq!(
            DisableFlags::for_gtk_minor_version(16),
            DisableFlags {
                variable: "GDK_DISABLE",
                gles: "gles-api",
                vulkan: "vulkan",
            }
        );
    }

    #[test]
    fn the_flags_join_the_users_flags_once() {
        let flags = DisableFlags::for_gtk_minor_version(16);

        assert_eq!(
            flags.added_to(None, false).as_deref(),
            Some("gles-api,vulkan")
        );
        assert_eq!(
            flags.added_to(Some(" "), false).as_deref(),
            Some("gles-api,vulkan")
        );
        assert_eq!(
            flags.added_to(Some("dmabuf"), false).as_deref(),
            Some("dmabuf,gles-api,vulkan")
        );
        assert_eq!(
            flags.added_to(Some("vulkan"), false).as_deref(),
            Some("vulkan,gles-api")
        );
        assert_eq!(flags.added_to(Some("vulkan:gles-api"), false), None);
        assert_eq!(
            flags.added_to(Some("gles-api-later"), false).as_deref(),
            Some("gles-api-later,gles-api,vulkan")
        );
    }

    #[test]
    fn a_renderer_the_user_chose_keeps_vulkan() {
        let flags = DisableFlags::for_gtk_minor_version(16);

        assert_eq!(flags.added_to(None, true).as_deref(), Some("gles-api"));
        assert_eq!(flags.added_to(Some("gles-api"), true), None);
        let before_4_16 = DisableFlags::for_gtk_minor_version(14);
        assert_eq!(
            before_4_16.added_to(Some("opengl"), true).as_deref(),
            Some("opengl,gl-disable-gles")
        );
        assert_eq!(
            before_4_16.added_to(Some("opengl"), false).as_deref(),
            Some("opengl,gl-disable-gles,vulkan-disable")
        );
    }
}
