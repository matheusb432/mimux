//! Every key Ghostty 1.4.0 accepts, so the decoder can tell a Ghostty setting Mimux does not
//! apply from a key Ghostty itself rejects.

/// The fields of Ghostty 1.4.0's `src/config/Config.zig`, in its order.
#[rustfmt::skip]
const GHOSTTY_KEYS: &[&str] = &[
    "language", "font-family", "font-family-bold", "font-family-italic", "font-family-bold-italic",
    "font-style", "font-style-bold", "font-style-italic", "font-style-bold-italic",
    "font-synthetic-style", "font-feature", "font-size", "font-variation", "font-variation-bold",
    "font-variation-italic", "font-variation-bold-italic", "font-codepoint-map",
    "clipboard-codepoint-map", "font-thicken", "font-thicken-strength", "font-shaping-break",
    "alpha-blending", "adjust-cell-width", "adjust-cell-height", "adjust-font-baseline",
    "adjust-underline-position", "adjust-underline-thickness", "adjust-strikethrough-position",
    "adjust-strikethrough-thickness", "adjust-overline-position", "adjust-overline-thickness",
    "adjust-cursor-thickness", "adjust-cursor-height", "adjust-box-thickness", "adjust-icon-height",
    "grapheme-width-method", "freetype-load-flags", "theme", "background", "foreground",
    "background-image", "background-image-opacity", "background-image-position",
    "background-image-fit", "background-image-repeat", "selection-foreground",
    "selection-background", "selection-clear-on-typing", "selection-clear-on-copy",
    "selection-word-chars", "minimum-contrast", "palette", "palette-generate", "palette-harmonious",
    "cursor-color", "cursor-opacity", "cursor-style", "cursor-style-blink", "cursor-text",
    "cursor-click-to-move", "mouse-hide-while-typing", "scroll-to-bottom", "mouse-shift-capture",
    "mouse-reporting", "mouse-scroll-multiplier", "background-opacity", "background-opacity-cells",
    "background-blur", "unfocused-split-opacity", "unfocused-split-fill", "split-divider-color",
    "split-preserve-zoom", "search-foreground", "search-background", "search-selected-foreground",
    "search-selected-background", "command", "initial-command", "notify-on-command-finish",
    "notify-on-command-finish-action", "notify-on-command-finish-after", "env", "input",
    "wait-after-command", "abnormal-command-exit-runtime", "scrollback-limit-bytes",
    "scrollback-limit-lines", "scrollback-compression", "scrollbar", "link", "link-url",
    "link-osc8", "link-previews", "maximize", "fullscreen", "title", "class", "x11-instance-name",
    "working-directory", "keybind", "key-remap", "window-padding-x", "window-padding-y",
    "window-padding-balance", "window-padding-color", "window-vsync",
    "window-inherit-working-directory", "tab-inherit-working-directory",
    "split-inherit-working-directory", "window-inherit-font-size", "window-decoration",
    "window-title-font-family", "window-subtitle", "window-theme", "window-colorspace",
    "window-height", "window-width", "window-position-x", "window-position-y", "window-save-state",
    "window-step-resize", "window-new-tab-position", "window-show-tab-bar",
    "window-titlebar-background", "window-titlebar-foreground", "drag-handle", "resize-overlay",
    "resize-overlay-position", "resize-overlay-duration", "focus-follows-mouse", "clipboard-read",
    "clipboard-write", "clipboard-write-limit-bytes", "clipboard-trim-trailing-spaces",
    "clipboard-paste-protection", "clipboard-paste-bracketed-safe", "title-report",
    "image-storage-limit", "copy-on-select", "right-click-action", "middle-click-action",
    "click-repeat-interval", "config-file", "config-default-files", "confirm-close-surface",
    "quit-after-last-window-closed", "quit-after-last-window-closed-delay", "initial-window",
    "undo-timeout", "quick-terminal-position", "quick-terminal-size", "gtk-quick-terminal-layer",
    "gtk-quick-terminal-namespace", "quick-terminal-screen", "quick-terminal-animation-duration",
    "quick-terminal-autohide", "quick-terminal-space-behavior",
    "quick-terminal-keyboard-interactivity", "shell-integration", "shell-integration-features",
    "command-palette-entry", "osc-color-report-format", "vt-kam-allowed",
    "vt-window-resize-allowed", "vt-xt-checksum-report", "vt-xt-checksum-extension",
    "custom-shader", "custom-shader-animation", "bell-features", "bell-audio-path",
    "bell-audio-volume", "app-notifications", "macos-non-native-fullscreen", "macos-window-buttons",
    "macos-titlebar-style", "macos-titlebar-proxy-icon", "macos-dock-drop-behavior",
    "macos-option-as-alt", "macos-window-shadow", "macos-hidden", "macos-auto-secure-input",
    "macos-secure-input-indication", "macos-applescript", "macos-icon", "macos-custom-icon",
    "macos-icon-frame", "macos-icon-ghost-color", "macos-icon-screen-color", "macos-shortcuts",
    "linux-cgroup", "linux-cgroup-memory-limit", "linux-cgroup-processes-limit",
    "linux-cgroup-hard-fail", "gtk-opengl-debug", "gtk-single-instance", "gtk-titlebar",
    "gtk-tabs-location", "gtk-tabs-inverted", "gtk-titlebar-hide-when-maximized",
    "gtk-toolbar-style", "gtk-titlebar-style", "gtk-wide-tabs", "gtk-horizontal-tab-scroll",
    "gtk-custom-css", "desktop-notifications", "progress-style", "bold-color", "faint-opacity",
    "term", "enquiry-response", "async-backend", "auto-update", "auto-update-channel",
];

/// Older names Ghostty 1.4.0 still accepts through its `compatibility` table.
const GHOSTTY_RENAMED_KEYS: &[&str] = &[
    "background-blur-radius",
    "adw-toolbar-style",
    "cursor-invert-fg-bg",
    "selection-invert-fg-bg",
    "bold-is-bright",
    "scrollback-limit",
];

/// Whether Ghostty 1.4.0 accepts `key`; keys are case-sensitive, as in Ghostty.
pub(super) fn is_ghostty_key(key: &str) -> bool {
    GHOSTTY_KEYS.contains(&key) || GHOSTTY_RENAMED_KEYS.contains(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghostty_keys_include_settings_mimux_ignores_and_renamed_ones() {
        for key in [
            "window-height",
            "gtk-titlebar",
            "macos-option-as-alt",
            "selection-word-chars",
            "background-blur-radius",
            "font-size",
            "scrollback-limit-bytes",
            "scrollback-limit",
            "middle-click-action",
            "gtk-horizontal-tab-scroll",
        ] {
            assert!(is_ghostty_key(key), "{key}");
        }
        for key in ["Font-Size", "window-heigth", "", "font_size"] {
            assert!(!is_ghostty_key(key), "{key}");
        }
    }

    #[test]
    fn every_key_mimux_applies_is_a_ghostty_key() {
        for key in super::super::values::SUPPORTED_KEYS {
            let mimux_only = super::super::values::MIMUX_ONLY_KEYS.contains(key);
            assert_eq!(is_ghostty_key(key), !mimux_only, "{key}");
        }
    }
}
