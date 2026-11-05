//! A waiting app item's row in the needs-you shelf, such as a Heron round waiting for picks: its
//! project's icon, its title, the app's mark and how long it has waited, then its detail. Clicking
//! it anywhere asks the app to show it in the app's own window; the row says why when it did not.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::window_shell::agents::app_items::AppItemRowView;
use mimux_models::apps::{AppId, items::AppIcon};

use super::{
    AgentsPanelCommand, AgentsPanelHandler, MAKER_MARK_PX, PROJECT_ICON_PX, RowFrame, line_label,
};
use crate::project_icon::ProjectIconImage;

/// The mark an app without a usable icon wears.
const APP_MARK_FALLBACK_ICON: &str = "application-x-executable-symbolic";

/// Each app's mark, decoded once for every row that shows it and again only when the app serves
/// another icon.
#[derive(Default)]
pub(super) struct AppMarks {
    decoded: RefCell<HashMap<AppId, (AppIcon, Option<gdk::Texture>)>>,
}

impl AppMarks {
    fn texture(&self, app: &AppId, icon: &AppIcon) -> Option<gdk::Texture> {
        let mut decoded = self.decoded.borrow_mut();
        if let Some((shown, texture)) = decoded.get(app)
            && shown == icon
        {
            return texture.clone();
        }
        // An SVG draws as an image, so its scripts never run.
        let texture = gdk::Texture::from_bytes(&glib::Bytes::from(icon.bytes()))
            .inspect_err(|error| tracing::warn!(%app, %error, "drawing an app's mark failed"))
            .ok();
        decoded.insert(app.clone(), (icon.clone(), texture.clone()));
        texture
    }
}

/// One waiting item's row, which keeps its widgets while the item waits.
pub(super) struct AppItemRow {
    frame: RowFrame,
    project: ProjectIconImage,
    title: gtk4::Label,
    app_mark: gtk4::Image,
    elapsed: gtk4::Label,
    detail: gtk4::Label,
    notice: gtk4::Label,
    hint: gtk4::Label,
    view: RefCell<Option<AppItemRowView>>,
}

impl AppItemRow {
    pub(super) fn new(handler: &AgentsPanelHandler) -> Rc<Self> {
        let project = ProjectIconImage::new(PROJECT_ICON_PX);
        project.widget().add_css_class("agent-mark");
        project.widget().set_valign(gtk4::Align::Start);
        let title = line_label("agent-session");
        title.set_hexpand(true);
        let app_mark = gtk4::Image::builder()
            .pixel_size(MAKER_MARK_PX)
            .valign(gtk4::Align::Center)
            .css_classes(["app-item-mark"])
            .build();
        let elapsed = gtk4::Label::builder()
            .css_classes(["agent-elapsed"])
            .build();
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        top.append(&title);
        top.append(&app_mark);
        top.append(&elapsed);
        let detail = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .xalign(0.0)
            .css_classes(["agent-ask-detail"])
            .build();
        let notice = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agent-notice"])
            .build();
        let hint = line_label("agent-answer-hint");
        let lines = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .build();
        lines.append(&top);
        lines.append(&detail);
        lines.append(&notice);
        lines.append(&hint);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["agent-row", "needs", "waiting", "app-item-row"])
            .build();
        root.append(project.widget());
        root.append(&lines);
        let row = Rc::new(Self {
            frame: RowFrame::new(root),
            project,
            title,
            app_mark,
            elapsed,
            detail,
            notice,
            hint,
            view: RefCell::default(),
        });
        row.connect(handler);
        row
    }

    fn connect(self: &Rc<Self>, handler: &AgentsPanelHandler) {
        let click = gtk4::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .build();
        let row = Rc::downgrade(self);
        let handler = handler.clone();
        click.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let Some(view) = row.upgrade().and_then(|row| row.view.borrow().clone()) else {
                return;
            };
            handler(AgentsPanelCommand::Reveal {
                item: view.key,
                link: view.link,
            });
        });
        self.frame.root.add_controller(click);
    }

    pub(super) fn widget(&self) -> &gtk4::Revealer {
        &self.frame.revealer
    }

    pub(super) fn place(
        &self,
        container: &gtk4::Box,
        previous: Option<&gtk4::Widget>,
        animate: bool,
    ) {
        self.frame.place(container, previous, animate);
    }

    pub(super) fn leave(&self, animate: bool) {
        self.frame.leave(animate);
    }

    /// Draws `view`, leaving what did not change alone so the pointer keeps its tooltip.
    pub(super) fn show(&self, view: &AppItemRowView, marks: &AppMarks) {
        if self.view.borrow().as_ref() == Some(view) {
            return;
        }
        self.project
            .show(view.appearance.icon(), view.appearance.color());
        self.title.set_label(&view.title);
        self.title.set_tooltip_text(Some(&view.title));
        let texture = view
            .icon
            .as_ref()
            .and_then(|icon| marks.texture(&view.key.app, icon));
        match texture {
            Some(texture) => self.app_mark.set_paintable(Some(&texture)),
            None => self.app_mark.set_icon_name(Some(APP_MARK_FALLBACK_ICON)),
        }
        self.app_mark.set_tooltip_text(Some(&view.app_name));
        self.elapsed.set_label(&view.elapsed);
        self.elapsed.set_visible(!view.elapsed.is_empty());
        self.detail.set_label(&view.detail);
        self.detail.set_tooltip_text(Some(&view.detail));
        self.detail.set_visible(!view.detail.is_empty());
        self.notice
            .set_label(view.notice.as_deref().unwrap_or_default());
        self.notice.set_visible(view.notice.is_some());
        self.hint.set_label(&format!("Show in {}", view.app_name));
        self.view.replace(Some(view.clone()));
    }
}
