//! The panel's rows and the controls that change them, grouped as the MUX-0287 grouped list pick
//! has them: each row's unsaved bar, title, value, `custom ↺` chip, and control; the heading; and
//! the footer with Revert and Save beside the unsaved count.

use std::{cell::RefCell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::appearance_panel::{
    AppearanceCommand, AppearanceField, AppearancePanelView, AppearanceRow, EditedWindowView,
    FieldMarks, animation_label, shader_fps_label,
};
use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{
        DesktopWindow, Opacity, ThemeSwatch,
        config::{CustomShaderAnimation, ShaderFrameRate},
    },
};

use super::{CommandSender, swatch::theme_swatch};
use crate::{choice_button::ChoiceButton, overlay_layer::OverlayLayer, widget_parts::set_class};

const TAB_TITLE_CHOICES: [(TerminalTabTitleMode, &str); 3] = [
    (TerminalTabTitleMode::Name, "Session"),
    (TerminalTabTitleMode::Terminal, "Program"),
    (TerminalTabTitleMode::NameAndTerminal, "Both"),
];

pub(super) struct Rows {
    font: ValueRow,
    size: ValueRow,
    size_stepper: Stepper,
    theme: ValueRow,
    theme_swatch: gtk4::Box,
    /// The swatch `theme_swatch` holds.
    theme_swatch_shown: RefCell<Option<ThemeSwatch>>,
    padding: ValueRow,
    padding_stepper: Stepper,
    opacity: ValueRow,
    opacity_scale: gtk4::Scale,
    opacity_value: gtk4::Label,
    edited_window: ValueRow,
    edited_window_choices: Vec<(DesktopWindow, gtk4::ToggleButton)>,
    shaders: ValueRow,
    animation: ValueRow,
    animation_choice: Rc<ChoiceButton>,
    shader_fps: ValueRow,
    shader_fps_choice: Rc<ChoiceButton>,
    tab_title: ValueRow,
    tab_title_choices: Vec<(TerminalTabTitleMode, gtk4::ToggleButton)>,
}

/// A row: the unsaved bar, its title, and its value at the end.
struct ValueRow {
    root: gtk4::Box,
    end: gtk4::Box,
    value: Option<gtk4::Label>,
    chip: Option<gtk4::Button>,
    chevron: Option<gtk4::Image>,
}

struct Stepper {
    value: gtk4::Label,
}

pub(super) struct Footer {
    root: gtk4::Box,
    dot: gtk4::Box,
    count: gtk4::Label,
    revert: gtk4::Button,
    save: gtk4::Button,
}

impl Rows {
    pub(super) fn new(layer: &OverlayLayer, send: &CommandSender) -> Self {
        let font = ValueRow::new("Font")
            .with_value()
            .with_chip(send, AppearanceField::Font)
            .with_chevron()
            .toggling(send, AppearanceRow::Font);
        let size = ValueRow::new("Size").with_chip(send, AppearanceField::Size);
        let size_stepper = Stepper::new(&size.end, "pt", AppearanceRow::Size, send);
        let theme_swatch = gtk4::Box::builder().valign(gtk4::Align::Center).build();
        let theme = ValueRow::new("Theme");
        theme.end.append(&theme_swatch);
        let theme = theme
            .with_value()
            .with_chip(send, AppearanceField::Theme)
            .with_chevron()
            .toggling(send, AppearanceRow::Theme);
        let padding = ValueRow::new("Padding").with_chip(send, AppearanceField::Padding);
        let padding_stepper = Stepper::new(&padding.end, "pt", AppearanceRow::Padding, send);
        let opacity = ValueRow::new("Opacity").with_chip(send, AppearanceField::Opacity);
        let (opacity_scale, opacity_value) = opacity_control(&opacity.end, send);
        let edited_window = ValueRow::new("Editing");
        let edited_window_choices = segmented_control(
            &edited_window.end,
            DesktopWindow::ALL.map(|window| (window, window.label().to_owned())),
            send,
            AppearanceCommand::SetEditedWindow,
        );
        let shaders = ValueRow::new("Shaders")
            .with_chip(send, AppearanceField::Shaders)
            .into_group_heading();
        let animation = ValueRow::new("Animation").with_chip(send, AppearanceField::Animation);
        let animation_choice = choice_control(
            layer,
            &animation.end,
            &CustomShaderAnimation::CHOICES,
            |animation| animation_label(animation).to_owned(),
            send,
            AppearanceCommand::SetAnimation,
        );
        let shader_fps = ValueRow::new("Shader rate").with_chip(send, AppearanceField::ShaderFps);
        let shader_fps_choice = choice_control(
            layer,
            &shader_fps.end,
            &ShaderFrameRate::CHOICES,
            shader_fps_label,
            send,
            AppearanceCommand::SetShaderFps,
        );
        let tab_title = ValueRow::new("Tab title");
        let tab_title_choices = segmented_control(
            &tab_title.end,
            TAB_TITLE_CHOICES.map(|(mode, label)| (mode, label.to_owned())),
            send,
            AppearanceCommand::SetTabTitle,
        );
        Self {
            font,
            size,
            size_stepper,
            theme,
            theme_swatch,
            theme_swatch_shown: RefCell::new(None),
            padding,
            padding_stepper,
            opacity,
            opacity_scale,
            opacity_value,
            edited_window,
            edited_window_choices,
            shaders,
            animation,
            animation_choice,
            shader_fps,
            shader_fps_choice,
            tab_title,
            tab_title_choices,
        }
    }

    /// The row that picks the window the groups edit, then the titled groups of rows, with the
    /// font, theme, and shader lists under their rows.
    pub(super) fn groups(
        &self,
        fonts: &gtk4::Widget,
        themes: &gtk4::Widget,
        shaders: &gtk4::Widget,
    ) -> gtk4::Box {
        let groups = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["appearance-groups"])
            .build();
        groups.append(&group([self.edited_window.root.upcast_ref()]));
        groups.append(&self.shaders.root);
        groups.append(&group([
            shaders,
            self.animation.root.upcast_ref(),
            self.shader_fps.root.upcast_ref(),
        ]));
        groups.append(&group_title("Text", None));
        groups.append(&group([
            self.font.root.upcast_ref(),
            fonts,
            self.size.root.upcast_ref(),
        ]));
        groups.append(&group_title("Colors", None));
        groups.append(&group([self.theme.root.upcast_ref(), themes]));
        groups.append(&group_title("Window", None));
        groups.append(&group([
            self.padding.root.upcast_ref(),
            self.opacity.root.upcast_ref(),
        ]));
        groups.append(&group_title("Tabs", Some("All windows, at once")));
        groups.append(&group([self.tab_title.root.upcast_ref()]));
        groups
    }

    /// Draws `view`'s values and their marks, and the keyboard's row.
    pub(super) fn show(&self, view: &AppearancePanelView) {
        let keyboard = view.keyboard_row;
        self.font.show(
            &view.font.value,
            view.font.marks,
            keyboard == Some(AppearanceRow::Font),
        );
        self.font.chip_tooltip(&view.font.inherited);
        self.size
            .show_marks(view.size.marks, keyboard == Some(AppearanceRow::Size));
        self.size.chip_tooltip(&view.size.inherited);
        self.size_stepper.show(view.size.value);
        self.theme.show(
            &view.theme.value,
            view.theme.marks,
            keyboard == Some(AppearanceRow::Theme),
        );
        self.theme.chip_tooltip(&view.theme.inherited);
        self.show_theme_swatch(view.theme_swatch.as_ref());
        self.padding
            .show_marks(view.padding.marks, keyboard == Some(AppearanceRow::Padding));
        self.padding.chip_tooltip(&view.padding.inherited);
        self.padding_stepper.show(view.padding.value);
        self.opacity
            .show_marks(view.opacity.marks, keyboard == Some(AppearanceRow::Opacity));
        self.opacity.chip_tooltip(&view.opacity.inherited);
        if (self.opacity_scale.value() - f64::from(view.opacity.value)).abs() >= 0.5 {
            self.opacity_scale.set_value(f64::from(view.opacity.value));
        }
        self.opacity_value
            .set_label(&format!("{}%", view.opacity.value));
        self.show_edited_window(
            &view.edited_window,
            keyboard == Some(AppearanceRow::EditedWindow),
        );
        self.shaders
            .show_marks(view.shaders.marks, keyboard == Some(AppearanceRow::Shaders));
        self.shaders.chip_tooltip(&view.shaders.inherited);
        self.animation.show_marks(
            view.animation.marks,
            keyboard == Some(AppearanceRow::Animation),
        );
        self.animation.chip_tooltip(&view.animation.inherited);
        let animation = CustomShaderAnimation::CHOICES
            .iter()
            .position(|choice| *choice == view.animation.value);
        if self.animation_choice.selected() != animation {
            self.animation_choice.set_selected(animation);
        }
        self.shader_fps.show_marks(
            view.shader_fps.marks,
            keyboard == Some(AppearanceRow::ShaderFps),
        );
        self.shader_fps.chip_tooltip(&view.shader_fps.inherited);
        // A rate the configuration names outside the choices shows no choice.
        let shader_fps = ShaderFrameRate::CHOICES
            .iter()
            .position(|choice| *choice == view.shader_fps.value);
        if self.shader_fps_choice.selected() != shader_fps {
            self.shader_fps_choice.set_selected(shader_fps);
        }
        self.tab_title.show_marks(
            FieldMarks::default(),
            keyboard == Some(AppearanceRow::TabTitle),
        );
        for (mode, button) in &self.tab_title_choices {
            if button.is_active() != (*mode == view.tab_title) {
                button.set_active(*mode == view.tab_title);
            }
        }
    }

    /// Turns the Font and Theme rows' chevrons for their expanded lists.
    pub(super) fn show_expanded(&self, fonts: bool, themes: bool) {
        self.font.show_expanded(fonts);
        self.theme.show_expanded(themes);
    }

    /// The row that holds `row`'s value; the shader list holds the roles' rows and the shaders
    /// outside the catalog.
    pub(super) fn row_widget(&self, row: AppearanceRow) -> Option<&gtk4::Box> {
        Some(match row {
            AppearanceRow::Font => &self.font.root,
            AppearanceRow::Size => &self.size.root,
            AppearanceRow::Theme => &self.theme.root,
            AppearanceRow::Padding => &self.padding.root,
            AppearanceRow::Opacity => &self.opacity.root,
            AppearanceRow::EditedWindow => &self.edited_window.root,
            AppearanceRow::Shaders => &self.shaders.root,
            AppearanceRow::Animation => &self.animation.root,
            AppearanceRow::ShaderFps => &self.shader_fps.root,
            AppearanceRow::TabTitle => &self.tab_title.root,
            AppearanceRow::ShaderRole(_) | AppearanceRow::OutsideShader(_) => return None,
        })
    }

    /// Builds the theme's swatch only when it changed, as drawing follows every editor reply.
    fn show_theme_swatch(&self, swatch: Option<&ThemeSwatch>) {
        if self.theme_swatch_shown.borrow().as_ref() == swatch {
            return;
        }
        while let Some(child) = self.theme_swatch.first_child() {
            self.theme_swatch.remove(&child);
        }
        if let Some(swatch) = swatch {
            self.theme_swatch.append(&theme_swatch(swatch));
        }
        self.theme_swatch_shown.replace(swatch.cloned());
    }

    fn show_edited_window(&self, view: &EditedWindowView, keyboard: bool) {
        self.edited_window
            .show_marks(FieldMarks::default(), keyboard);
        for (window, button) in &self.edited_window_choices {
            let shown = *window == view.value;
            if button.is_active() != shown {
                button.set_active(shown);
            }
            let label = edited_window_label(*window, view.unsaved.contains(window));
            if button.label().as_deref() != Some(label.as_str()) {
                button.set_label(&label);
            }
        }
    }
}

/// The window's name, marked when the draft changes its values from the saved ones.
fn edited_window_label(window: DesktopWindow, unsaved: bool) -> String {
    if unsaved {
        format!("{} •", window.label())
    } else {
        window.label().to_owned()
    }
}

fn opacity_control(parent: &gtk4::Box, send: &CommandSender) -> (gtk4::Scale, gtk4::Label) {
    let opacity_scale = gtk4::Scale::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .adjustment(&gtk4::Adjustment::new(
            f64::from(Opacity::MAX),
            f64::from(Opacity::MIN),
            f64::from(Opacity::MAX),
            1.0,
            5.0,
            0.0,
        ))
        .draw_value(false)
        .hexpand(true)
        .focus_on_click(false)
        .css_classes(["appearance-slider"])
        .build();
    opacity_scale.connect_value_changed({
        let send = Rc::clone(send);
        move |scale| {
            if let Some(opacity) = opacity_near(scale.value()) {
                send(AppearanceCommand::SetOpacity(opacity));
            }
        }
    });
    let opacity_value = gtk4::Label::builder()
        .width_chars(4)
        .xalign(1.0)
        .css_classes(["appearance-value"])
        .build();
    parent.set_halign(gtk4::Align::Fill);
    parent.append(&opacity_scale);
    parent.append(&opacity_value);
    (opacity_scale, opacity_value)
}

/// A button that opens `choices`, each named as `label` names it, and sends `command` with the
/// one chosen.
fn choice_control<T: Copy + 'static>(
    layer: &OverlayLayer,
    parent: &gtk4::Box,
    choices: &'static [T],
    label: fn(T) -> String,
    send: &CommandSender,
    command: fn(T) -> AppearanceCommand,
) -> Rc<ChoiceButton> {
    let button = ChoiceButton::new(layer, choices.iter().map(|choice| label(*choice)).collect());
    button.widget().set_focus_on_click(false);
    button.widget().add_css_class("appearance-choice");
    button.connect_chosen({
        let send = Rc::clone(send);
        move |position| {
            if let Some(choice) = choices.get(position) {
                send(command(*choice));
            }
        }
    });
    parent.append(button.widget());
    button
}

/// Toggle buttons side by side, one for each of `choices` with its label, of which one is active;
/// activating one sends `command` with its choice.
fn segmented_control<T: Copy + 'static>(
    parent: &gtk4::Box,
    choices: impl IntoIterator<Item = (T, String)>,
    send: &CommandSender,
    command: fn(T) -> AppearanceCommand,
) -> Vec<(T, gtk4::ToggleButton)> {
    let segmented = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(2)
        .css_classes(["appearance-segmented"])
        .build();
    let mut buttons: Vec<(T, gtk4::ToggleButton)> = Vec::new();
    for (choice, label) in choices {
        let button = gtk4::ToggleButton::builder()
            .label(label)
            .focus_on_click(false)
            .build();
        if let Some((_, first)) = buttons.first() {
            button.set_group(Some(first));
        }
        button.connect_toggled(activated(Rc::clone(send), command(choice)));
        segmented.append(&button);
        buttons.push((choice, button));
    }
    parent.append(&segmented);
    buttons
}

/// Sends `command` as its toggle button becomes active.
fn activated(send: CommandSender, command: AppearanceCommand) -> impl Fn(&gtk4::ToggleButton) {
    move |button| {
        if button.is_active() {
            send(command.clone());
        }
    }
}

impl ValueRow {
    fn new(title: &str) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .css_classes(["appearance-row"])
            .build();
        root.append(
            &gtk4::Box::builder()
                .valign(gtk4::Align::Fill)
                .css_classes(["appearance-unsaved-bar"])
                .build(),
        );
        root.append(
            &gtk4::Label::builder()
                .label(title)
                .xalign(0.0)
                .css_classes(["appearance-label"])
                .build(),
        );
        let end = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .hexpand(true)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Center)
            .build();
        root.append(&end);
        Self {
            root,
            end,
            value: None,
            chip: None,
            chevron: None,
        }
    }

    fn with_value(mut self) -> Self {
        let value = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .width_chars(3)
            .xalign(1.0)
            .css_classes(["appearance-value"])
            .build();
        self.end.append(&value);
        self.value = Some(value);
        self
    }

    fn with_chip(mut self, send: &CommandSender, field: AppearanceField) -> Self {
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .build();
        content.append(&gtk4::Label::new(Some("custom")));
        content.append(&gtk4::Image::from_icon_name("edit-undo-symbolic"));
        let chip = gtk4::Button::builder()
            .child(&content)
            .valign(gtk4::Align::Center)
            .visible(false)
            .focus_on_click(false)
            .css_classes(["appearance-custom"])
            .build();
        chip.connect_clicked({
            let send = Rc::clone(send);
            move |_| send(AppearanceCommand::Inherit(field))
        });
        self.end.append(&chip);
        self.chip = Some(chip);
        self
    }

    /// Draws the row as its group's heading, above the group, keeping its chip.
    fn into_group_heading(self) -> Self {
        self.root.remove_css_class("appearance-row");
        self.root.add_css_class("appearance-group-title");
        self.root.add_css_class("appearance-group-heading");
        self
    }

    fn with_chevron(mut self) -> Self {
        let chevron = gtk4::Image::builder()
            .icon_name("pan-down-symbolic")
            .css_classes(["appearance-chevron"])
            .build();
        self.end.append(&chevron);
        self.chevron = Some(chevron);
        self
    }

    /// Clicking the row expands or collapses its list.
    fn toggling(self, send: &CommandSender, row: AppearanceRow) -> Self {
        let clicks = gtk4::GestureClick::new();
        clicks.connect_released({
            let send = Rc::clone(send);
            move |_, _, _, _| send(AppearanceCommand::ToggleList(row))
        });
        self.root.add_controller(clicks);
        self.root.add_css_class("expandable");
        self
    }

    fn show(&self, value: &str, marks: FieldMarks, keyboard: bool) {
        if let Some(label) = &self.value {
            label.set_label(value);
            label.set_tooltip_text(Some(value));
        }
        self.show_marks(marks, keyboard);
    }

    fn show_marks(&self, marks: FieldMarks, keyboard: bool) {
        set_class(&self.root, "unsaved", marks.unsaved);
        set_class(&self.root, "keyboard", keyboard);
        if let Some(chip) = &self.chip {
            chip.set_visible(marks.custom);
        }
    }

    fn chip_tooltip(&self, inherited: &str) {
        if let Some(chip) = &self.chip {
            chip.set_tooltip_text(Some(&format!("Return to Ghostty’s {}", inherited.trim())));
        }
    }

    fn show_expanded(&self, expanded: bool) {
        if let Some(chevron) = &self.chevron {
            chevron.set_icon_name(Some(if expanded {
                "pan-up-symbolic"
            } else {
                "pan-down-symbolic"
            }));
        }
        set_class(&self.root, "expanded", expanded);
    }
}

impl Stepper {
    fn new(parent: &gtk4::Box, unit: &str, row: AppearanceRow, send: &CommandSender) -> Self {
        let stepper = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .css_classes(["appearance-stepper"])
            .build();
        let button = |icon: &str, tooltip: &str, forward: bool| {
            let button = gtk4::Button::builder()
                .icon_name(icon)
                .tooltip_text(tooltip)
                .focus_on_click(false)
                .css_classes(["flat", "appearance-step"])
                .build();
            button.connect_clicked({
                let send = Rc::clone(send);
                move |_| send(AppearanceCommand::Step { row, forward })
            });
            button
        };
        let value = gtk4::Label::builder()
            .css_classes(["appearance-stepper-value"])
            .build();
        let unit = gtk4::Label::builder()
            .label(unit)
            .css_classes(["appearance-stepper-unit"])
            .build();
        let shown = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(3)
            .halign(gtk4::Align::Center)
            .css_classes(["appearance-stepper-shown"])
            .build();
        shown.append(&value);
        shown.append(&unit);
        stepper.append(&button("list-remove-symbolic", "Smaller", false));
        stepper.append(&shown);
        stepper.append(&button("list-add-symbolic", "Larger", true));
        parent.append(&stepper);
        Self { value }
    }

    fn show(&self, value: u16) {
        self.value.set_label(&value.to_string());
    }
}

impl Footer {
    pub(super) fn new(send: &CommandSender) -> Self {
        let dot = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["appearance-unsaved-dot"])
            .build();
        let count = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["appearance-unsaved-count"])
            .build();
        let action = |label: &str, command: AppearanceCommand, primary: bool| {
            let button = gtk4::Button::builder()
                .label(label)
                .focus_on_click(false)
                .css_classes(["appearance-action"])
                .build();
            if primary {
                button.add_css_class("primary");
            }
            button.connect_clicked({
                let send = Rc::clone(send);
                move |_| send(command.clone())
            });
            button
        };
        let revert = action("Revert", AppearanceCommand::Revert, false);
        let save = action("Save", AppearanceCommand::Save, true);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["appearance-footer"])
            .build();
        root.append(&dot);
        root.append(&count);
        root.append(&revert);
        root.append(&save);
        Self {
            root,
            dot,
            count,
            revert,
            save,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn show(&self, unsaved: usize, previewing: bool) {
        self.dot.set_visible(unsaved > 0);
        self.count.set_label(&match unsaved {
            0 => "No unsaved changes".to_owned(),
            1 => "1 unsaved change".to_owned(),
            count => format!("{count} unsaved changes"),
        });
        let changed = unsaved > 0 || previewing;
        self.revert.set_sensitive(changed);
        self.save.set_sensitive(changed);
    }
}

/// The panel's title, the window that shows it, and its close button.
pub(super) fn heading(window: DesktopWindow, close: impl Fn() + 'static) -> gtk4::Box {
    let heading = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .css_classes(["side-panel-heading"])
        .build();
    heading.append(
        &gtk4::Label::builder()
            .label("Appearance")
            .css_classes(["side-panel-title"])
            .build(),
    );
    heading.append(
        &gtk4::Label::builder()
            .label(format!("{} window", window.label()))
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["side-panel-subtitle"])
            .build(),
    );
    let close_button = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text("Close")
        .focus_on_click(false)
        .css_classes(["flat", "circular", "side-panel-close"])
        .build();
    close_button.connect_clicked(move |_| close());
    heading.append(&close_button);
    heading
}

fn group_title(title: &str, note: Option<&str>) -> gtk4::Box {
    let line = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .css_classes(["appearance-group-title"])
        .build();
    line.append(
        &gtk4::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    if let Some(note) = note {
        line.append(
            &gtk4::Label::builder()
                .label(note)
                .css_classes(["appearance-group-note"])
                .build(),
        );
    }
    line
}

fn group<const N: usize>(children: [&gtk4::Widget; N]) -> gtk4::Box {
    let card = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .overflow(gtk4::Overflow::Hidden)
        .css_classes(["appearance-group"])
        .build();
    for child in children {
        card.append(child);
    }
    card
}

/// The whole percent nearest the slider's `value`.
fn opacity_near(value: f64) -> Option<Opacity> {
    (Opacity::MIN..=Opacity::MAX)
        .find(|percent| f64::from(*percent) + 0.5 > value)
        .and_then(|percent| Opacity::try_new(percent).ok())
}
