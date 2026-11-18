//! The git window's frame: a header with the Projects and Diffs switch, a banner while the git
//! module does not answer, toasts, and the two pages.

use std::rc::Rc;

use gtk4::{gdk, prelude::*};
use libadwaita::prelude::*;
use mimux_models::connections::ConfiguredServerPort;

use super::{
    controller::{Controller, Page, Ui},
    diff_page::DiffPage,
    projects_page::ProjectsPage,
};

const STYLESHEET: &str = include_str!("git_window.css");
const DEFAULT_WIDTH: i32 = 1400;
const DEFAULT_HEIGHT: i32 = 900;

pub(crate) struct GitWindow {
    window: libadwaita::ApplicationWindow,
    controller: Rc<Controller>,
}

impl GitWindow {
    pub(crate) fn new(
        application: &libadwaita::Application,
        port: ConfiguredServerPort,
        runtime: tokio::runtime::Handle,
    ) -> Rc<Self> {
        install_stylesheet();
        let window = libadwaita::ApplicationWindow::builder()
            .application(application)
            .title("Mimux Git")
            .default_width(DEFAULT_WIDTH)
            .default_height(DEFAULT_HEIGHT)
            .build();
        window.add_css_class("git-window");
        let controller = Controller::new(port, runtime);

        let projects_button = gtk4::ToggleButton::with_label("Projects");
        let diffs_button = gtk4::ToggleButton::with_label("Diffs");
        diffs_button.set_group(Some(&projects_button));
        projects_button.set_active(true);
        let switch = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        switch.add_css_class("linked");
        switch.append(&projects_button);
        switch.append(&diffs_button);
        let header = libadwaita::HeaderBar::new();
        header.set_title_widget(Some(&switch));
        let banner = libadwaita::Banner::new("");
        banner.set_button_label(Some("Try now"));

        let projects = ProjectsPage::new();
        let diff = DiffPage::new();
        let stack = gtk4::Stack::new();
        stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
        stack.add_named(projects.widget(), Some("projects"));
        stack.add_named(diff.widget(), Some("diff"));
        let view = libadwaita::ToolbarView::new();
        view.add_top_bar(&header);
        view.add_top_bar(&banner);
        view.set_content(Some(&stack));
        let toasts = libadwaita::ToastOverlay::new();
        toasts.set_child(Some(&view));
        window.set_content(Some(&toasts));

        let weak = Rc::downgrade(&controller);
        banner.connect_button_clicked(move |_| {
            if let Some(controller) = weak.upgrade() {
                controller.reconnect_now();
            }
        });
        let weak = Rc::downgrade(&controller);
        projects_button.connect_toggled(move |button| {
            if let Some(controller) = weak.upgrade() {
                show_switched_page(&controller, button.is_active());
            }
        });
        let weak = Rc::downgrade(&controller);
        window.connect_suspended_notify(move |window| {
            if let Some(controller) = weak.upgrade() {
                controller.set_window_visible(!window.is_suspended());
            }
        });
        let weak = Rc::downgrade(&controller);
        window.connect_close_request(move |_| {
            if let Some(controller) = weak.upgrade() {
                controller.close();
            }
            gtk4::glib::Propagation::Proceed
        });

        controller.attach(
            window.upcast_ref(),
            Ui {
                stack,
                banner,
                toasts,
                projects_button,
                projects,
                diff,
            },
        );
        Rc::new(Self { window, controller })
    }

    pub(crate) fn window(&self) -> &libadwaita::ApplicationWindow {
        &self.window
    }

    pub(super) fn controller(&self) -> Rc<Controller> {
        Rc::clone(&self.controller)
    }

    pub(crate) fn shut_down(&self) {
        self.controller.close();
    }
}

fn show_switched_page(controller: &Rc<Controller>, projects_active: bool) {
    let page = if projects_active {
        Page::Projects
    } else {
        Page::Diff
    };
    if controller.page() != page {
        controller.show_page(page);
    }
}

fn install_stylesheet() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(STYLESHEET);
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
