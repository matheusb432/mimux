//! The header bar, which stays put across the window's full width while the Agents sidebar opens
//! below it: the sidebar's toggle at its start, counting the agents that need the owner, then
//! the profile selector and new-tab button, and the session palette's and Branches panel's toggles
//! before the window controls. Its buttons and the window controls are flat icons on the glass, the
//! profile selector a flat label. Connection notices take precedence over the controls for
//! visiting waiting agents in the middle.

use std::rc::Rc;

use gtk4::{glib, prelude::*};
use mimux_gui::{
    keybindings::{Keybindings, WindowAction},
    window_shell::{
        agents::tour::{AgentTourCommand, AgentTourView},
        profile_selector::ProfileSelectorRow,
    },
};

use crate::{
    appearance_icon::AppearanceIconImage, overlay_layer::OverlayLayer,
    profile_selector::ProfileSelector, tab_actions::TabAction, window_view::WindowView,
};

const PROFILE_PLACEHOLDER: &str = "Profile";
const PROFILE_ICON_PX: i32 = 16;
/// The style class that makes a header button a flat icon on the glass, as the window controls
/// are, which [the glass light](crate::glass_light) draws.
const HEADER_BUTTON_CSS_CLASS: &str = "header-button";
const NEW_TAB_TOOLTIP: &str = "New tab";
const PALETTE_TOOLTIP: &str = "Command palette";
const BRANCHES_TOOLTIP: &str = "Branches";

pub(crate) struct WindowHeader {
    bar: libadwaita::HeaderBar,
    notice: ConnectionNotice,
    pub(crate) tour: AgentTourControls,
    profile_button: gtk4::Button,
    /// Hidden until the window knows its profile.
    profile_icon: AppearanceIconImage,
    profile_name: gtk4::Label,
    profile_selector: Rc<ProfileSelector>,
    new_tab_button: gtk4::Button,
    palette_button: gtk4::Button,
    agents_button: gtk4::ToggleButton,
    /// The button's `toggled` handler, which reports the owner's toggles.
    agents_toggled: glib::SignalHandlerId,
    agents_count: gtk4::Label,
    branches_button: gtk4::ToggleButton,
    branches_toggled: glib::SignalHandlerId,
}

/// What the header's panel toggles report: each runs with whether its panel should open.
pub(crate) struct HeaderPanelToggles {
    pub(crate) agents: Box<dyn Fn(bool)>,
    pub(crate) branches: Box<dyn Fn(bool)>,
}

impl HeaderPanelToggles {
    /// Toggles that do nothing, for a header no window follows, as the scenes draw.
    pub(crate) fn ignored() -> Self {
        Self {
            agents: Box::new(|_| {}),
            branches: Box::new(|_| {}),
        }
    }
}

impl WindowHeader {
    /// The profile selector opens on `layer`. `select_profile` is the stateful action that
    /// selects a profile by id. `selector_opened` runs as the profile selector opens, and
    /// `selector_closed` once it closed. `toggles` hear the Agents and Branches buttons.
    pub(crate) fn new(
        layer: &OverlayLayer,
        select_profile: String,
        selector_opened: impl Fn() + 'static,
        selector_closed: impl Fn() + 'static,
        toggles: HeaderPanelToggles,
    ) -> Self {
        let profile_name = gtk4::Label::new(Some(PROFILE_PLACEHOLDER));
        let profile_content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        let profile_icon = AppearanceIconImage::new(PROFILE_ICON_PX);
        profile_icon.widget().set_visible(false);
        profile_content.append(profile_icon.widget());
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
        let new_tab_button = gtk4::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(NEW_TAB_TOOLTIP)
            .action_name(TabAction::New.detailed())
            .css_classes([HEADER_BUTTON_CSS_CLASS])
            .build();
        let palette_button = gtk4::Button::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text(PALETTE_TOOLTIP)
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
        let HeaderPanelToggles {
            agents: agents_toggled,
            branches: branches_toggled,
        } = toggles;
        let agents_toggled =
            agents_button.connect_toggled(move |button| agents_toggled(button.is_active()));
        let branches_button = gtk4::ToggleButton::builder()
            .icon_name("sidebar-show-right-symbolic")
            .tooltip_text(BRANCHES_TOOLTIP)
            .css_classes([HEADER_BUTTON_CSS_CLASS])
            .build();
        let branches_toggled =
            branches_button.connect_toggled(move |button| branches_toggled(button.is_active()));
        let notice = ConnectionNotice::new();
        let tour = AgentTourControls::new();
        let center = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        center.set_valign(gtk4::Align::Center);
        center.append(notice.widget());
        center.append(&tour.back);
        center.append(&tour.position);
        center.append(&tour.next);
        let bar = libadwaita::HeaderBar::new();
        bar.add_css_class("window-header");
        bar.pack_start(&agents_button);
        bar.pack_start(&profile_button);
        bar.pack_start(&new_tab_button);
        bar.pack_end(&branches_button);
        bar.pack_end(&palette_button);
        bar.set_title_widget(Some(&center));
        Self {
            bar,
            notice,
            tour,
            profile_button,
            profile_icon,
            profile_name,
            profile_selector,
            new_tab_button,
            palette_button,
            agents_button,
            agents_toggled,
            agents_count,
            branches_button,
            branches_toggled,
        }
    }

    /// Names the keys that do what each button does in its tooltip.
    pub(crate) fn show_shortcuts(&self, keybindings: &Keybindings) {
        let named = |tooltip: &str, action| {
            keybindings.shortcut_label(action).map_or_else(
                || tooltip.to_owned(),
                |shortcut| format!("{tooltip} ({shortcut})"),
            )
        };
        self.new_tab_button
            .set_tooltip_text(Some(&named(NEW_TAB_TOOLTIP, WindowAction::OpenPalette)));
        self.palette_button
            .set_tooltip_text(Some(&named(PALETTE_TOOLTIP, WindowAction::TogglePalette)));
        self.branches_button.set_tooltip_text(Some(&named(
            BRANCHES_TOOLTIP,
            WindowAction::ToggleBranchesPanel,
        )));
    }

    /// Shows whether the Branches panel is open, without reporting a toggle.
    pub(crate) fn show_branches(&self, open: bool) {
        if self.branches_button.is_active() != open {
            self.branches_button.block_signal(&self.branches_toggled);
            self.branches_button.set_active(open);
            self.branches_button.unblock_signal(&self.branches_toggled);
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
        self.show_profiles(&view.profile_selector);
    }

    /// Names the profile in use beside its icon, and lists `rows` in the profile selector.
    pub(crate) fn show_profiles(&self, rows: &[ProfileSelectorRow]) {
        let in_use = rows.iter().find(|row| row.in_use);
        self.profile_name
            .set_label(in_use.map_or(PROFILE_PLACEHOLDER, |row| &row.name));
        self.profile_icon.widget().set_visible(in_use.is_some());
        if let Some(row) = in_use {
            self.profile_icon.show_profile(row.appearance);
        }
        self.profile_selector.show(rows);
        self.profile_button.set_sensitive(!rows.is_empty());
    }

    /// Opens the profile selector, as clicking its button does.
    pub(crate) fn open_profile_selector(&self) {
        self.profile_selector.open_below(&self.profile_button);
    }
}

pub(crate) struct AgentTourControls {
    back: gtk4::Button,
    back_label: gtk4::Label,
    position: gtk4::Label,
    next: gtk4::Button,
}

impl AgentTourControls {
    fn new() -> Self {
        let back_label = gtk4::Label::builder()
            .single_line_mode(true)
            .max_width_chars(28)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let back = gtk4::Button::builder()
            .child(&back_label)
            .focus_on_click(false)
            .visible(false)
            .css_classes([HEADER_BUTTON_CSS_CLASS])
            .build();
        let position = gtk4::Label::builder()
            .css_classes(["dim-label"])
            .visible(false)
            .build();
        let next = gtk4::Button::builder()
            .label("Next →")
            .focus_on_click(false)
            .visible(false)
            .css_classes([HEADER_BUTTON_CSS_CLASS])
            .build();
        Self {
            back,
            back_label,
            position,
            next,
        }
    }

    pub(crate) fn connect(&self, handle: impl Fn(AgentTourCommand) + 'static) {
        let handle = Rc::new(handle);
        for (button, command) in [
            (&self.back, AgentTourCommand::Back),
            (&self.next, AgentTourCommand::Next),
        ] {
            let handle = Rc::clone(&handle);
            button.connect_clicked(move |_| handle(command));
        }
    }

    pub(crate) fn show(&self, tour: Option<&AgentTourView>) {
        self.back.set_visible(tour.is_some());
        let next = tour.and_then(|tour| tour.next.as_ref());
        self.next.set_visible(next.is_some());
        let position = tour.filter(|tour| tour.next.is_some()).and_then(|tour| {
            tour.position
                .map(|position| format!("{position}/{}", tour.count))
        });
        self.position.set_visible(position.is_some());
        if let Some(position) = position {
            self.position.set_label(&position);
        }
        if let Some(tour) = tour {
            let label = format!("← Back to {}", tour.origin);
            self.back_label.set_label(&label);
            self.back.set_tooltip_text(Some(&label));
        }
        if let Some(next) = next {
            self.next.set_tooltip_text(Some(&format!("Next: {next}")));
        }
    }
}

/// What is wrong with the connection, after an amber dot while the server is lost.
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
