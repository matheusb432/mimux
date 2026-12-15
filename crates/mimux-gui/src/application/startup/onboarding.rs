//! One decision at a time, with the server's next reply choosing the next step.

use std::rc::Rc;

use gtk4::prelude::*;
use mimux_models::TerminalMultiplexer::{HerdrCore, Tmux};

use crate::server_check::{Action, Setup};

pub(super) struct Panel {
    pub(super) card: gtk4::Box,
    actions: gtk4::Box,
    notice: gtk4::Label,
}

impl Panel {
    pub(super) fn new(setup: Setup, request: impl Fn(Action) + 'static) -> Self {
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(14)
            .valign(gtk4::Align::Center)
            .margin_start(32)
            .margin_end(32)
            .margin_top(24)
            .margin_bottom(24)
            .css_classes(["lost-server-panel"])
            .build();
        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let request = Rc::new(request);
        let add = |label: &str, action| {
            let button = gtk4::Button::with_label(label);
            button.add_css_class("lost-server-button");
            if actions.first_child().is_none() {
                button.add_css_class("retry");
            }
            let request = Rc::clone(&request);
            button.connect_clicked(move |_| request(action));
            actions.append(&button);
        };
        let (title, explanation) = match setup {
            Setup::ChooseLifecycle => {
                add("Use tmux", Action::Use(Tmux));
                add("Use herdr-core", Action::Use(HerdrCore));
                (
                    "Keep terminal sessions running",
                    "Choose tmux or herdr-core (hc) to keep sessions running across server \
                     restarts and track agents. Mimux shares your usual tmux server, so you’ll \
                     see your tmux sessions here and Mimux sessions in tmux ls. This choice \
                     takes effect the next time the server starts."
                        .to_owned(),
                )
            }
            Setup::Restart(mux) => {
                add("Restart server", Action::Restart(mux));
                (
                    "Restart the Mimux server?",
                    format!(
                        "Mimux will use {} at its next start. Restarting ends open direct \
                         shells and disconnects clients. Save your work first. If you started \
                         this server manually, restart it yourself and choose Check again.",
                        mux.as_str()
                    ),
                )
            }
            Setup::Profile => {
                add("Create profile", Action::CreateProfile);
                (
                    "Set up your first profile",
                    "A profile groups projects and remembers open tabs. Mimux will create a \
                     profile named Default or use the first existing profile. You can edit it \
                     later in the session window."
                        .to_owned(),
                )
            }
        };
        add("Check again", Action::Check);
        let notice = text("", "lost-server-notice");
        notice.set_visible(false);
        notice.set_selectable(true);
        card.append(&text(title, "lost-server-title"));
        card.append(&text(&explanation, "lost-server-explanation"));
        card.append(&actions);
        card.append(&notice);
        Self {
            card,
            actions,
            notice,
        }
    }

    pub(super) fn busy(&self, action: Action) {
        self.actions.set_sensitive(false);
        self.notice.remove_css_class("failure");
        self.notice.set_label(match action {
            Action::Check => "Checking the server…",
            Action::Use(_) => "Saving your choice…",
            Action::Restart(_) => "Restarting the server…",
            Action::CreateProfile => "Setting up the profile…",
        });
        self.notice.set_visible(true);
    }

    pub(super) fn failed(&self, error: &anyhow::Error) {
        self.actions.set_sensitive(true);
        self.notice.add_css_class("failure");
        self.notice.set_label(&format!("{error:#}"));
        self.notice.set_visible(true);
    }
}

fn text(label: &str, class: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(label)
        .css_classes([class])
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .xalign(0.0)
        .build()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    #[ignore = "requires GTK on a private display"]
    fn onboarding_buttons_request_one_step_at_a_time() {
        libadwaita::init().unwrap();
        let window = gtk4::Window::new();
        for (setup, actions) in [
            (
                Setup::ChooseLifecycle,
                vec![
                    ("Use tmux", Action::Use(Tmux)),
                    ("Use herdr-core", Action::Use(HerdrCore)),
                ],
            ),
            (
                Setup::Restart(Tmux),
                vec![("Restart server", Action::Restart(Tmux))],
            ),
            (
                Setup::Profile,
                vec![("Create profile", Action::CreateProfile)],
            ),
        ] {
            let requested = Rc::new(Cell::new(None));
            let received = Rc::clone(&requested);
            let panel = Panel::new(setup, move |action| received.set(Some(action)));
            window.set_child(Some(&panel.card));
            window.present();
            assert_eq!(requested.get(), None);
            for (label, action) in actions.into_iter().chain([("Check again", Action::Check)]) {
                let button =
                    std::iter::successors(panel.actions.first_child(), WidgetExt::next_sibling)
                        .filter_map(|child| child.downcast::<gtk4::Button>().ok())
                        .find(|button| button.label().as_deref() == Some(label))
                        .unwrap();
                button.emit_clicked();
                assert_eq!(requested.take(), Some(action));
                panel.busy(action);
                assert!(!button.is_sensitive());
                panel.failed(&anyhow::anyhow!("Service unavailable"));
                assert!(button.is_sensitive());
                assert!(panel.notice.text().contains("Service unavailable"));
            }
        }
        window.close();
    }
}
