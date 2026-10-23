//! The header bar: the profile menu and new-tab button at its start, and the shown session's
//! title and subtitle at its center.

use std::cell::RefCell;

use gtk4::{gio, prelude::*};
use mimux_gui::window_shell::ProfileChoice;

use crate::{
    tab_actions::TabAction,
    window_view::{WINDOW_TITLE, WindowView},
};

const PROFILE_PLACEHOLDER: &str = "Profile";

pub(crate) struct WindowHeader {
    bar: libadwaita::HeaderBar,
    title: libadwaita::WindowTitle,
    profile_button: gtk4::MenuButton,
    profile_name: gtk4::Label,
    /// The detailed name of the stateful action that selects a profile by id.
    select_profile: String,
    profiles_shown: RefCell<Option<Vec<ProfileChoice>>>,
}

impl WindowHeader {
    pub(crate) fn new(select_profile: String) -> Self {
        let profile_name = gtk4::Label::new(Some(PROFILE_PLACEHOLDER));
        let profile_content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        profile_content.append(&gtk4::Image::from_icon_name("folder-symbolic"));
        profile_content.append(&profile_name);
        let profile_button = gtk4::MenuButton::builder()
            .child(&profile_content)
            .always_show_arrow(true)
            .tooltip_text("Profile")
            .sensitive(false)
            .build();
        let new_tab = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("New tab")
            .action_name(TabAction::New.detailed())
            .build();
        let title = libadwaita::WindowTitle::new(WINDOW_TITLE, "");
        let bar = libadwaita::HeaderBar::new();
        bar.pack_start(&profile_button);
        bar.pack_start(&new_tab);
        bar.set_title_widget(Some(&title));
        Self {
            bar,
            title,
            profile_button,
            profile_name,
            select_profile,
            profiles_shown: RefCell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &libadwaita::HeaderBar {
        &self.bar
    }

    /// The menu marks the current profile through the action's state, which the window keeps.
    pub(crate) fn show(&self, view: &WindowView) {
        self.title.set_title(&view.title);
        self.title.set_subtitle(&view.subtitle);
        self.profile_name
            .set_label(view.profile_name.as_deref().unwrap_or(PROFILE_PLACEHOLDER));
        if self.profiles_shown.borrow().as_ref() == Some(&view.profiles) {
            return;
        }
        let menu = gio::Menu::new();
        for profile in &view.profiles {
            // Menu labels read underscores as mnemonics.
            let item = gio::MenuItem::new(Some(&profile.name.replace('_', "__")), None);
            item.set_action_and_target_value(
                Some(&self.select_profile),
                Some(&profile.id.to_string().to_variant()),
            );
            menu.append_item(&item);
        }
        let editing = gio::Menu::new();
        editing.append(
            Some("Edit projects…"),
            Some(TabAction::EditProjects.detailed()),
        );
        menu.append_section(None, &editing);
        self.profile_button.set_menu_model(Some(&menu));
        self.profile_button.set_sensitive(!view.profiles.is_empty());
        self.profiles_shown.replace(Some(view.profiles.clone()));
    }
}
