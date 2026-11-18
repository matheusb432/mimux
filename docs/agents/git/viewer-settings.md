# Viewer settings recovery

Read this when changing settings parsing, recovery, or reset.
The application reset operation lives in `crates/gtl-application/src/settings/reset_settings.rs`; the terminal UI presents it, and the git window says the file is invalid and reads the shell again until it is repaired.

Report invalid `config.toml` values; an invalid `projects_page_size` falls back to its domain default.
`GetSettingsRecovery` reads the path, diagnostic, and document revision without requiring valid settings.
`ResetSettings` requires that revision and rejects a changed or already valid document.

Reset backs up the original bytes before atomically replacing the invalid document with defaults.
The adapter preserves symlinks and never overwrites a backup.
Manual repair becomes visible through Retry; reset publishes a shell change.
The [terminal UI](terminal-ui.md) offers the same recovery in its Settings screen.

Verify invalid-document parsing, stale revision rejection, and backup and symlink behavior at their owning boundaries.

The standalone releases' viewer stores `tour_visibility` in `config.toml` as `hide_when_seen` (default), `always_show`, or `always_hide`; the git window ignores it.
