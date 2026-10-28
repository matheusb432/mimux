//! The header bar: the profile selector and new-tab button at its start, the shown session's
//! title and subtitle at its center, where an amber dot marks a lost server, and the Agents
//! panel's toggle at its end, counting the agents that need the owner, with Recent files beside
//! it counting the shown local session's files.

use std::rc::Rc;

use gtk4::prelude::*;

use crate::{
    profile_selector::ProfileSelector,
    tab_actions::TabAction,
    window_view::{WINDOW_TITLE, WindowView},
};

const PROFILE_PLACEHOLDER: &str = "Profile";

pub(crate) struct WindowHeader {
    bar: libadwaita::HeaderBar,
    title: WindowTitle,
    profile_button: gtk4::MenuButton,
    profile_name: gtk4::Label,
    profile_selector: Rc<ProfileSelector>,
    agents_button: gtk4::ToggleButton,
    agents_count: gtk4::Label,
    recent_button: gtk4::ToggleButton,
    recent_count: gtk4::Label,
}

impl WindowHeader {
    /// `select_profile` is the stateful action that selects a profile by id. `selector_opened`
    /// runs as the profile selector opens, and `selector_closed` once it closed, which leaves the
    /// keyboard on its button. `agents_toggled` runs with whether the Agents panel should open.
    pub(crate) fn new(
        select_profile: String,
        selector_opened: impl Fn() + 'static,
        selector_closed: impl Fn() + 'static,
        agents_toggled: impl Fn(bool) + 'static,
        recent_toggled: impl Fn(bool) + 'static,
    ) -> Self {
        let profile_name = gtk4::Label::new(Some(PROFILE_PLACEHOLDER));
        let profile_content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        profile_content.append(&gtk4::Image::from_icon_name("folder-symbolic"));
        profile_content.append(&profile_name);
        let profile_selector =
            ProfileSelector::new(select_profile, selector_opened, selector_closed);
        let profile_button = gtk4::MenuButton::builder()
            .child(&profile_content)
            .popover(profile_selector.popover())
            .always_show_arrow(true)
            .tooltip_text("Profile")
            .sensitive(false)
            .build();
        let new_tab = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("New tab")
            .action_name(TabAction::New.detailed())
            .build();
        let agents_count = gtk4::Label::builder()
            .visible(false)
            .css_classes(["header-count", "attention"])
            .build();
        let agents_content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        agents_content.append(&gtk4::Image::from_icon_name("sidebar-show-right-symbolic"));
        agents_content.append(&agents_count);
        let agents_button = gtk4::ToggleButton::builder()
            .child(&agents_content)
            .tooltip_text("Agents")
            .build();
        agents_button.connect_toggled(move |button| agents_toggled(button.is_active()));
        let recent_count = gtk4::Label::builder()
            .visible(false)
            .css_classes(["header-count"])
            .build();
        let recent_content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        recent_content.append(&gtk4::Image::from_icon_name("edit-copy-symbolic"));
        recent_content.append(&recent_count);
        let recent_button = gtk4::ToggleButton::builder()
            .child(&recent_content)
            .tooltip_text("Recent files are available for sessions on this machine")
            .sensitive(false)
            .build();
        recent_button.connect_toggled(move |button| recent_toggled(button.is_active()));
        recent_button.update_property(&[gtk4::accessible::Property::Label("Recent files")]);
        let title = WindowTitle::new();
        let bar = libadwaita::HeaderBar::new();
        bar.pack_start(&profile_button);
        bar.pack_start(&new_tab);
        bar.pack_end(&agents_button);
        bar.pack_end(&recent_button);
        bar.set_title_widget(Some(title.widget()));
        Self {
            bar,
            title,
            profile_button,
            profile_name,
            profile_selector,
            agents_button,
            agents_count,
            recent_button,
            recent_count,
        }
    }

    /// Shows how many agents need the owner, and whether the Agents panel is open, without
    /// reporting a toggle.
    pub(crate) fn show_agents(&self, needing_owner: usize, open: bool) {
        self.agents_count.set_label(&needing_owner.to_string());
        self.agents_count.set_visible(needing_owner > 0);
        self.agents_button
            .set_tooltip_text(Some(&match needing_owner {
                0 => "Agents".to_owned(),
                1 => "Agents: 1 needs you".to_owned(),
                count => format!("Agents: {count} need you"),
            }));
        if self.agents_button.is_active() != open {
            self.agents_button.set_active(open);
        }
    }

    pub(crate) const fn widget(&self) -> &libadwaita::HeaderBar {
        &self.bar
    }

    pub(crate) fn show_recent_count(&self, count: Option<usize>) {
        self.recent_button.set_sensitive(count.is_some());
        self.recent_count
            .set_visible(count.is_some_and(|count| count > 0));
        self.recent_count
            .set_label(&count.unwrap_or_default().to_string());
        self.recent_button.set_tooltip_text(Some(&match count {
            None => "Recent files are available for sessions on this machine".to_owned(),
            Some(count) => format!("Recent files: {count}"),
        }));
    }

    pub(crate) fn show_recent_open(&self, open: bool) {
        if self.recent_button.is_active() != open {
            self.recent_button.set_active(open);
        }
    }

    pub(crate) fn show(&self, view: &WindowView) {
        self.title
            .show(&view.title, &view.subtitle, view.server_lost());
        self.profile_name
            .set_label(view.profile_name.as_deref().unwrap_or(PROFILE_PLACEHOLDER));
        self.profile_selector.show(&view.profile_selector);
        self.profile_button
            .set_sensitive(!view.profile_selector.is_empty());
    }
}

/// libadwaita's window title, with room for the amber dot before the subtitle.
struct WindowTitle {
    widget: gtk4::Box,
    title: gtk4::Label,
    subtitle_row: gtk4::Box,
    alert: gtk4::Box,
    subtitle: gtk4::Label,
}

impl WindowTitle {
    fn new() -> Self {
        let label = |class: &str| {
            gtk4::Label::builder()
                .single_line_mode(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .width_chars(5)
                .css_classes([class])
                .build()
        };
        let title = label("title");
        title.set_label(WINDOW_TITLE);
        let subtitle = label("subtitle");
        let alert = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["header-alert-dot"])
            .build();
        let subtitle_row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .halign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["header-subtitle"])
            .build();
        subtitle_row.append(&alert);
        subtitle_row.append(&subtitle);
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .css_classes(["header-title"])
            .build();
        widget.append(&title);
        widget.append(&subtitle_row);
        Self {
            widget,
            title,
            subtitle_row,
            alert,
            subtitle,
        }
    }

    const fn widget(&self) -> &gtk4::Box {
        &self.widget
    }

    fn show(&self, title: &str, subtitle: &str, alert: bool) {
        self.title.set_label(title);
        self.subtitle.set_label(subtitle);
        self.subtitle_row.set_visible(!subtitle.is_empty());
        self.alert.set_visible(alert);
    }
}
