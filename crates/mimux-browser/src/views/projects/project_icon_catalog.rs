//! SVG rendering for the shared appearance catalog.

const ESCAPE_ICON: icondata::Icon = &{
    let mut icon = *icondata::LuCircle;
    icon.data = r#"<path d="M9 4a8 8 0 1 1-5 5"/><path d="M3 9V3h6M3 3l9 9"/>"#;
    icon
};

const TAB_ICON: icondata::Icon = &{
    let mut icon = *icondata::LuArrowRightToLine;
    icon.data = r#"<path d="M4 12h16m-6-6 6 6-6 6M20 4v16"/>"#;
    icon
};

macro_rules! project_icon_data {
    (KeyboardEscape) => {
        ESCAPE_ICON
    };
    (KeyboardTab) => {
        TAB_ICON
    };
    ($icon:ident) => {
        icondata::$icon
    };
}

#[derive(Clone, Copy)]
pub struct ProjectIconOption {
    pub id: &'static str,
    pub label: &'static str,
    pub data: icondata::Icon,
}

macro_rules! project_icon_options {
    ($(($id:literal, $label:literal, $icon:ident),)*) => {
        pub const PROJECT_ICON_OPTIONS: &[ProjectIconOption] = &[
            $(ProjectIconOption { id: $id, label: $label, data: project_icon_data!($icon) },)*
        ];
    };
}

mimux_models::appearance_icon_catalog!(project_icon_options);

#[must_use]
pub fn project_icon_option(project_icon_id: &str) -> Option<&'static ProjectIconOption> {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == project_icon_id)
}
