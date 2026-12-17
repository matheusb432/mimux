//! Process-wide rendering settings selected before GTK or the OpenGL loader starts.

use std::{
    ffi::{OsStr, OsString},
    path::Path,
    process::Command,
    sync::OnceLock,
};

use anyhow::Context as _;
use mimux_client::local_server::{gui_settings::find_gui_setting, read_configuration};

const SOFTWARE_VARIABLE: &str = "MIMUX_GUI_SOFTWARE_RENDERING";
const GSK_RENDERER_VARIABLE: &str = "GSK_RENDERER";
/// GTK splits debug flags on these separators (`g_parse_debug_string`).
const FLAG_SEPARATORS: [char; 5] = [':', ';', ',', ' ', '\t'];

const SOFTWARE_OVERRIDES: [(&str, &str); 4] = [
    ("LIBGL_ALWAYS_SOFTWARE", "1"),
    ("__GLX_VENDOR_LIBRARY_NAME", "mesa"),
    (
        "__EGL_VENDOR_LIBRARY_FILENAMES",
        "/usr/share/glvnd/egl_vendor.d/50_mesa.json",
    ),
    ("MIMUX_GUI_FRAME_HANDOFF", "readback"),
];

/// A software window keeps the original driver choices for programs it launches.
static INHERITED: OnceLock<[(&str, Option<OsString>); SOFTWARE_OVERRIDES.len()]> = OnceLock::new();

fn software_rendering(
    configuration: &Path,
    override_value: Option<&OsStr>,
) -> anyhow::Result<bool> {
    if let Some(value) = override_value {
        return match value.to_str() {
            Some("1") => Ok(true),
            Some("0") => Ok(false),
            _ => anyhow::bail!("{SOFTWARE_VARIABLE} takes 1 or 0"),
        };
    }
    let document = read_configuration(configuration)?;
    let Some(setting) = find_gui_setting(&document, configuration, &["software_rendering"])? else {
        return Ok(false);
    };
    setting.item.as_bool().with_context(|| {
        format!(
            "`{}` in `{}` must be true or false",
            setting.key,
            configuration.display()
        )
    })
}

/// Selects Mesa's software OpenGL for the terminal and Cairo for GTK in software mode.
/// By default keep GDK on desktop GL. On NVIDIA, showing DMABUF frames through Vulkan
/// missed most refreshes at 144 Hz, so leave Vulkan available when explicitly requested.
///
/// # Safety
///
/// Call once at startup while the process is single-threaded, before GTK initializes.
pub unsafe fn configure(configuration: &Path, gtk_minor: u32) -> anyhow::Result<()> {
    let software = software_rendering(
        configuration,
        std::env::var_os(SOFTWARE_VARIABLE).as_deref(),
    )?;
    if software {
        INHERITED.get_or_init(|| SOFTWARE_OVERRIDES.map(|(key, _)| (key, std::env::var_os(key))));
    }
    let renderer_chosen =
        std::env::var_os(GSK_RENDERER_VARIABLE).is_some_and(|renderer| !renderer.is_empty());
    let flags = DisableFlags::for_gtk_minor_version(gtk_minor);
    let current = std::env::var_os(flags.variable);
    for (key, value) in rendering_environment(&flags, software, renderer_chosen, current.as_deref())
    {
        // SAFETY: the caller guarantees exclusive access to the process environment.
        unsafe { std::env::set_var(key, value) };
    }
    Ok(())
}

fn rendering_environment(
    flags: &DisableFlags,
    software: bool,
    renderer_chosen: bool,
    current: Option<&OsStr>,
) -> Vec<(&'static str, String)> {
    let mut changes = Vec::new();
    if software {
        changes.extend(SOFTWARE_OVERRIDES.map(|(key, value)| (key, value.to_owned())));
        changes.push((GSK_RENDERER_VARIABLE, "cairo".to_owned()));
    }
    if let Some(current) = current.unwrap_or_default().to_str()
        && let Some(value) = flags.added_to(Some(current), renderer_chosen && !software)
    {
        changes.push((flags.variable, value));
    }
    changes
}

/// A software context uses Mesa's surfaceless display, independent of GDK's display and GPU.
#[must_use]
pub fn uses_software_rendering() -> bool {
    INHERITED.get().is_some()
}

/// Keep the workshop on its window's driver even after a configuration edit.
pub fn configure_workshop(command: &mut Command) {
    command.env(
        SOFTWARE_VARIABLE,
        if uses_software_rendering() { "1" } else { "0" },
    );
}

/// Withhold GTK's settings and undo the window's overrides for programs it starts.
pub fn restore_child_environment(command: &mut Command) {
    for key in [
        "GDK_DEBUG",
        "GDK_DISABLE",
        GSK_RENDERER_VARIABLE,
        SOFTWARE_VARIABLE,
    ] {
        command.env_remove(key);
    }
    if let Some(inherited) = INHERITED.get() {
        for (key, value) in inherited {
            if let Some(value) = value {
                command.env(key, value);
            } else {
                command.env_remove(key);
            }
        }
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
    fn software_rendering_is_opt_in_and_an_environment_override_wins() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        assert!(!software_rendering(&path, None).unwrap());
        assert!(software_rendering(&path, Some("1".as_ref())).unwrap());
        std::fs::write(&path, "[gui]\nsoftware_rendering = true").unwrap();
        assert!(software_rendering(&path, None).unwrap());
        assert!(!software_rendering(&path, Some("0".as_ref())).unwrap());
        assert!(software_rendering(&path, Some("maybe".as_ref())).is_err());
        std::fs::write(&path, "[gui]\nsoftware_rendering = 'yes'").unwrap();
        let error = software_rendering(&path, None).unwrap_err();
        assert!(error.to_string().contains("gui.software_rendering"));
    }

    #[test]
    fn software_rendering_overrides_a_requested_vulkan_renderer_and_dmabuf() {
        let flags = DisableFlags::for_gtk_minor_version(16);
        let changes = rendering_environment(&flags, true, true, None);
        for (name, value) in [
            ("GDK_DISABLE", "gles-api,vulkan"),
            ("GSK_RENDERER", "cairo"),
            ("LIBGL_ALWAYS_SOFTWARE", "1"),
            ("__GLX_VENDOR_LIBRARY_NAME", "mesa"),
            (
                "__EGL_VENDOR_LIBRARY_FILENAMES",
                "/usr/share/glvnd/egl_vendor.d/50_mesa.json",
            ),
            ("MIMUX_GUI_FRAME_HANDOFF", "readback"),
        ] {
            assert!(
                changes
                    .iter()
                    .any(|(key, setting)| *key == name && setting == value),
                "{name}"
            );
        }
        assert_eq!(
            rendering_environment(&flags, false, true, None),
            [("GDK_DISABLE", "gles-api".to_owned())]
        );
    }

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
