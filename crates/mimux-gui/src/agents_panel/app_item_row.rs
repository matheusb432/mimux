//! A waiting app item's card in the needs-you zone, such as an app's round waiting for picks: its
//! project's icon, its title, the app's mark and how long it has waited, then its detail. Clicking
//! it anywhere asks the app to show it in the app's own window; the row says why when it did not.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::window_shell::agents::app_items::AppItemRowView;
use mimux_models::apps::{AppId, items::AppIcon};

use super::{
    AgentsPanelCommand, AgentsPanelHandler, MAKER_MARK_PX, PROJECT_ICON_PX, RowColumn, RowFrame,
    ask_detail_label, line_label, notice_label, show_text,
};
use crate::{appearance_icon::AppearanceIconImage, input_activation};

/// The mark an app without a usable icon wears.
const APP_MARK_FALLBACK_ICON: &str = "application-x-executable-symbolic";
/// The most lines an item's detail shows; its tooltip holds the rest.
const DETAIL_LINES_MAX: i32 = 2;

/// The apps' decoded marks while their items are visible, shared by rows from the same app.
#[derive(Default)]
pub(super) struct AppMarks {
    decoded: RefCell<HashMap<AppId, (AppIcon, Option<gdk::Texture>)>>,
}

impl AppMarks {
    pub(super) fn retain(&self, apps: &HashSet<&AppId>) {
        self.decoded
            .borrow_mut()
            .retain(|app, _| apps.contains(app));
    }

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
    project: AppearanceIconImage,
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
        let project = AppearanceIconImage::new(PROJECT_ICON_PX);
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
        let detail = ask_detail_label(DETAIL_LINES_MAX);
        let notice = notice_label();
        let hint = line_label("app-item-hint");
        let frame = RowFrame::new(
            project.widget().upcast_ref(),
            &[
                top.upcast_ref(),
                detail.upcast_ref(),
                notice.upcast_ref(),
                hint.upcast_ref(),
            ],
            &["zone-needs", "waiting", "app-item-row"],
        );
        let row = Rc::new(Self {
            frame,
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
            let command = row.upgrade().and_then(|row| {
                row.view
                    .borrow()
                    .as_ref()
                    .map(|view| AgentsPanelCommand::Reveal {
                        item: view.key.clone(),
                        link: view.link.clone(),
                        activation_token: input_activation::app_activation_token(
                            &row.frame.root.display(),
                        ),
                    })
            });
            let Some(command) = command else {
                return;
            };
            handler(command);
        });
        self.frame.root.add_controller(click);
    }

    pub(super) fn widget(&self) -> &gtk4::Box {
        &self.frame.root
    }

    pub(super) fn place(
        &self,
        container: &RowColumn,
        previous: Option<&gtk4::Widget>,
        animate: bool,
    ) {
        self.frame.place(container, previous, animate);
    }

    pub(super) fn leave(&self) {
        self.frame.leave();
    }

    /// Draws `view`, leaving what did not change alone so the pointer keeps its tooltip.
    pub(super) fn show(&self, view: &AppItemRowView, marks: &AppMarks) {
        if let Some(drawn) = self.view.borrow_mut().as_mut() {
            if drawn.elapsed != view.elapsed {
                self.elapsed.set_label(&view.elapsed);
                self.elapsed.set_visible(!view.elapsed.is_empty());
                drawn.elapsed.clone_from(&view.elapsed);
            }
            if drawn == view {
                return;
            }
        }
        self.project
            .show_project(view.appearance.icon(), view.appearance.color());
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
        show_text(&self.notice, view.notice.as_deref());
        self.hint.set_label(&format!("Show in {}", view.app_name));
        self.view.replace(Some(view.clone()));
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::apps::items::AppIconFormat;

    use super::*;

    #[test]
    fn decoded_marks_follow_the_apps_with_visible_items() {
        let marks = AppMarks::default();
        let icon = AppIcon::try_new(
            AppIconFormat::Svg,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"><circle cx="6" cy="6" r="4"/></svg>"#.to_vec(),
        )
        .unwrap();
        let active = AppId::try_new("active-fixture".to_owned()).unwrap();
        let texture = marks.texture(&active, &icon).unwrap();
        for index in 0..20 {
            let departed = AppId::try_new(format!("departed-fixture-{index}")).unwrap();
            marks.texture(&departed, &icon).unwrap();
            marks.retain(&HashSet::from([&active]));
            assert_eq!(marks.decoded.borrow().len(), 1);
            assert_eq!(marks.texture(&active, &icon), Some(texture.clone()));
        }
        marks.retain(&HashSet::new());
        assert!(marks.decoded.borrow().is_empty());
    }
}
