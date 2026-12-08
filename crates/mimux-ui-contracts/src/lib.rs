//! Browser identifiers shared by the client and performance workloads.

/// A stable browser test identifier and its CSS selector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TestId {
    value: &'static str,
    selector: &'static str,
}

impl TestId {
    /// Creates a test identifier from its value and generated selector.
    #[must_use]
    pub const fn new(value: &'static str, selector: &'static str) -> Self {
        Self { value, selector }
    }

    /// Returns the value used in a `data-testid` attribute.
    #[must_use]
    pub const fn value(self) -> &'static str {
        self.value
    }

    /// Returns the selector for the matching `data-testid` attribute.
    #[must_use]
    pub const fn selector(self) -> &'static str {
        self.selector
    }
}

impl From<TestId> for String {
    fn from(test_id: TestId) -> Self {
        test_id.selector.to_owned()
    }
}

macro_rules! define_test_id {
    ($name:ident, $value:literal) => {
        pub const $name: $crate::TestId =
            $crate::TestId::new($value, concat!("[data-testid=\"", $value, "\"]"));
    };
}

/// Stable `data-testid` values rendered by the client.
pub mod test_ids {
    define_test_id!(APPLICATION_ROOT, "application-root");
    define_test_id!(APP_BAR, "app-bar");
    define_test_id!(APP_BAR_NAVIGATION, "app-bar-navigation");
    define_test_id!(APP_BAR_TITLE, "app-bar-title");
    define_test_id!(APP_FRAME, "app-frame");
    define_test_id!(BOTTOM_SHELF, "bottom-shelf");
    define_test_id!(BOTTOM_SHELF_DRAG_SURFACE, "bottom-shelf-drag-surface");
    define_test_id!(TERMINAL_TAB_BUTTON, "terminal-tab-button");
    define_test_id!(FILES_TAB_BUTTON, "files-tab-button");
    define_test_id!(SESSION_BUTTON, "session-button");
    define_test_id!(SETTINGS_CARD, "settings-card");
    define_test_id!(SETTINGS_ROW, "settings-row");
    define_test_id!(SYSTEM_SETTINGS_ROW, "system-settings-row");
    define_test_id!(PUSH_DEVICE_TOGGLE, "push-device-toggle");
    define_test_id!(TERMINAL_SETTINGS_ROW, "terminal-settings-row");
    define_test_id!(TERMINAL_SHARED_ACTIONS_ROW, "terminal-shared-actions-row");
    define_test_id!(PROJECTS_SETTINGS_ROW, "projects-settings-row");
    define_test_id!(PROJECT_FOLDER_PICKER, "project-folder-picker");
    define_test_id!(PROJECT_CUSTOM_COLOR_INPUT, "project-custom-color-input");
    define_test_id!(PROJECT_CREATE_TRIGGER, "project-create-trigger");
    define_test_id!(PROJECT_SEARCH_BUTTON, "project-search-button");
    define_test_id!(PROJECT_SEARCH_INPUT, "project-search-input");
    define_test_id!(PROJECT_SEARCH_CLOSE, "project-search-close");
    define_test_id!(PROJECT_SAVE, "project-save");
    define_test_id!(PROJECT_ACTIVE, "project-active");
    define_test_id!(FILES_ROW, "files-row");
    define_test_id!(FILES_EMPTY_DIRECTORY, "files-empty-directory");
    define_test_id!(CONNECTION_STATUS, "connection-status");
    define_test_id!(CONNECTION_LOG, "connection-log");
    define_test_id!(PANIC_NOTICE, "panic-notice");
    define_test_id!(FILES_BREADCRUMB, "files-breadcrumb");
    define_test_id!(FILES_SEARCH_BUTTON, "files-search-button");
    define_test_id!(FILES_SEARCH_INPUT, "files-search-input");
    define_test_id!(FILES_TITLE, "files-title");
    define_test_id!(FILES_SEARCH_CLOSE, "files-search-close");
    define_test_id!(FILES_SEARCH_MATCH, "files-search-match");
    define_test_id!(FILES_SEARCH_MODE, "files-search-mode");
    define_test_id!(FILES_SEARCH_NOTICE, "files-search-notice");
    define_test_id!(FILES_LOADING_PING, "files-loading-ping");
    define_test_id!(FILES_UPLOAD_BUTTON, "files-upload-button");
    define_test_id!(FILES_UPLOAD_INPUT, "files-upload-input");
    define_test_id!(FILES_UPLOAD_FOLDER, "files-upload-folder");
    define_test_id!(FILES_UPLOAD_CONFIRM, "files-upload-confirm");
    define_test_id!(FILES_UPLOAD_ERROR, "files-upload-error");
    define_test_id!(FILES_SOURCE_PREVIEW, "files-source-preview");
    define_test_id!(FILES_HTML_FRAME, "files-html-frame");
    define_test_id!(FILES_MARKDOWN_PREVIEW, "files-markdown-preview");
    define_test_id!(FILES_PREVIEW_MODE, "files-preview-mode");
    define_test_id!(EYEBROW, "eyebrow");
    define_test_id!(TERMINAL_KEYBAR, "terminal-keybar");
    define_test_id!(TERMINAL_KEYBOARD_JOYSTICK, "terminal-keyboard-joystick");
    define_test_id!(TERMINAL_SCROLL_JOYSTICK, "terminal-scroll-joystick");
    define_test_id!(TERMINAL_RECENT_FILES, "terminal-recent-files");
    define_test_id!(TERMINAL_RECENT_FILES_MENU, "terminal-recent-files-menu");
    define_test_id!(TERMINAL_KEYBOARD_DPAD, "terminal-keyboard-dpad");
    define_test_id!(TERMINAL_ARROW_KEYS, "terminal-arrow-keys");
    define_test_id!(APPLICATION_LANGUAGE, "application-language");
    define_test_id!(TERMINAL_SHELL_LIFECYCLE, "terminal-shell-lifecycle");
    define_test_id!(FILE_ICON_THEME, "file-icon-theme");
    define_test_id!(TERMINAL_TAB_TITLE_MODE, "terminal-tab-title-mode");
    define_test_id!(
        WORKSPACE_RAIL_PREVIEW_TOGGLE,
        "workspace-rail-preview-toggle"
    );
    define_test_id!(RESUME_LAST_SESSION_TOGGLE, "resume-last-session-toggle");
    define_test_id!(NETWORK_SAVING_TOGGLE, "network-saving-toggle");
    define_test_id!(FILE_SORT_ORDER, "file-sort-order");
    define_test_id!(AUTOSTART, "autostart");
    define_test_id!(TERMINAL_HOST, "terminal-host");
    define_test_id!(TERMINAL_HOST_AWAY, "terminal-host-away");
    define_test_id!(
        TERMINAL_HOST_AWAY_ALTERNATIVE,
        "terminal-host-away-alternative"
    );
    define_test_id!(TERMINAL_HOST_AWAY_CHECK, "terminal-host-away-check");
    define_test_id!(TERMINAL_HOST_AWAY_CLOSE, "terminal-host-away-close");
    define_test_id!(TERMINAL_COMMAND_PALETTE, "terminal-command-palette");
    define_test_id!(TERMINAL_COPY_SELECTION, "terminal-copy-selection");
    define_test_id!(TERMINAL_CANCEL_SELECTION, "terminal-cancel-selection");
    define_test_id!(DIALOG_TRIGGER, "dialog-trigger");
    define_test_id!(DIALOG_CONFIRMATION_TRIGGER, "dialog-confirmation-trigger");
    define_test_id!(TERMINAL_TABS, "terminal-tabs");
    define_test_id!(TERMINAL_TAB_ITEM, "terminal-tab-item");
    define_test_id!(TERMINAL_SESSION_SEGMENT, "terminal-session-segment");
    define_test_id!(TERMINAL_NOTICE_BADGE, "terminal-notice-badge");
    define_test_id!(PROJECT_SESSION_ACTIONS, "project-session-actions");
    define_test_id!(HOST_SHELF_MARK, "host-shelf-mark");
    define_test_id!(PROJECT_SESSION_HOST_MARK, "project-session-host-mark");
    define_test_id!(HOST_SHELF_SHEET, "host-shelf-sheet");
    define_test_id!(HOST_SHELF_SESSION, "host-shelf-session");
    define_test_id!(HOST_SHELF_CLOSE_TAB, "host-shelf-close-tab");
    define_test_id!(HOST_SHELF_CHECK_AGAIN, "host-shelf-check-again");
    define_test_id!(HOST_WAKE, "host-wake");
    define_test_id!(HOST_WAKE_STATUS, "host-wake-status");
    define_test_id!(HOME_PHONE_LINK, "home-phone-link");
    define_test_id!(HOME_PHONE, "home-phone");
    define_test_id!(HOME_PHONE_CONNECTION, "home-phone-connection");
    define_test_id!(HOME_PHONE_RETRY, "home-phone-retry");
    define_test_id!(HOME_PHONE_NETWORK_NOTICE, "home-phone-network-notice");
    define_test_id!(HOME_PHONE_COMPUTER, "home-phone-computer");
    define_test_id!(HOME_PHONE_WAKE, "home-phone-wake");
    define_test_id!(HOME_PHONE_WAKING, "home-phone-waking");
    define_test_id!(HOME_PHONE_WAKE_NOTICE, "home-phone-wake-notice");
    define_test_id!(HOME_PHONE_RELAY_PAGE, "home-phone-relay-page");
    define_test_id!(DEVICE_LOCK, "device-lock");
    define_test_id!(DEVICE_LOCK_PASSCODE, "device-lock-passcode");
    define_test_id!(DEVICE_LOCK_UNLOCK, "device-lock-unlock");
    define_test_id!(DEVICE_LOCK_MESSAGE, "device-lock-message");
    define_test_id!(DEVICE_LOCK_WAKE_COMPUTER, "device-lock-wake-computer");
    define_test_id!(PAIRED_DEVICE_PASSCODE, "paired-device-passcode");
    define_test_id!(TERMINAL_PICKER_NAVIGATION, "terminal-picker-navigation");
    define_test_id!(WORKSPACE_PROJECT_SETTINGS, "workspace-project-settings");
    define_test_id!(WORKSPACE_APP_MODE, "workspace-app-mode");
    define_test_id!(TERMINAL_PROFILE_SWITCHER, "terminal-profile-switcher");
    define_test_id!(PROFILE_APPEARANCE_SAVE, "profile-appearance-save");
    define_test_id!(PROFILE_APPEARANCE_ERROR, "profile-appearance-error");
    define_test_id!(PROFILE_DETAILS_SECTION, "profile-details-section");
    define_test_id!(PROFILE_DETAILS_NAME_INPUT, "profile-details-name-input");
    define_test_id!(PROFILE_ICON_SEARCH, "profile-icon-search");
    define_test_id!(PROFILE_COLOR_INPUT, "profile-color-input");
    define_test_id!(PROFILE_CREATE_TRIGGER, "profile-create-trigger");
    define_test_id!(PROFILE_NAME_INPUT, "profile-name-input");
    define_test_id!(PROFILE_CREATE_SUBMIT, "profile-create-submit");
    define_test_id!(
        PROFILE_MANAGE_PROJECTS_TRIGGER,
        "profile-manage-projects-trigger"
    );
    define_test_id!(PROFILE_KEYBAR_PREVIEW, "profile-keybar-preview");
    define_test_id!(PROFILE_KEYBAR_ADD_ACTION, "profile-keybar-add-action");
    define_test_id!(PROFILE_KEYBAR_SAVE, "profile-keybar-save");
    define_test_id!(
        TERMINAL_ACTION_CREATE_TRIGGER,
        "terminal-action-create-trigger"
    );
    define_test_id!(TERMINAL_ACTION_LABEL, "terminal-action-label");
    define_test_id!(TERMINAL_ACTION_ICON_SEARCH, "terminal-action-icon-search");
    define_test_id!(TERMINAL_ACTION_COLOR, "terminal-action-color");
    define_test_id!(
        TERMINAL_ACTION_RESET_APPEARANCE,
        "terminal-action-reset-appearance"
    );
    define_test_id!(
        TERMINAL_ACTION_TYPE_SHORTCUT,
        "terminal-action-type-shortcut"
    );
    define_test_id!(TERMINAL_ACTION_TYPE_TEXT, "terminal-action-type-text");
    define_test_id!(TERMINAL_ACTION_TEXT, "terminal-action-text");
    define_test_id!(TERMINAL_ACTION_SUBMIT_TEXT, "terminal-action-submit-text");
    define_test_id!(
        TERMINAL_ACTION_KEY_COMBINATION,
        "terminal-action-key-combination"
    );
    define_test_id!(TERMINAL_ACTION_CREATE, "terminal-action-create");
    define_test_id!(TERMINAL_ACTION_UPDATE, "terminal-action-update");
    define_test_id!(
        TERMINAL_ACTION_CATALOG_CREATE,
        "terminal-action-catalog-create"
    );
    define_test_id!(TERMINAL_ACTION_PLACEMENTS, "terminal-action-placements");
    define_test_id!(
        TERMINAL_ACTION_PLACEMENTS_SAVE,
        "terminal-action-placements-save"
    );
    define_test_id!(TERMINAL_ACTION_DELETE, "terminal-action-delete");
    define_test_id!(COMMAND_PALETTE_ADD_ENTRY, "command-palette-add-entry");
    define_test_id!(COMMAND_PALETTE_SAVE, "command-palette-save");
    define_test_id!(
        COMMAND_PALETTE_CREATE_SUBMENU,
        "command-palette-create-submenu"
    );
    define_test_id!(
        COMMAND_PALETTE_SUBMENU_LABEL,
        "command-palette-submenu-label"
    );
    define_test_id!(
        COMMAND_PALETTE_SUBMENU_ICON_SEARCH,
        "command-palette-submenu-icon-search"
    );
    define_test_id!(
        COMMAND_PALETTE_SUBMENU_FIRST_ENTRY,
        "command-palette-submenu-first-entry"
    );
    define_test_id!(
        COMMAND_PALETTE_SUBMENU_SUBMIT,
        "command-palette-submenu-submit"
    );
    define_test_id!(PROJECT_ICON_SEARCH, "project-icon-search");
    define_test_id!(FILES_OPTIONS_MENU, "files-options-menu");

    /// Returns the test ID for a terminal key identified by its visible label.
    #[must_use]
    pub fn terminal_key(label: &str) -> String {
        repeated_entity("terminal-key", label)
    }

    /// Returns the test ID for a non-key terminal action placed in the keybar.
    #[must_use]
    pub fn terminal_keybar_action(target: &str) -> String {
        repeated_entity("terminal-keybar-action", target)
    }

    /// Returns the test ID for one placement in the profile keybar editor.
    #[must_use]
    pub fn profile_keybar_placement(target: &str) -> String {
        repeated_entity("profile-keybar-placement", target)
    }

    #[must_use]
    pub fn profile_appearance_mark(icon: &str, color: &str) -> String {
        format!("profile-appearance:{icon}:{color}")
    }

    #[must_use]
    pub fn profile_icon_option(icon: &str) -> String {
        format!("profile-icon-option:{icon}")
    }

    /// Returns the test ID for the overview row of the managed project.
    #[must_use]
    pub fn project_row(project_id: &str) -> String {
        repeated_entity("project-row", project_id)
    }

    /// Returns the test ID for a tracked-project picker option.
    #[must_use]
    pub fn profile_project_option(project_id: &str) -> String {
        repeated_entity("profile-project-option", project_id)
    }

    /// Returns the test ID for a project icon option.
    #[must_use]
    pub fn project_icon_option(icon_id: &str) -> String {
        repeated_entity("project-icon-option", icon_id)
    }

    /// Returns the test ID for a rendered project appearance.
    #[must_use]
    pub fn project_appearance_mark(icon_id: &str, color: &str) -> String {
        format!("project-appearance-mark:{icon_id}:{color}")
    }

    /// Returns the test ID for a command-palette entry target.
    #[must_use]
    pub fn command_palette_entry(target: &str) -> String {
        repeated_entity("command-palette-entry", target)
    }

    /// Returns the test ID for a shared or built-in terminal action option.
    #[must_use]
    pub fn terminal_action_option(target: &str) -> String {
        repeated_entity("terminal-action-option", target)
    }

    /// Returns the test ID for an icon in the shared terminal-action form.
    #[must_use]
    pub fn terminal_action_icon_option(icon_id: &str) -> String {
        repeated_entity("terminal-action-icon-option", icon_id)
    }

    /// Returns the test ID for one shared action in the dedicated catalog.
    #[must_use]
    pub fn terminal_action_catalog_row(action_id: i64) -> String {
        repeated_entity("terminal-action-catalog-row", &action_id.to_string())
    }

    /// Returns the test ID for a command-palette submenu icon option.
    #[must_use]
    pub fn command_palette_submenu_icon_option(icon_id: &str) -> String {
        repeated_entity("command-palette-submenu-icon-option", icon_id)
    }

    fn repeated_entity(kind: &str, identity: &str) -> String {
        format!("{kind}:{identity}")
    }
}

/// Fixed DOM IDs that are part of client-side element relationships.
pub mod element_ids {
    /// The menu referenced by the files options trigger's `aria-controls` attribute.
    pub const FILES_OPTIONS_MENU: &str = super::test_ids::FILES_OPTIONS_MENU.value();
}

#[cfg(test)]
mod tests {
    use super::test_ids;

    #[test]
    fn repeated_entity_test_ids_include_their_stable_identity() {
        assert_eq!(test_ids::terminal_key("Esc"), "terminal-key:Esc");
        assert_eq!(test_ids::project_row("MUX"), "project-row:MUX");
        assert_eq!(
            test_ids::profile_project_option("ATL"),
            "profile-project-option:ATL"
        );
        assert_eq!(
            test_ids::project_icon_option("gamepad-2"),
            "project-icon-option:gamepad-2"
        );
        assert_eq!(
            test_ids::project_appearance_mark("gamepad-2", "#39a89f"),
            "project-appearance-mark:gamepad-2:#39a89f"
        );
        assert_eq!(
            test_ids::command_palette_entry("built-in:open_settings"),
            "command-palette-entry:built-in:open_settings"
        );
        assert_eq!(
            test_ids::terminal_action_option("custom:17"),
            "terminal-action-option:custom:17"
        );
        assert_eq!(
            test_ids::terminal_keybar_action("built-in:cycle_theme"),
            "terminal-keybar-action:built-in:cycle_theme"
        );
        assert_eq!(
            test_ids::profile_keybar_placement("action:17"),
            "profile-keybar-placement:action:17"
        );
        assert_eq!(
            test_ids::terminal_action_icon_option("git-branch"),
            "terminal-action-icon-option:git-branch"
        );
        assert_eq!(
            test_ids::command_palette_submenu_icon_option("folder-tree"),
            "command-palette-submenu-icon-option:folder-tree"
        );
        assert_eq!(
            test_ids::terminal_action_catalog_row(17),
            "terminal-action-catalog-row:17"
        );
    }
}
