//! Upload feedback, after the MUX-0287 Drop card, tab-row status pick: while files hover over the
//! terminal, the terminal dims under a centered card in the palette's look whose dashed well says
//! where they go, or turns red with why they cannot; a batch's progress and then its result show
//! at the tab row's end and fade.
//!
//! The widgets draw the window shell's [`DropCardView`] and [`UploadStatusView`], and
//! [`drop_target`] forwards a drag over the terminal as [`DragEvent`]s; the shell decides.

use std::{
    cell::{Cell, RefCell},
    f64::consts::{FRAC_PI_2, PI, TAU},
    path::PathBuf,
    rc::Rc,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::window_shell::{
    host_monogram::HostMonograms,
    uploads::{DropCardView, UploadStatusState, UploadStatusView},
};
use mimux_models::rgb_color::RgbColor;

use crate::{
    motion::Motion,
    widget_parts::{HostMarker, MarkedMachine, color_dot, polyline, set_class, stroked_icon},
};

const CARD_WIDTH: i32 = 520;
const CARD_MARGIN: i32 = 16;
const CARD_SPACING_PX: i32 = 10;
const CARD_ICON_PX: i32 = 22;
const CARD_ICON_TILE_PX: i32 = 54;
const PLACE_SPACING_PX: i32 = 8;
const NOTE_WIDTH_CHARS_MAX: i32 = 48;
const STATUS_ICON_PX: i32 = 12;
const STATUS_SPACING_PX: i32 = 9;
const STATUS_WIDTH_CHARS_MAX: i32 = 40;
const METER_WIDTH_PX: i32 = 64;
const METER_HEIGHT_PX: i32 = 4;
const METER_TROUGH_ALPHA: f64 = 0.14;
/// The mockup's accent, which fills the meter.
const METER_FILL: [f64; 3] = [120.0 / 255.0, 174.0 / 255.0, 237.0 / 255.0];

/// What a drag over the terminal does, which the window shell answers with whether the shown
/// terminal takes the files.
#[derive(Debug)]
pub(crate) enum DragEvent {
    Enter,
    Motion,
    /// The toolkit read how many files hover.
    Counted(usize),
    Leave,
    /// The files dropped, by their paths on this machine.
    Drop(Vec<PathBuf>),
}

pub(crate) type DragHandler = Rc<dyn Fn(DragEvent) -> bool>;

/// Takes file drags over the widget it is added to, reading the files while they hover so the
/// card can count them.
pub(crate) fn drop_target(handler: DragHandler) -> gtk4::DropTarget {
    let target = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    target.set_preload(true);
    let enter = Rc::clone(&handler);
    target.connect_enter(move |_, _, _| action(enter(DragEvent::Enter)));
    let motion = Rc::clone(&handler);
    target.connect_motion(move |_, _, _| action(motion(DragEvent::Motion)));
    let counted = Rc::clone(&handler);
    target.connect_value_notify(move |target| {
        if let Some(files) = target.value_as::<gdk::FileList>() {
            counted(DragEvent::Counted(files.files().len()));
        }
    });
    let leave = Rc::clone(&handler);
    target.connect_leave(move |_| {
        leave(DragEvent::Leave);
    });
    target.connect_drop(move |_, value, _, _| {
        let Ok(files) = value.get::<gdk::FileList>() else {
            return false;
        };
        // Only files on this machine have paths to upload or paste.
        let paths = files
            .files()
            .iter()
            .filter_map(gtk4::gio::prelude::FileExt::path)
            .collect();
        handler(DragEvent::Drop(paths))
    });
    target
}

fn action(accepted: bool) -> gdk::DragAction {
    if accepted {
        gdk::DragAction::COPY
    } else {
        gdk::DragAction::empty()
    }
}

/// The scrim and card over the terminal while files hover over it. It lets the pointer through,
/// so the drag stays over the terminal beneath.
pub(crate) struct DropCard {
    layer: gtk4::Box,
    /// Fades the scrim while the card rises.
    motion: Motion,
    well: gtk4::Box,
    upload_icon: gtk4::DrawingArea,
    refused_icon: gtk4::DrawingArea,
    title: gtk4::Label,
    place: gtk4::Box,
    folder: gtk4::Label,
    note: gtk4::Label,
    shown: RefCell<Option<(DropCardView, HostMonograms)>>,
}

impl DropCard {
    pub(crate) fn new() -> Self {
        let upload_icon = stroked_icon(CARD_ICON_TILE_PX, CARD_ICON_PX, upload_arrow);
        let refused_icon = stroked_icon(CARD_ICON_TILE_PX, CARD_ICON_PX, refused_circle);
        for icon in [&upload_icon, &refused_icon] {
            icon.set_halign(gtk4::Align::Center);
            icon.add_css_class("upload-drop-icon");
        }
        let title = gtk4::Label::builder()
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .css_classes(["upload-drop-title"])
            .build();
        let place = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(PLACE_SPACING_PX)
            .halign(gtk4::Align::Center)
            .css_classes(["upload-drop-place"])
            .build();
        let folder = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .halign(gtk4::Align::Center)
            .css_classes(["upload-drop-folder"])
            .build();
        let note = gtk4::Label::builder()
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .max_width_chars(NOTE_WIDTH_CHARS_MAX)
            .css_classes(["upload-drop-note"])
            .build();
        let well = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(CARD_SPACING_PX)
            .css_classes(["upload-drop-well"])
            .build();
        for child in [
            upload_icon.upcast_ref::<gtk4::Widget>(),
            refused_icon.upcast_ref(),
            title.upcast_ref(),
            place.upcast_ref(),
            folder.upcast_ref(),
            note.upcast_ref(),
        ] {
            well.append(child);
        }
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["upload-drop-card"])
            .build();
        card.append(&well);
        let clamp = libadwaita::Clamp::builder()
            .maximum_size(CARD_WIDTH)
            .tightening_threshold(CARD_WIDTH)
            .child(&card)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .margin_start(CARD_MARGIN)
            .margin_end(CARD_MARGIN)
            .build();
        let layer = gtk4::Box::builder()
            .hexpand(true)
            .vexpand(true)
            .can_target(false)
            .css_classes(["upload-drop"])
            .build();
        layer.append(&clamp);
        let motion = Motion::rising_within(&layer, &clamp);
        Self {
            layer,
            motion,
            well,
            upload_icon,
            refused_icon,
            title,
            place,
            folder,
            note,
            shown: RefCell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.layer
    }

    /// Shows `view` over the terminal, or hides the card without one.
    pub(crate) fn show(&self, view: Option<&DropCardView>, monograms: &HostMonograms) {
        let Some(view) = view else {
            self.motion.close();
            self.shown.replace(None);
            return;
        };
        if self
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|(shown, shown_monograms)| shown == view && shown_monograms == monograms)
        {
            return;
        }
        let refused = matches!(view, DropCardView::Refused { .. });
        set_class(&self.well, "refused", refused);
        self.upload_icon.set_visible(!refused);
        self.refused_icon.set_visible(refused);
        while let Some(child) = self.place.first_child() {
            self.place.remove(&child);
        }
        match view {
            DropCardView::Upload {
                title,
                project,
                color,
                host,
                folder,
                note,
            } => {
                self.title.set_label(title);
                self.show_place(project, RgbColor::from(*color), host.as_ref(), monograms);
                self.folder.set_label(folder.as_deref().unwrap_or_default());
                self.folder.set_visible(folder.is_some());
                self.show_note(note);
            }
            DropCardView::Paste { title, note } => {
                self.title.set_label(title);
                self.place.set_visible(false);
                self.folder.set_visible(false);
                self.show_note(note);
            }
            DropCardView::Refused { title, reason } => {
                self.title.set_label(title);
                self.place.set_visible(false);
                self.folder.set_visible(false);
                self.show_note(reason);
            }
        }
        set_class(&self.note, "reason", refused);
        self.motion.open();
        self.shown.replace(Some((view.clone(), monograms.clone())));
    }

    /// The project's color and name, then the machine that stores the files.
    fn show_place(
        &self,
        project: &str,
        color: RgbColor,
        host: Option<&mimux_models::RemoteHost>,
        monograms: &HostMonograms,
    ) {
        let local = glib::host_name();
        let machine = HostMarker::named();
        machine.show(
            host.map_or(MarkedMachine::Local(&local), |host| MarkedMachine::Remote {
                host: host.as_ref(),
                offline: false,
            }),
            monograms,
        );
        self.place.append(&color_dot(color));
        self.place.append(
            &gtk4::Label::builder()
                .label(project)
                .css_classes(["upload-drop-project"])
                .build(),
        );
        self.place.append(&gtk4::Label::new(Some("on")));
        self.place.append(machine.widget());
        self.place.set_visible(true);
    }

    fn show_note(&self, note: &str) {
        self.note.set_label(note);
        self.note.set_visible(!note.is_empty());
    }
}

/// A batch's progress, then its result, before the tab row's new-tab button; a finished one
/// fades once the window clears it, keeping its room until it faded.
pub(crate) struct UploadStatus {
    chip: gtk4::Box,
    motion: Motion,
    upload_icon: gtk4::DrawingArea,
    done_icon: gtk4::DrawingArea,
    failed_icon: gtk4::DrawingArea,
    text: gtk4::Label,
    meter: gtk4::DrawingArea,
    percent: gtk4::Label,
    meter_percent: Rc<Cell<u8>>,
    shown: RefCell<Option<UploadStatusView>>,
}

impl UploadStatus {
    /// `margin_bottom` lines the chip up with the tabs above their underlines.
    pub(crate) fn new(margin_bottom: i32) -> Self {
        let upload_icon = stroked_icon(STATUS_ICON_PX, STATUS_ICON_PX, upload_arrow);
        let done_icon = stroked_icon(STATUS_ICON_PX, STATUS_ICON_PX, check);
        let failed_icon = stroked_icon(STATUS_ICON_PX, STATUS_ICON_PX, refused_circle);
        let text = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(STATUS_WIDTH_CHARS_MAX)
            .build();
        let meter_percent = Rc::new(Cell::new(0));
        let meter = gtk4::DrawingArea::builder()
            .content_width(METER_WIDTH_PX)
            .content_height(METER_HEIGHT_PX)
            .valign(gtk4::Align::Center)
            .build();
        let drawn = Rc::clone(&meter_percent);
        meter.set_draw_func(move |_, context, width, height| {
            draw_meter(context, drawn.get(), f64::from(width), f64::from(height));
        });
        let percent = gtk4::Label::builder()
            .css_classes(["upload-status-percent"])
            .build();
        let chip = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(STATUS_SPACING_PX)
            .valign(gtk4::Align::Center)
            .margin_bottom(margin_bottom)
            .css_classes(["upload-status"])
            .build();
        for child in [
            upload_icon.upcast_ref::<gtk4::Widget>(),
            done_icon.upcast_ref(),
            failed_icon.upcast_ref(),
            text.upcast_ref(),
            meter.upcast_ref(),
            percent.upcast_ref(),
        ] {
            chip.append(child);
        }
        let motion = Motion::rising(&chip);
        Self {
            chip,
            motion,
            upload_icon,
            done_icon,
            failed_icon,
            text,
            meter,
            percent,
            meter_percent,
            shown: RefCell::new(None),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.chip
    }

    /// Shows `view`, or fades the last status out without one.
    pub(crate) fn show(&self, view: Option<&UploadStatusView>) {
        let Some(view) = view else {
            if self.shown.replace(None).is_some() {
                self.motion.close();
            }
            return;
        };
        if self.shown.borrow().as_ref() == Some(view) {
            return;
        }
        let running = match view.state {
            UploadStatusState::Running { percent } => Some(percent),
            UploadStatusState::Succeeded | UploadStatusState::Failed => None,
        };
        self.upload_icon.set_visible(running.is_some());
        self.done_icon
            .set_visible(view.state == UploadStatusState::Succeeded);
        self.failed_icon
            .set_visible(view.state == UploadStatusState::Failed);
        set_class(
            &self.chip,
            "succeeded",
            view.state == UploadStatusState::Succeeded,
        );
        set_class(
            &self.chip,
            "failed",
            view.state == UploadStatusState::Failed,
        );
        self.text.set_label(&view.text);
        let tooltip = match &view.detail {
            Some(detail) => format!("{}\n{detail}", view.text),
            None => view.text.clone(),
        };
        self.chip.set_tooltip_text(Some(&tooltip));
        self.meter.set_visible(running.is_some());
        self.percent.set_visible(running.is_some());
        if let Some(percent) = running {
            self.percent.set_label(&format!("{percent}%"));
            if self.meter_percent.replace(percent) != percent {
                self.meter.queue_draw();
            }
        }
        self.motion.open();
        self.shown.replace(Some(view.clone()));
    }
}

/// A rounded trough filled to `percent` in the accent.
fn draw_meter(context: &gtk4::cairo::Context, percent: u8, width: f64, height: f64) {
    let radius = height / 2.0;
    let bar = |end: f64| {
        context.new_path();
        context.arc(radius, radius, radius, FRAC_PI_2, 3.0 * FRAC_PI_2);
        context.arc(
            (end - radius).max(radius),
            radius,
            radius,
            -FRAC_PI_2,
            FRAC_PI_2,
        );
        context.close_path();
    };
    context.set_source_rgba(1.0, 1.0, 1.0, METER_TROUGH_ALPHA);
    bar(width);
    let filled = width * f64::from(percent.min(100)) / 100.0;
    let drawn = context.fill().and_then(|()| {
        if filled < height {
            return Ok(());
        }
        let [red, green, blue] = METER_FILL;
        context.set_source_rgb(red, green, blue);
        bar(filled);
        context.fill()
    });
    if let Err(error) = drawn {
        eprintln!("drawing the upload meter: {error}");
    }
}

/// The mockup's upload: an arrow rising out of a tray.
fn upload_arrow(context: &gtk4::cairo::Context) {
    polyline(context, &[(8.0, 10.5), (8.0, 2.5)]);
    polyline(context, &[(4.75, 5.75), (8.0, 2.5), (11.25, 5.75)]);
    context.move_to(2.25, 10.5);
    context.line_to(2.25, 12.75);
    context.arc_negative(3.25, 12.75, 1.0, PI, FRAC_PI_2);
    context.line_to(12.75, 13.75);
    context.arc_negative(12.75, 12.75, 1.0, FRAC_PI_2, 0.0);
    context.line_to(13.75, 10.5);
}

/// The mockup's refusal: a circle struck through.
fn refused_circle(context: &gtk4::cairo::Context) {
    context.new_sub_path();
    context.arc(8.0, 8.0, 6.0, 0.0, TAU);
    polyline(context, &[(3.75, 12.25), (12.25, 3.75)]);
}

/// The mockup's check mark.
fn check(context: &gtk4::cairo::Context) {
    polyline(context, &[(3.5, 8.5), (6.5, 11.5), (12.5, 4.5)]);
}
