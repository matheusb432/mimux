//! The preset colors as a row of discs, with a field for another color where the look takes one.
//! Arrows move between the discs, Enter or a click picks one, and the field's color is picked once
//! its text names a whole one.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gtk4::{glib, graphene, prelude::*};
use mimux_models::rgb_color::{RgbColor, preset_color::PresetColor};

use crate::{
    snapshot_area::{SnapshotArea, append_disc, append_rounded_color, opaque_rgba},
    widget_parts::set_class,
};

const DISC_PX: i32 = 22;
/// Between a disc and the ring around the chosen one.
const DISC_INSET_PX: f32 = 2.0;
const STRIKE_WIDTH_PX: f32 = 2.0;
/// `#rrggbb`, with room for the space around a pasted one.
const HEX_CHARS_MAX: i32 = 16;

/// Which colors a look takes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SwatchColors {
    Presets,
    /// The presets and any other color, in a field after them.
    PresetsAndCustom,
}

pub(crate) struct ColorSwatches {
    root: gtk4::Box,
    swatches: Vec<(PresetColor, gtk4::Button)>,
    custom: Option<CustomColor>,
    selected: Cell<Option<RgbColor>>,
    picked: Box<dyn Fn(RgbColor)>,
}

struct CustomColor {
    field: gtk4::Box,
    entry: gtk4::Entry,
    disc: SnapshotArea,
    /// What the field's disc shows.
    color: Rc<Cell<Option<RgbColor>>>,
}

impl ColorSwatches {
    /// Swatches that tell `picked` each color the owner picks.
    pub(crate) fn new(colors: SwatchColors, picked: impl Fn(RgbColor) + 'static) -> Rc<Self> {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .accessible_role(gtk4::AccessibleRole::Group)
            .build();
        root.update_property(&[gtk4::accessible::Property::Label("Color")]);
        let swatches: Vec<_> = PresetColor::ALL
            .into_iter()
            .map(|preset| (preset, swatch_button(preset)))
            .collect();
        for (_, button) in &swatches {
            root.append(button);
        }
        let custom = match colors {
            SwatchColors::Presets => None,
            SwatchColors::PresetsAndCustom => Some(CustomColor::new()),
        };
        if let Some(custom) = &custom {
            root.append(&custom.field);
        }
        let row = Rc::new(Self {
            root,
            swatches,
            custom,
            selected: Cell::new(None),
            picked: Box::new(picked),
        });
        row.connect();
        row
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Marks `selected`, in the field when it is no preset; a preset in `taken` shows who uses it
    /// with the look's icon and cannot be picked.
    pub(crate) fn show(&self, selected: RgbColor, taken: &HashMap<PresetColor, String>) {
        let typing = self.text_edited();
        self.selected.set(Some(selected));
        for (preset, button) in &self.swatches {
            let taken_by = taken.get(preset);
            let chosen = preset.rgb() == selected;
            set_class(button, "selected", chosen);
            set_class(button, "taken", taken_by.is_some());
            button.set_sensitive(taken_by.is_none());
            let name = taken_by.map_or_else(
                || preset_name(*preset).to_owned(),
                |taken_by| format!("{}, used by {taken_by}", preset_name(*preset)),
            );
            button.set_tooltip_text(Some(&name));
            button.update_property(&[gtk4::accessible::Property::Label(&name)]);
            button.update_state(&[gtk4::accessible::State::Selected(Some(chosen))]);
        }
        if let Some(custom) = &self.custom {
            custom.show(&custom_text(Some(selected)), typing);
        }
    }

    /// Whether the focused color field holds text the row did not write, which the field can undo.
    pub(crate) fn text_edited(&self) -> bool {
        self.custom.as_ref().is_some_and(|custom| {
            custom.has_focus() && custom.entry.text() != custom_text(self.selected.get())
        })
    }

    fn connect(self: &Rc<Self>) {
        for (preset, button) in &self.swatches {
            let color = preset.rgb();
            button.connect_clicked(glib::clone!(
                #[weak(rename_to = row)]
                self,
                move |_| (row.picked)(color)
            ));
        }
        let Some(custom) = &self.custom else {
            return;
        };
        custom.entry.connect_changed(glib::clone!(
            #[weak(rename_to = row)]
            self,
            move |_| row.pick_custom()
        ));
        custom.entry.connect_activate(glib::clone!(
            #[weak(rename_to = row)]
            self,
            move |_| row.mark_invalid()
        ));
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[weak(rename_to = row)]
            self,
            move |_| row.mark_invalid()
        ));
        custom.entry.add_controller(focus);
    }

    /// Shows the color the field's text names beside it, and picks it unless the look has it
    /// already.
    fn pick_custom(&self) {
        let Some(custom) = &self.custom else {
            return;
        };
        let color = typed_color(&custom.entry.text());
        custom.color.set(color);
        custom.disc.queue_draw();
        set_class(&custom.field, "invalid", false);
        if let Some(color) = color
            && self.selected.get() != Some(color)
        {
            (self.picked)(color);
        }
    }

    /// Marks the field while its text, which the owner is done typing, names no color.
    fn mark_invalid(&self) {
        let Some(custom) = &self.custom else {
            return;
        };
        let text = custom.entry.text();
        let invalid = !text.trim().is_empty() && typed_color(&text).is_none();
        set_class(&custom.field, "invalid", invalid);
    }
}

impl CustomColor {
    fn new() -> Self {
        let color = Rc::new(Cell::new(None));
        let shown = Rc::clone(&color);
        let disc = SnapshotArea::new(DISC_PX / 2, DISC_PX / 2, move |snapshot, size, _| {
            if let Some(color) = shown.get() {
                append_centered_disc(snapshot, size, color);
            }
        });
        disc.set_valign(gtk4::Align::Center);
        let entry = gtk4::Entry::builder()
            .placeholder_text("#rrggbb")
            .max_length(HEX_CHARS_MAX)
            .width_chars(8)
            .max_width_chars(8)
            .has_frame(false)
            .css_classes(["look-hex-entry"])
            .build();
        entry.update_property(&[gtk4::accessible::Property::Label("Another color")]);
        let field = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .margin_start(8)
            .valign(gtk4::Align::Center)
            .tooltip_text("Another color, such as #4fc1b0")
            .css_classes(["look-hex"])
            .build();
        field.append(&disc);
        field.append(&entry);
        Self {
            field,
            entry,
            disc,
            color,
        }
    }

    /// Writes the look's color into the field, or empties it for none, unless the owner is
    /// `typing` there.
    fn show(&self, text: &str, typing: bool) {
        set_class(&self.field, "selected", !text.is_empty());
        if !typing && self.entry.text() != text {
            self.entry.set_text(text);
            self.entry.set_position(-1);
        }
    }

    fn has_focus(&self) -> bool {
        self.entry
            .state_flags()
            .contains(gtk4::StateFlags::FOCUS_WITHIN)
    }
}

/// What the field holds for a look's color: nothing for a preset, which the discs show.
fn custom_text(color: Option<RgbColor>) -> String {
    color
        .filter(|color| PresetColor::try_from(*color).is_err())
        .map_or_else(String::new, |color| color.to_string())
}

/// The color `text` names as `#rrggbb`, whose `#` may be left out.
fn typed_color(text: &str) -> Option<RgbColor> {
    let text = text.trim();
    RgbColor::try_new(text)
        .or_else(|_| RgbColor::try_new(&format!("#{text}")))
        .ok()
}

fn swatch_button(preset: PresetColor) -> gtk4::Button {
    let color = preset.rgb();
    let disc = SnapshotArea::new(DISC_PX, DISC_PX, move |snapshot, size, _| {
        append_centered_disc(snapshot, size, color);
    });
    let strike = SnapshotArea::new(DISC_PX, DISC_PX, append_strike);
    strike.add_css_class("color-swatch-strike");
    strike.set_can_target(false);
    let face = gtk4::Overlay::builder().child(&disc).build();
    face.add_overlay(&strike);
    gtk4::Button::builder()
        .child(&face)
        .valign(gtk4::Align::Center)
        .css_classes(["color-swatch"])
        .build()
}

fn append_centered_disc(snapshot: &gtk4::Snapshot, size: graphene::Size, color: RgbColor) {
    let radius = size.width().min(size.height()) / 2.0;
    append_disc(
        snapshot,
        graphene::Point::new(size.width() / 2.0, size.height() / 2.0),
        radius - DISC_INSET_PX / 2.0,
        &opaque_rgba(color),
    );
}

/// A line across the disc, which the stylesheet shows on a taken one.
fn append_strike(snapshot: &gtk4::Snapshot, size: graphene::Size, color: &gtk4::gdk::RGBA) {
    snapshot.save();
    snapshot.translate(&graphene::Point::new(
        size.width() / 2.0,
        size.height() / 2.0,
    ));
    snapshot.rotate(-45.0);
    append_rounded_color(
        snapshot,
        graphene::Rect::new(
            -size.width() / 2.0,
            -STRIKE_WIDTH_PX / 2.0,
            size.width(),
            STRIKE_WIDTH_PX,
        ),
        STRIKE_WIDTH_PX / 2.0,
        color,
    );
    snapshot.restore();
}

const fn preset_name(preset: PresetColor) -> &'static str {
    match preset {
        PresetColor::MimuxOrange => "Mimux orange",
        PresetColor::Pink => "Pink",
        PresetColor::Red => "Red",
        PresetColor::Amber => "Amber",
        PresetColor::Lime => "Lime",
        PresetColor::Green => "Green",
        PresetColor::Teal => "Teal",
        PresetColor::Cyan => "Cyan",
        PresetColor::Blue => "Blue",
        PresetColor::Violet => "Violet",
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    struct Opened {
        row: Rc<ColorSwatches>,
        picked: Rc<RefCell<Vec<RgbColor>>>,
    }

    impl Opened {
        fn new(colors: SwatchColors) -> Self {
            gtk4::init().unwrap();
            let picked: Rc<RefCell<Vec<RgbColor>>> = Rc::default();
            let row = ColorSwatches::new(colors, {
                let picked = Rc::clone(&picked);
                move |color| picked.borrow_mut().push(color)
            });
            Self { row, picked }
        }

        fn button(&self, preset: PresetColor) -> &gtk4::Button {
            let (_, button) = self
                .row
                .swatches
                .iter()
                .find(|(listed, _)| *listed == preset)
                .unwrap();
            button
        }
    }

    #[test]
    fn a_typed_color_may_leave_out_its_hash() {
        let teal = RgbColor::from_rgb(0x4f, 0xc1, 0xb0);
        for text in ["#4fc1b0", "4FC1B0", " 4fc1b0 "] {
            assert_eq!(typed_color(text), Some(teal), "{text}");
        }
        for text in ["", "#4fc", "4fc1bz", "##4fc1b0"] {
            assert_eq!(typed_color(text), None, "{text}");
        }
    }

    #[test]
    #[ignore = "requires GTK on a private display"]
    fn a_taken_color_says_who_uses_it_and_cannot_be_picked() {
        let opened = Opened::new(SwatchColors::Presets);
        assert!(opened.row.custom.is_none());
        opened.row.show(
            PresetColor::Blue.rgb(),
            &HashMap::from([(PresetColor::Teal, "Work".to_owned())]),
        );
        let (blue, teal) = (
            opened.button(PresetColor::Blue),
            opened.button(PresetColor::Teal),
        );
        assert!(blue.has_css_class("selected") && blue.is_sensitive());
        assert!(teal.has_css_class("taken") && !teal.is_sensitive());
        assert_eq!(teal.tooltip_text().as_deref(), Some("Teal, used by Work"));

        opened.button(PresetColor::Pink).emit_clicked();
        assert_eq!(*opened.picked.borrow(), [PresetColor::Pink.rgb()]);
        opened.row.show(PresetColor::Pink.rgb(), &HashMap::new());
        assert!(!blue.has_css_class("selected") && teal.is_sensitive());
    }

    #[test]
    #[ignore = "requires GTK on a private display"]
    fn the_focused_field_follows_a_look_undone_there_and_keeps_text_being_typed() {
        let opened = Opened::new(SwatchColors::PresetsAndCustom);
        let custom = opened.row.custom.as_ref().unwrap();
        let window = gtk4::Window::builder().child(opened.row.widget()).build();
        window.present();
        assert!(custom.entry.grab_focus() && custom.has_focus());
        let [first, second] = [1, 2].map(|red| RgbColor::from_rgb(red, 0, 0));
        opened.row.show(first, &HashMap::new());
        custom.entry.set_text(&second.to_string());
        assert_eq!(*opened.picked.borrow(), [second]);
        opened.row.show(second, &HashMap::new());

        opened.row.show(first, &HashMap::new());
        assert_eq!(custom.entry.text(), first.to_string());
        opened.row.show(PresetColor::Lime.rgb(), &HashMap::new());
        assert_eq!(custom.entry.text(), "");

        custom.entry.set_text("#01");
        opened.row.show(first, &HashMap::new());
        assert_eq!(custom.entry.text(), "#01");
        window.destroy();
    }

    #[test]
    #[ignore = "requires GTK on a private display"]
    fn the_field_takes_another_color_and_marks_text_that_is_none() {
        let opened = Opened::new(SwatchColors::PresetsAndCustom);
        let custom = opened.row.custom.as_ref().unwrap();
        let other = RgbColor::from_rgb(0x4f, 0xc1, 0xb0);
        opened.row.show(other, &HashMap::new());
        assert_eq!(custom.entry.text(), other.to_string());
        assert!(custom.field.has_css_class("selected"));
        assert_eq!(*opened.picked.borrow(), [], "the look has it already");

        custom.entry.set_text("teal");
        custom.entry.emit_activate();
        assert!(custom.field.has_css_class("invalid"));
        assert_eq!(*opened.picked.borrow(), []);

        custom.entry.set_text("112233");
        assert!(!custom.field.has_css_class("invalid"));
        assert_eq!(
            *opened.picked.borrow(),
            [RgbColor::from_rgb(0x11, 0x22, 0x33)]
        );

        opened.row.show(PresetColor::Lime.rgb(), &HashMap::new());
        assert_eq!(custom.entry.text(), "");
        assert!(!custom.field.has_css_class("selected"));
    }
}
