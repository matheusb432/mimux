//! Browser-facing contracts shared by the client and its end-to-end tests.

/// A stable browser test identifier and its CSS selector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TestId {
    value: &'static str,
    selector: &'static str,
}

impl TestId {
    /// Creates a test identifier from its value and generated selector.
    pub const fn new(value: &'static str, selector: &'static str) -> Self {
        Self { value, selector }
    }

    /// Returns the value used in a `data-testid` attribute.
    pub const fn value(self) -> &'static str {
        self.value
    }

    /// Returns the selector for the matching `data-testid` attribute.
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
    define_test_id!(APPLICATION_TAB_BAR, "application-tab-bar");
    define_test_id!(BOTTOM_SHELF, "bottom-shelf");
    define_test_id!(BOTTOM_SHELF_DRAG_SURFACE, "bottom-shelf-drag-surface");
    define_test_id!(TERMINAL_TAB_BUTTON, "terminal-tab-button");
    define_test_id!(FILES_TAB_BUTTON, "files-tab-button");
    define_test_id!(SESSION_BUTTON, "session-button");
    define_test_id!(SETTINGS_CARD, "settings-card");
    define_test_id!(SETTINGS_ROW, "settings-row");
    define_test_id!(TERMINAL_SETTINGS_ROW, "terminal-settings-row");
    define_test_id!(PROFILES_SETTINGS_ROW, "profiles-settings-row");
    define_test_id!(PROJECTS_SETTINGS_ROW, "projects-settings-row");
    define_test_id!(PROJECT_FOLDER_PICKER, "project-folder-picker");
    define_test_id!(PROJECT_CUSTOM_COLOR_INPUT, "project-custom-color-input");
    define_test_id!(FILES_ROW, "files-row");
    define_test_id!(FILES_BREADCRUMB, "files-breadcrumb");
    define_test_id!(FILES_SEARCH_BUTTON, "files-search-button");
    define_test_id!(FILES_SEARCH_INPUT, "files-search-input");
    define_test_id!(FILES_TITLE, "files-title");
    define_test_id!(FILES_SEARCH_CLOSE, "files-search-close");
    define_test_id!(FILES_UPLOAD_BUTTON, "files-upload-button");
    define_test_id!(FILES_UPLOAD_INPUT, "files-upload-input");
    define_test_id!(FILES_UPLOAD_FOLDER, "files-upload-folder");
    define_test_id!(FILES_UPLOAD_CONFIRM, "files-upload-confirm");
    define_test_id!(FILES_UPLOAD_ERROR, "files-upload-error");
    define_test_id!(FILES_SOURCE_PREVIEW, "files-source-preview");
    define_test_id!(FILES_HTML_FRAME, "files-html-frame");
    define_test_id!(FILES_RENDERED_MODE, "files-rendered-mode");
    define_test_id!(FILES_SOURCE_MODE, "files-source-mode");
    define_test_id!(EYEBROW, "eyebrow");
    define_test_id!(TERMINAL_KEYBAR, "terminal-keybar");
    define_test_id!(TERMINAL_KEYBOARD_JOYSTICK, "terminal-keyboard-joystick");
    define_test_id!(TERMINAL_SCROLL_JOYSTICK, "terminal-scroll-joystick");
    define_test_id!(TERMINAL_KEYBOARD_DPAD, "terminal-keyboard-dpad");
    define_test_id!(TERMINAL_DIRECTIONAL_CONTROL, "terminal-directional-control");
    define_test_id!(TERMINAL_HOST, "terminal-host");
    define_test_id!(TERMINAL_COMMAND_PALETTE, "terminal-command-palette");
    define_test_id!(TERMINAL_COPY_SELECTION, "terminal-copy-selection");
    define_test_id!(TERMINAL_CANCEL_SELECTION, "terminal-cancel-selection");
    define_test_id!(DIALOG_TRIGGER, "dialog-trigger");
    define_test_id!(DIALOG_CONFIRMATION_TRIGGER, "dialog-confirmation-trigger");
    define_test_id!(DIALOG_CONFIRMATION_CANCEL, "dialog-confirmation-cancel");
    define_test_id!(TERMINAL_TABS, "terminal-tabs");
    define_test_id!(TERMINAL_TAB_ITEM, "terminal-tab-item");
    define_test_id!(PROJECT_SESSION_SELECTOR, "project-session-selector");
    define_test_id!(PROJECT_SESSION_CREATOR, "project-session-creator");
    define_test_id!(TERMINAL_PICKER_NAVIGATION, "terminal-picker-navigation");
    define_test_id!(PROFILE_CREATE_TRIGGER, "profile-create-trigger");
    define_test_id!(PROFILE_NAME_INPUT, "profile-name-input");
    define_test_id!(PROFILE_CREATE_SUBMIT, "profile-create-submit");
    define_test_id!(PROFILE_ADD_PROJECT_TRIGGER, "profile-add-project-trigger");
    define_test_id!(PROJECT_ICON_SEARCH, "project-icon-search");
    define_test_id!(FILES_OPTIONS_MENU, "files-options-menu");

    /// Returns the test ID for a terminal key identified by its visible label.
    #[must_use]
    pub fn terminal_key(label: &str) -> String {
        repeated_entity("terminal-key", label)
    }

    /// Returns the test ID for the overview row of the named profile.
    #[must_use]
    pub fn profile_row(name: &str) -> String {
        repeated_entity("profile-row", name)
    }

    /// Returns the test ID for the overview row of the managed project.
    #[must_use]
    pub fn project_row(project_id: &str) -> String {
        repeated_entity("project-row", project_id)
    }

    /// Returns the test ID for a project-session creation option.
    #[must_use]
    pub fn project_session_creation_option(name: &str) -> String {
        repeated_entity("project-session-creation-option", name)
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
        assert_eq!(test_ids::profile_row("work"), "profile-row:work");
        assert_eq!(test_ids::project_row("MUX"), "project-row:MUX");
        assert_eq!(
            test_ids::project_session_creation_option("delta-1"),
            "project-session-creation-option:delta-1"
        );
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
    }
}
