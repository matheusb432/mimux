pub mod create_cmd_palette_action;
pub mod delete_cmd_palette_action;
pub mod get_cmd_palette_actions;
pub mod get_profile_cmd_palette;
pub mod replace_profile_cmd_palette;
pub mod update_cmd_palette_action;

mod persistence;

pub(crate) use persistence::insert_default_profile_cmd_palette;
