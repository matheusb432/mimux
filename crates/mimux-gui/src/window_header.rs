//! The header bar, which stays put across the window's full width while the Agents sidebar opens
//! below it: the sidebar's toggle at its start, counting the agents that need the owner, then
//! the profile selector and new-tab button. Its middle stays empty, since the shown session's
//! tab names it, unless the connection is in trouble, where an amber dot marks a lost server.

use std::rc::Rc;

use gtk4::prelude::*;

use crate::{profile_selector::ProfileSelector, tab_actions::TabAction, window_view::WindowView};

const PROFILE_PLACEHOLDER: &str = "Profile";

pub(crate) struct WindowHeader {
    bar: libadwaita::HeaderBar,
    notice: ConnectionNotice,
    profile_button: gtk4::MenuButton,
    profile_name: gtk4::Label,
    profile_selector: Rc<ProfileSelector>,
    agents_button: gtk4::ToggleButton,
    agents_count: gtk4::Label,
}

impl WindowHeader {
    /// `select_profile` is the stateful action that selects a profile by id. `selector_opened`
    /// runs as the profile selector opens, and `selector_closed` once it closed, which leaves the
    /// keyboard on its button. `agents_toggled` runs with whether the Agents sidebar should open.
    pub(crate) fn new(
        select_profile: String,
        selector_opened: impl Fn() + 'static,
        selector_closed: impl Fn() + 'static,
        agents_toggled: impl Fn(bool) + 'static,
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
        agents_content.append(&gtk4::Image::from_icon_name("sidebar-show-symbolic"));
        agents_content.append(&agents_count);
        let agents_button = gtk4::ToggleButton::builder()
            .child(&agents_content)
            .tooltip_text("Agents")
            .build();
        agents_button.connect_toggled(move |button| agents_toggled(button.is_active()));
        let notice = ConnectionNotice::new();
        let bar = libadwaita::HeaderBar::new();
        bar.pack_start(&agents_button);
        bar.pack_start(&profile_button);
        bar.pack_start(&new_tab);
        bar.set_title_widget(Some(notice.widget()));
        Self {
            bar,
            notice,
            profile_button,
            profile_name,
            profile_selector,
            agents_button,
            agents_count,
        }
    }

    /// Shows how many agents need the owner, and whether the Agents sidebar is open, without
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

    pub(crate) fn show(&self, view: &WindowView) {
        self.notice
            .show(view.connection_notice.as_deref(), view.server_lost());
        self.profile_name
            .set_label(view.profile_name.as_deref().unwrap_or(PROFILE_PLACEHOLDER));
        self.profile_selector.show(&view.profile_selector);
        self.profile_button
            .set_sensitive(!view.profile_selector.is_empty());
    }
}

/// The header's middle: empty while the connection is fine, else what is wrong, after an amber
/// dot while the server is lost.
struct ConnectionNotice {
    widget: gtk4::Box,
    alert: gtk4::Box,
    label: gtk4::Label,
}

impl ConnectionNotice {
    fn new() -> Self {
        let label = gtk4::Label::builder()
            .single_line_mode(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["header-notice-text"])
            .build();
        let alert = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["header-alert-dot"])
            .build();
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["header-notice"])
            .build();
        widget.append(&alert);
        widget.append(&label);
        Self {
            widget,
            alert,
            label,
        }
    }

    const fn widget(&self) -> &gtk4::Box {
        &self.widget
    }

    fn show(&self, notice: Option<&str>, server_lost: bool) {
        self.label.set_label(notice.unwrap_or_default());
        self.widget.set_visible(notice.is_some());
        self.alert.set_visible(server_lost);
    }
}
