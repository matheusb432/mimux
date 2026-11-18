//! The header bar, which stays put across the window's full width while the Agents sidebar opens
//! below it: the sidebar's toggle at its start, counting the agents that need the owner, then
//! the profile selector and new-tab button, and the session palette's toggle before the window
//! controls. Its buttons and the window controls are flat icons on the glass, the profile
//! selector a flat label. Its middle stays empty, since the shown session's tab names it, unless
//! the connection is in trouble, where an amber dot marks a lost server.

use std::rc::Rc;

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::profile_selector::ProfileSelectorRow;

use crate::{
    overlay_layer::OverlayLayer, profile_selector::ProfileSelector, tab_actions::TabAction,
    window_view::WindowView,
};

const PROFILE_PLACEHOLDER: &str = "Profile";
/// The style class that makes a header button a flat icon on the glass, as the window controls
/// are, which [the glass light](crate::glass_light) draws.
const HEADER_BUTTON_CSS_CLASS: &str = "header-button";

pub(crate) struct WindowHeader {
    bar: libadwaita::HeaderBar,
    notice: ConnectionNotice,
    profile_button: gtk4::Button,
    profile_name: gtk4::Label,
    profile_selector: Rc<ProfileSelector>,
    agents_button: gtk4::ToggleButton,
    /// The button's `toggled` handler, which reports the owner's toggles.
    agents_toggled: glib::SignalHandlerId,
    agents_count: gtk4::Label,
}

impl WindowHeader {
    /// The profile selector opens on `layer`. `select_profile` is the stateful action that
    /// selects a profile by id. `selector_opened` runs as the profile selector opens, and
    /// `selector_closed` once it closed. `agents_toggled` runs with whether the Agents sidebar
    /// should open.
    pub(crate) fn new(
        layer: &OverlayLayer,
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
        profile_content.append(&gtk4::Image::from_icon_name("pan-down-symbolic"));
        let profile_selector =
            ProfileSelector::new(layer, select_profile, selector_opened, selector_closed);
        let profile_button = gtk4::Button::builder()
            .child(&profile_content)
            .tooltip_text("Profile")
            .sensitive(false)
            .css_classes(["profile-button"])
            .build();
        profile_button.connect_clicked(glib::clone!(
            #[weak]
            profile_selector,
            move |button| profile_selector.open_below(button)
        ));
        let new_tab = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("New tab")
            .action_name(TabAction::New.detailed())
            .css_classes([HEADER_BUTTON_CSS_CLASS])
            .build();
        let palette = gtk4::Button::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Command palette")
            .action_name(TabAction::TogglePalette.detailed())
            .css_classes([HEADER_BUTTON_CSS_CLASS])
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
            .css_classes([HEADER_BUTTON_CSS_CLASS])
            .build();
        let agents_toggled =
            agents_button.connect_toggled(move |button| agents_toggled(button.is_active()));
        let notice = ConnectionNotice::new();
        let bar = libadwaita::HeaderBar::new();
        bar.add_css_class("window-header");
        bar.pack_start(&agents_button);
        bar.pack_start(&profile_button);
        bar.pack_start(&new_tab);
        bar.pack_end(&palette);
        bar.set_title_widget(Some(notice.widget()));
        Self {
            bar,
            notice,
            profile_button,
            profile_name,
            profile_selector,
            agents_button,
            agents_toggled,
            agents_count,
        }
    }

    /// Shows how many agents need the owner, with how many threads wait for review in its tooltip,
    /// and whether the Agents sidebar is open, without reporting a toggle.
    pub(crate) fn show_agents(&self, needing_owner: usize, to_review: usize, open: bool) {
        self.agents_count.set_label(&needing_owner.to_string());
        self.agents_count.set_visible(needing_owner > 0);
        let needing = match needing_owner {
            0 => None,
            1 => Some("1 needs you".to_owned()),
            count => Some(format!("{count} need you")),
        };
        let reviewing = (to_review > 0).then(|| format!("{to_review} to review"));
        let summary: Vec<String> = needing.into_iter().chain(reviewing).collect();
        self.agents_button
            .set_tooltip_text(Some(&if summary.is_empty() {
                "Agents".to_owned()
            } else {
                format!("Agents: {}", summary.join(" · "))
            }));
        if self.agents_button.is_active() != open {
            self.agents_button.block_signal(&self.agents_toggled);
            self.agents_button.set_active(open);
            self.agents_button.unblock_signal(&self.agents_toggled);
        }
    }

    pub(crate) const fn widget(&self) -> &libadwaita::HeaderBar {
        &self.bar
    }

    pub(crate) fn show(&self, view: &WindowView) {
        self.notice
            .show(view.connection_notice.as_deref(), view.server_lost);
        self.show_profiles(view.profile_name.as_deref(), &view.profile_selector);
    }

    /// Names the profile in use, `name`, and lists `rows` in the profile selector.
    pub(crate) fn show_profiles(&self, name: Option<&str>, rows: &[ProfileSelectorRow]) {
        self.profile_name
            .set_label(name.unwrap_or(PROFILE_PLACEHOLDER));
        self.profile_selector.show(rows);
        self.profile_button.set_sensitive(!rows.is_empty());
    }

    /// Opens the profile selector, as clicking its button does.
    pub(crate) fn open_profile_selector(&self) {
        self.profile_selector.open_below(&self.profile_button);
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
