#[path = "../src/shared/ui/analog_drive.rs"]
mod analog_drive;
#[allow(
    dead_code,
    reason = "the dialog preview uses AppBar without route ownership"
)]
#[path = "../src/shared/ui/app_bar.rs"]
mod app_bar;
#[path = "../src/shared/theme/application_theme_context.rs"]
mod application_theme_context;
#[path = "../src/shared/theme/application_theme_palette.rs"]
mod application_theme_palette;
#[path = "../src/shared/ui/badge.rs"]
mod badge;
#[path = "../src/shared/ui/bottom_shelf.rs"]
mod bottom_shelf;
#[path = "../src/shared/ui/button.rs"]
mod button;
#[path = "../src/shared/ui/card.rs"]
mod card;
#[path = "../src/shared/ui/cardinal_direction.rs"]
mod cardinal_direction;
#[path = "../src/shared/ui/checkbox.rs"]
mod checkbox;
#[path = "../src/shared/ui/chevron.rs"]
mod chevron;
#[path = "../src/shared/ui/color_input.rs"]
mod color_input;
#[allow(
    dead_code,
    unused_imports,
    reason = "the preview imports the complete shared dialog module"
)]
#[path = "../src/shared/ui/dialog.rs"]
mod dialog;
#[path = "../src/shared/ui/directional_input.rs"]
mod directional_input;
#[path = "../src/shared/ui/disclosure.rs"]
mod disclosure;
#[path = "../src/shared/ui/dpad.rs"]
mod dpad;
#[allow(
    dead_code,
    reason = "the icon picker preview uses Overline while the app also uses Eyebrow"
)]
#[path = "../src/shared/ui/eyebrow.rs"]
mod eyebrow;
#[path = "../src/shared/ui/field_error.rs"]
mod field_error;
#[path = "../src/shared/ui/field_label.rs"]
mod field_label;
#[path = "../src/shared/ui/file_icon.rs"]
mod file_icon;
#[allow(
    dead_code,
    reason = "the preview uses absolute navigation while the app also uses virtual collections"
)]
#[path = "../src/shared/ui/file_system_browser.rs"]
mod file_system_browser;
#[allow(
    dead_code,
    reason = "not every asynchronous picker state is shown in the interactive story"
)]
#[path = "../src/shared/ui/folder_picker.rs"]
mod folder_picker;
#[path = "../src/shared/ui/header_icon_button.rs"]
mod header_icon_button;
#[path = "../src/shared/ui/highlighted_text.rs"]
mod highlighted_text;
#[path = "../src/shared/ui/icon_button.rs"]
mod icon_button;
#[path = "../src/shared/ui/icon_dropdown.rs"]
mod icon_dropdown;
#[path = "../src/shared/ui/icon_picker.rs"]
mod icon_picker;
#[path = "../src/shared/ui/icon_tile.rs"]
mod icon_tile;
#[path = "../src/shared/ui/joystick.rs"]
mod joystick;
#[path = "../src/shared/ui/key_combination_picker.rs"]
mod key_combination_picker;
#[path = "../src/shared/ui/keycap.rs"]
mod keycap;
#[path = "../src/shared/ui/list_item_text.rs"]
mod list_item_text;
#[path = "../src/shared/ui/list_row.rs"]
mod list_row;
#[path = "../src/shared/ui/loading_ping.rs"]
mod loading_ping;
#[path = "../src/shared/ui/lucide_icon.rs"]
mod lucide_icon;
#[path = "../src/shared/ui/notice_panel.rs"]
mod notice_panel;
#[path = "../src/shared/ui/page_title.rs"]
mod page_title;
#[path = "../src/shared/ui/paginated_grid.rs"]
mod paginated_grid;
mod preview;
#[path = "../src/views/projects/project_icon_catalog.rs"]
mod project_icon_catalog;
#[path = "../src/shared/ui/radial_menu.rs"]
mod radial_menu;
#[path = "../src/shared/ui/radio.rs"]
mod radio;
#[path = "../src/shared/ui/reorderable_list_item.rs"]
mod reorderable_list_item;
#[path = "../src/shared/ui/search_input.rs"]
mod search_input;
#[path = "../src/shared/ui/select.rs"]
mod select;
#[path = "../src/shared/ui/selectable_tile.rs"]
mod selectable_tile;
#[path = "../src/shared/ui/selection_list.rs"]
mod selection_list;
#[path = "../src/shared/ui/settings_row.rs"]
mod settings_row;
#[path = "../src/shared/ui/star_indicator.rs"]
mod star_indicator;
#[path = "../src/shared/ui/status_state.rs"]
mod status_state;
mod stories;
#[path = "../src/shared/ui/tab_rail.rs"]
mod tab_rail;
#[path = "../src/shared/ui/tab_rail_multi_option.rs"]
mod tab_rail_multi_option;
#[path = "../src/shared/ui/text_input.rs"]
mod text_input;
#[path = "../src/shared/toast.rs"]
mod toast;
mod xterm_preview;

#[cfg(test)]
mod shared {
    pub(crate) mod ui {
        pub(crate) mod radial_menu {
            pub(crate) use crate::radial_menu::*;
        }
    }
}

fn main() {
    holt_book::run_book();
}
