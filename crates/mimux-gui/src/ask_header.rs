//! The Ask window's header bar, naming the conversation it shows, such as `ask · Mimux`, above
//! what the window waits on, such as the conversation's start, between GNOME's configured window
//! buttons, in the colors of the session window's header and with its flat buttons.

pub(crate) struct AskHeaderBar {
    bar: libadwaita::HeaderBar,
    title: libadwaita::WindowTitle,
}

impl AskHeaderBar {
    pub(crate) fn new() -> Self {
        let title = libadwaita::WindowTitle::new("", "");
        let bar = libadwaita::HeaderBar::builder()
            .title_widget(&title)
            .css_classes(["window-header", "ask-header"])
            .build();
        Self { bar, title }
    }

    pub(crate) const fn widget(&self) -> &libadwaita::HeaderBar {
        &self.bar
    }

    /// Names the shown conversation by `label`, or nothing while none shows, above `activity`,
    /// which is empty while the window waits on nothing.
    pub(crate) fn show(&self, label: &str, activity: &str) {
        if self.title.title() != label {
            self.title.set_title(label);
        }
        if self.title.subtitle() != activity {
            self.title.set_subtitle(activity);
        }
    }
}
