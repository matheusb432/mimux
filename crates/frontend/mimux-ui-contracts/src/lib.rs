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
    define_test_id!(TERMINAL_KEY, "terminal-key");
    define_test_id!(TERMINAL_HOST, "terminal-host");
    define_test_id!(TERMINAL_COMMAND_PALETTE, "terminal-command-palette");
    define_test_id!(
        TERMINAL_COMMAND_PALETTE_QUERY,
        "terminal-command-palette-query"
    );
    define_test_id!(TERMINAL_SELECT, "terminal-select");
    define_test_id!(TERMINAL_COPY_SELECTION, "terminal-copy-selection");
    define_test_id!(TERMINAL_CANCEL_SELECTION, "terminal-cancel-selection");
    define_test_id!(DIALOG_TRIGGER, "dialog-trigger");
    define_test_id!(DIALOG_CONFIRMATION_TRIGGER, "dialog-confirmation-trigger");
    define_test_id!(DIALOG_CONFIRMATION_CANCEL, "dialog-confirmation-cancel");
    define_test_id!(TERMINAL_TABS, "terminal-tabs");
    define_test_id!(TERMINAL_TAB_ITEM, "terminal-tab-item");
    define_test_id!(TERMINAL_PICKER_NAVIGATION, "terminal-picker-navigation");
    define_test_id!(SCROLL_ROLLER_KNOB, "scroll-roller-knob");
    define_test_id!(PROFILE_ROW, "profile-row");
    define_test_id!(PROJECT_ICON_OPTION, "project-icon-option");
    define_test_id!(PROJECT_APPEARANCE_MARK, "project-appearance-mark");
    define_test_id!(FILES_OPTIONS_MENU, "files-options-menu");
}

/// Fixed DOM IDs that are part of client-side element relationships.
pub mod element_ids {
    /// The menu referenced by the files options trigger's `aria-controls` attribute.
    pub const FILES_OPTIONS_MENU: &str = super::test_ids::FILES_OPTIONS_MENU.value();
}
