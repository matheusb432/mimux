//! The Appearance panel in the window's side panel slot, after the MUX-0287 grouped list pick:
//! titled groups of rows (Text, Colors, Window, Effects, Tabs) where a custom value carries a
//! `custom ↺` chip that returns it to Ghostty's and an amber bar marks an unsaved one, font and
//! theme lists that expand in place, the shader stack in the order it runs with Add shader, and
//! Revert and Save beside the unsaved count.
//!
//! [`AppearancePanel`] decides; this view draws it, turns input into its commands, previews the
//! draft [`PREVIEW_DEBOUNCE`] after it settles, and sends its requests to the window's
//! [`AppearanceEditor`] one at a time. The panel takes the keyboard while it shows: arrows move
//! between rows and step values, Enter expands a row's list, Backspace returns a value to
//! Ghostty's, Ctrl+S saves, and Esc collapses a list and then closes the panel. Its errors show
//! in the panel.

mod choice_list;
mod shader_list;
mod swatch;

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    appearance_choices::load_appearance_choices,
    appearance_panel::{
        AppearanceCommand, AppearanceField, AppearancePanel, AppearancePanelView, AppearanceRow,
        EditorRequest, ExpandedView, FieldMarks, PREVIEW_DEBOUNCE, PanelEffect, PanelNotice,
        animation_label, shader_fps_label,
    },
    desktop::appearance::{AppearanceEditError, AppearanceEditor},
};
use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{Opacity, config::ShaderFrameRate},
};

use self::{choice_list::ChoiceList, shader_list::ShaderList, swatch::theme_swatch};
use crate::{side_panel_view::SlotPanel, widget_parts::set_class};

const PANEL_WIDTH_MIN_PX: i32 = 280;
/// The Animation choices in the dropdown's order: `true` animates while focused.
const ANIMATION_CHOICES: [bool; 2] = [true, false];
const TAB_TITLE_CHOICES: [(TerminalTabTitleMode, &str); 3] = [
    (TerminalTabTitleMode::Name, "Session"),
    (TerminalTabTitleMode::Terminal, "Program"),
    (TerminalTabTitleMode::NameAndTerminal, "Both"),
];

pub(crate) type CommandSender = Rc<dyn Fn(AppearanceCommand)>;

/// What the panel needs from the window's composition.
pub(crate) struct AppearanceLink {
    pub(crate) editor: AppearanceEditor,
    /// Mimux's configuration, which names the shader catalog.
    pub(crate) configuration: PathBuf,
    /// Reads the choice lists off the GTK main thread.
    pub(crate) runtime: tokio::runtime::Handle,
}

/// What the panel asks of the window.
pub(crate) struct AppearanceHooks {
    /// Hides the panel, as its close button and Esc ask.
    pub(crate) close: Box<dyn Fn()>,
    /// Moves the cursor custom shaders read while a previewed shader follows it.
    pub(crate) cursor_motion: Box<dyn Fn(bool)>,
}

pub(crate) struct AppearancePanelWidget {
    this: Weak<Self>,
    root: gtk4::Box,
    scroller: gtk4::ScrolledWindow,
    notice: gtk4::Label,
    rows: Rows,
    fonts: ChoiceList,
    themes: ChoiceList,
    shaders: ShaderList,
    footer: Footer,
    panel: RefCell<AppearancePanel>,
    editor: AppearanceEditor,
    configuration: PathBuf,
    runtime: tokio::runtime::Handle,
    hooks: AppearanceHooks,
    /// Widgets change while drawing; their signals are not the user's.
    drawing: Cell<bool>,
    open: Cell<bool>,
    loading_choices: Cell<bool>,
    sending: Cell<bool>,
    scheduled_revision: Cell<u64>,
    cursor_moving: Cell<bool>,
    search_shown: RefCell<Option<gtk4::SearchEntry>>,
}

struct Rows {
    font: ValueRow,
    size: ValueRow,
    size_stepper: Stepper,
    theme: ValueRow,
    theme_swatch: gtk4::Box,
    padding: ValueRow,
    padding_stepper: Stepper,
    opacity: ValueRow,
    opacity_scale: gtk4::Scale,
    opacity_value: gtk4::Label,
    shaders: ValueRow,
    animation: ValueRow,
    animation_choice: gtk4::DropDown,
    shader_fps: ValueRow,
    shader_fps_choice: gtk4::DropDown,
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

struct Footer {
    root: gtk4::Box,
    dot: gtk4::Box,
    count: gtk4::Label,
    revert: gtk4::Button,
    save: gtk4::Button,
}

impl AppearancePanelWidget {
    pub(crate) fn new(link: AppearanceLink, hooks: AppearanceHooks) -> Rc<Self> {
        let AppearanceLink {
            editor,
            configuration,
            runtime,
        } = link;
        let view = Rc::new_cyclic(|this: &Weak<Self>| {
            let send = command_sender(this.clone());
            let close = close_handler(this.clone());
            let fonts = ChoiceList::new("Search fonts", &send);
            let themes = ChoiceList::new("Search themes", &send);
            let shaders = ShaderList::new(&send);
            let rows = Rows::new(&send);
            let footer = Footer::new(&send);
            let notice = gtk4::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .visible(false)
                .css_classes(["appearance-notice"])
                .build();
            let body = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .css_classes(["appearance-groups"])
                .build();
            body.append(&group_title("Text", None));
            body.append(&group([
                rows.font.root.upcast_ref(),
                fonts.widget().upcast_ref(),
                rows.size.root.upcast_ref(),
            ]));
            body.append(&group_title("Colors", None));
            body.append(&group([
                rows.theme.root.upcast_ref(),
                themes.widget().upcast_ref(),
            ]));
            body.append(&group_title("Window", None));
            body.append(&group([
                rows.padding.root.upcast_ref(),
                rows.opacity.root.upcast_ref(),
            ]));
            body.append(&group_title("Effects", None));
            body.append(&group([
                rows.shaders.root.upcast_ref(),
                shaders.widget().upcast_ref(),
                rows.animation.root.upcast_ref(),
                rows.shader_fps.root.upcast_ref(),
            ]));
            body.append(&group_title("Tabs", Some("Applies at once")));
            body.append(&group([rows.tab_title.root.upcast_ref()]));
            // The groups take their natural height, so an expanded list gets its own.
            let viewport = gtk4::Viewport::builder()
                .child(&body)
                .vscroll_policy(gtk4::ScrollablePolicy::Natural)
                .build();
            let scroller = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vexpand(true)
                .child(&viewport)
                .build();
            let root = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .width_request(PANEL_WIDTH_MIN_PX)
                .focusable(true)
                .css_classes(["side-panel", "appearance-panel"])
                .build();
            root.append(&heading(close));
            root.append(&notice);
            root.append(&scroller);
            root.append(&footer.root);
            Self {
                this: this.clone(),
                root,
                scroller,
                notice,
                rows,
                fonts,
                themes,
                shaders,
                footer,
                panel: RefCell::new(AppearancePanel::new(editor.state())),
                editor,
                configuration,
                runtime,
                hooks,
                drawing: Cell::new(false),
                open: Cell::new(false),
                loading_choices: Cell::new(false),
                sending: Cell::new(false),
                scheduled_revision: Cell::new(0),
                cursor_moving: Cell::new(false),
                search_shown: RefCell::new(None),
            }
        });
        view.install_keys();
        view.follow(view.editor.clone());
        view
    }

    fn install_keys(&self) {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let this = self.this.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            this.upgrade()
                .map_or(glib::Propagation::Proceed, |view| view.key(key, modifiers))
        });
        self.root.add_controller(keys);
        // A click in the panel gives it the keyboard, as a click in the terminal takes it back.
        let clicks = gtk4::GestureClick::new();
        clicks.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let this = self.this.clone();
        clicks.connect_pressed(move |_, _, _, _| {
            if let Some(view) = this.upgrade()
                && !view.keyboard_within()
            {
                view.root.grab_focus();
            }
        });
        self.root.add_controller(clicks);
    }

    fn key(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        let Some(focus) = self.root.root().and_then(|root| root.focus()) else {
            return glib::Propagation::Proceed;
        };
        // A dropdown's popover keeps its own keys.
        if focus.ancestor(gtk4::Popover::static_type()).is_some() {
            return glib::Propagation::Proceed;
        }
        let typing = in_search(&focus);
        let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        let other = modifiers.intersects(
            gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK
                | gdk::ModifierType::SHIFT_MASK,
        );
        let command = match key {
            gdk::Key::s | gdk::Key::S if control => AppearanceCommand::Save,
            _ if control || other => return glib::Propagation::Proceed,
            gdk::Key::Escape => AppearanceCommand::Dismiss,
            _ if !typing && &focus != self.root.upcast_ref::<gtk4::Widget>() => {
                return glib::Propagation::Proceed;
            }
            gdk::Key::Up | gdk::Key::KP_Up => AppearanceCommand::Up,
            gdk::Key::Down | gdk::Key::KP_Down => AppearanceCommand::Down,
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                AppearanceCommand::Activate
            }
            gdk::Key::Left | gdk::Key::KP_Left if !typing => AppearanceCommand::Left,
            gdk::Key::Right | gdk::Key::KP_Right if !typing => AppearanceCommand::Right,
            gdk::Key::space if !typing => AppearanceCommand::Activate,
            gdk::Key::BackSpace | gdk::Key::Delete if !typing => AppearanceCommand::Reset,
            _ => return glib::Propagation::Proceed,
        };
        self.command(command);
        glib::Propagation::Stop
    }

    /// Whether the keyboard is on the panel or one of its widgets.
    fn keyboard_within(&self) -> bool {
        self.root
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| within(&focus, &self.root))
    }

    fn command(&self, command: AppearanceCommand) {
        if self.drawing.get() {
            return;
        }
        let effect = self.panel.borrow_mut().command(command);
        if effect == Some(PanelEffect::ClosePanel) {
            (self.hooks.close)();
            return;
        }
        self.changed();
    }

    /// Redraws, previews a settled draft, sends waiting requests, and moves the cursor for a
    /// previewed cursor shader.
    fn changed(&self) {
        self.draw();
        self.schedule_preview();
        self.send_requests();
        self.follow_cursor_motion();
    }

    fn schedule_preview(&self) {
        let revision = self.panel.borrow().revision();
        if self.scheduled_revision.replace(revision) == revision {
            return;
        }
        // Earlier timers still fire; the panel ignores a revision that changed since.
        let this = self.this.clone();
        glib::timeout_add_local_once(PREVIEW_DEBOUNCE, move || {
            if let Some(view) = this.upgrade() {
                view.panel.borrow_mut().preview_due(revision);
                view.send_requests();
            }
        });
    }

    /// Sends the panel's next request unless one is in flight; its answer sends the next.
    fn send_requests(&self) {
        if self.sending.get() {
            return;
        }
        let editor = self.editor.clone();
        let Some(request) = self.panel.borrow_mut().next_request() else {
            return;
        };
        self.sending.set(true);
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let answer = match request {
                EditorRequest::Refresh => editor.refresh().await,
                EditorRequest::Preview(draft) => editor.preview(draft).await,
                EditorRequest::Save(draft) => editor.save(draft).await,
                EditorRequest::Revert => editor.revert().await,
                EditorRequest::TabTitle(mode) => editor.set_tab_title_mode(mode).await,
            };
            let Some(view) = this.upgrade() else {
                return;
            };
            view.sending.set(false);
            view.panel
                .borrow_mut()
                .finished(answer.map_err(|error| sentence(&error)));
            view.changed();
        });
    }

    fn follow_cursor_motion(&self) {
        let moving = self.open.get() && self.panel.borrow().cursor_motion();
        if self.cursor_moving.replace(moving) != moving {
            (self.hooks.cursor_motion)(moving);
        }
    }

    /// Follows the states the desktop publishes while the panel lives.
    fn follow(&self, editor: AppearanceEditor) {
        glib::spawn_future_local(follow_editor(self.this.clone(), editor));
    }

    /// Reads the font, theme, and shader lists off the GTK main thread.
    fn load_choices(&self) {
        if self.loading_choices.replace(true) {
            return;
        }
        let reading = self
            .runtime
            .spawn(load_appearance_choices(self.configuration.clone()));
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let read = reading.await;
            let Some(view) = this.upgrade() else {
                return;
            };
            view.loading_choices.set(false);
            match read {
                Ok(choices) => {
                    view.panel.borrow_mut().set_choices(choices);
                }
                Err(error) => eprintln!("reading the appearance choices failed: {error}"),
            }
            view.changed();
        });
    }

    fn draw(&self) {
        let view = self.panel.borrow().view();
        self.drawing.set(true);
        self.draw_view(&view);
        self.drawing.set(false);
    }

    fn draw_view(&self, view: &AppearancePanelView) {
        self.scroller.set_sensitive(true);
        let rows = &self.rows;
        let keyboard = view.keyboard_row;
        rows.font.show(
            &view.font.value,
            view.font.marks,
            keyboard == Some(AppearanceRow::Font),
        );
        rows.font.chip_tooltip(&view.font.inherited);
        rows.size
            .show_marks(view.size.marks, keyboard == Some(AppearanceRow::Size));
        rows.size.chip_tooltip(&view.size.inherited);
        rows.size_stepper.show(view.size.value);
        rows.theme.show(
            &view.theme.value,
            view.theme.marks,
            keyboard == Some(AppearanceRow::Theme),
        );
        rows.theme.chip_tooltip(&view.theme.inherited);
        while let Some(child) = rows.theme_swatch.first_child() {
            rows.theme_swatch.remove(&child);
        }
        if let Some(swatch) = &view.theme_swatch {
            rows.theme_swatch.append(&theme_swatch(swatch));
        }
        rows.padding
            .show_marks(view.padding.marks, keyboard == Some(AppearanceRow::Padding));
        rows.padding.chip_tooltip(&view.padding.inherited);
        rows.padding_stepper.show(view.padding.value);
        rows.opacity
            .show_marks(view.opacity.marks, keyboard == Some(AppearanceRow::Opacity));
        rows.opacity.chip_tooltip(&view.opacity.inherited);
        if (rows.opacity_scale.value() - f64::from(view.opacity.value)).abs() >= 0.5 {
            rows.opacity_scale.set_value(f64::from(view.opacity.value));
        }
        rows.opacity_value
            .set_label(&format!("{}%", view.opacity.value));
        rows.shaders
            .show_marks(view.shaders.marks, keyboard == Some(AppearanceRow::Shaders));
        rows.shaders.chip_tooltip(&view.shaders.inherited);
        rows.animation.show_marks(
            view.animation.marks,
            keyboard == Some(AppearanceRow::Animation),
        );
        rows.animation.chip_tooltip(&view.animation.inherited);
        let animation = ANIMATION_CHOICES
            .iter()
            .position(|choice| *choice == view.animation.value)
            .and_then(|position| u32::try_from(position).ok())
            .unwrap_or_default();
        if rows.animation_choice.selected() != animation {
            rows.animation_choice.set_selected(animation);
        }
        rows.shader_fps.show_marks(
            view.shader_fps.marks,
            keyboard == Some(AppearanceRow::ShaderFps),
        );
        rows.shader_fps.chip_tooltip(&view.shader_fps.inherited);
        // A rate the configuration names outside the choices shows no choice.
        let shader_fps = ShaderFrameRate::CHOICES
            .iter()
            .position(|choice| *choice == view.shader_fps.value)
            .and_then(|position| u32::try_from(position).ok())
            .unwrap_or(gtk4::INVALID_LIST_POSITION);
        if rows.shader_fps_choice.selected() != shader_fps {
            rows.shader_fps_choice.set_selected(shader_fps);
        }
        rows.tab_title.show_marks(
            FieldMarks::default(),
            keyboard == Some(AppearanceRow::TabTitle),
        );
        for (mode, button) in &rows.tab_title_choices {
            if button.is_active() != (*mode == view.tab_title) {
                button.set_active(*mode == view.tab_title);
            }
        }
        self.draw_expansion(view);
        if let Some(row) = keyboard.and_then(|row| self.row_widget(row)) {
            choice_list::reveal(&self.scroller, row.upcast_ref());
        }
        match &view.notice {
            Some(PanelNotice::Failed(error)) => {
                self.notice.set_label(error);
                self.notice.add_css_class("failure");
            }
            Some(PanelNotice::OtherEditorPreviewing) => {
                self.notice.set_label(
                    "A settings picker or another window is previewing; changes here wait until \
                     it saves or reverts.",
                );
                self.notice.remove_css_class("failure");
            }
            None => {}
        }
        self.notice.set_visible(view.notice.is_some());
        self.footer.show(view.unsaved, view.previewing);
    }

    fn draw_expansion(&self, view: &AppearancePanelView) {
        let focus = self.root.root().and_then(|root| root.focus());
        let fonts = match &view.expanded {
            Some(ExpandedView::Fonts(list)) => Some(list),
            _ => None,
        };
        let themes = match &view.expanded {
            Some(ExpandedView::Themes(list)) => Some(list),
            _ => None,
        };
        let catalog = match &view.expanded {
            Some(ExpandedView::Shaders(catalog)) => Some(catalog),
            _ => None,
        };
        match fonts {
            Some(list) => self.fonts.show_fonts(list),
            None => self.fonts.hide(),
        }
        match themes {
            Some(list) => self.themes.show_themes(list),
            None => self.themes.hide(),
        }
        self.rows.font.show_expanded(fonts.is_some());
        self.rows.theme.show_expanded(themes.is_some());
        self.shaders.show(
            &view.shaders.value,
            view.keyboard_row,
            catalog,
            &self.scroller,
        );
        let search = match (fonts, themes) {
            (Some(_), _) => Some(self.fonts.search()),
            (None, Some(_)) => Some(self.themes.search()),
            (None, None) => None,
        };
        let previous = self.search_shown.replace(search.cloned());
        if !self.open.get() || previous.as_ref() == search {
            return;
        }
        match search {
            Some(search) => {
                search.grab_focus();
            }
            None if previous.as_ref().is_some_and(|search| {
                focus.as_ref().is_some_and(|focus| within(focus, search))
            }) =>
            {
                self.root.grab_focus();
            }
            None => (),
        }
    }

    fn row_widget(&self, row: AppearanceRow) -> Option<&gtk4::Box> {
        let rows = &self.rows;
        Some(match row {
            AppearanceRow::Font => &rows.font.root,
            AppearanceRow::Size => &rows.size.root,
            AppearanceRow::Theme => &rows.theme.root,
            AppearanceRow::Padding => &rows.padding.root,
            AppearanceRow::Opacity => &rows.opacity.root,
            AppearanceRow::Shaders => &rows.shaders.root,
            AppearanceRow::Animation => &rows.animation.root,
            AppearanceRow::ShaderFps => &rows.shader_fps.root,
            AppearanceRow::TabTitle => &rows.tab_title.root,
            AppearanceRow::Shader(_) | AppearanceRow::AddShader => return None,
        })
    }
}

impl SlotPanel for AppearancePanelWidget {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    /// Takes the keyboard and reads the Ghostty configuration and choice lists again.
    fn opened(&self) {
        self.open.set(true);
        self.panel.borrow_mut().open();
        self.load_choices();
        self.root.grab_focus();
        self.changed();
    }

    /// Drops unsaved changes and stops moving the cursor.
    fn closed(&self) {
        self.open.set(false);
        self.panel.borrow_mut().close();
        self.changed();
    }
}

impl Rows {
    fn new(send: &CommandSender) -> Self {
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
        let padding_stepper = Stepper::new(&padding.end, "px", AppearanceRow::Padding, send);
        let opacity = ValueRow::new("Opacity").with_chip(send, AppearanceField::Opacity);
        let (opacity_scale, opacity_value) = opacity_control(&opacity.end, send);
        let shaders = ValueRow::new("Shaders").with_chip(send, AppearanceField::Shaders);
        let animation = ValueRow::new("Animation").with_chip(send, AppearanceField::Animation);
        let animation_choice = animation_control(&animation.end, send);
        let shader_fps = ValueRow::new("Shader rate").with_chip(send, AppearanceField::ShaderFps);
        let shader_fps_choice = shader_fps_control(&shader_fps.end, send);
        let tab_title = ValueRow::new("Tab title");
        let tab_title_choices = tab_title_control(&tab_title.end, send);
        Self {
            font,
            size,
            size_stepper,
            theme,
            theme_swatch,
            padding,
            padding_stepper,
            opacity,
            opacity_scale,
            opacity_value,
            shaders,
            animation,
            animation_choice,
            shader_fps,
            shader_fps_choice,
            tab_title,
            tab_title_choices,
        }
    }
}

async fn follow_editor(this: Weak<AppearancePanelWidget>, mut editor: AppearanceEditor) {
    while let Ok(state) = editor.changed().await {
        let Some(view) = this.upgrade() else { return };
        view.panel.borrow_mut().observe(state);
        view.changed();
    }
}

fn tab_title_toggled(
    send: CommandSender,
    mode: TerminalTabTitleMode,
) -> impl Fn(&gtk4::ToggleButton) {
    move |button| {
        if button.is_active() {
            send(AppearanceCommand::SetTabTitle(mode));
        }
    }
}

fn command_sender(this: Weak<AppearancePanelWidget>) -> CommandSender {
    Rc::new(move |command| {
        if let Some(view) = this.upgrade() {
            view.command(command);
        }
    })
}

fn close_handler(this: Weak<AppearancePanelWidget>) -> impl Fn() {
    move || {
        if let Some(view) = this.upgrade() {
            (view.hooks.close)();
        }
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

fn animation_control(parent: &gtk4::Box, send: &CommandSender) -> gtk4::DropDown {
    let labels: Vec<&str> = ANIMATION_CHOICES.map(animation_label).to_vec();
    let animation_choice = gtk4::DropDown::from_strings(&labels);
    animation_choice.set_focus_on_click(false);
    animation_choice.add_css_class("appearance-dropdown");
    animation_choice.connect_selected_notify({
        let send = Rc::clone(send);
        move |dropdown| {
            let chosen = usize::try_from(dropdown.selected())
                .ok()
                .and_then(|position| ANIMATION_CHOICES.get(position));
            if let Some(animate) = chosen {
                send(AppearanceCommand::SetAnimation(*animate));
            }
        }
    });
    parent.append(&animation_choice);
    animation_choice
}

fn shader_fps_control(parent: &gtk4::Box, send: &CommandSender) -> gtk4::DropDown {
    let labels: Vec<String> = ShaderFrameRate::CHOICES.map(shader_fps_label).to_vec();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let choice = gtk4::DropDown::from_strings(&labels);
    choice.set_focus_on_click(false);
    choice.add_css_class("appearance-dropdown");
    choice.connect_selected_notify({
        let send = Rc::clone(send);
        move |dropdown| {
            let chosen = usize::try_from(dropdown.selected())
                .ok()
                .and_then(|position| ShaderFrameRate::CHOICES.get(position));
            if let Some(rate) = chosen {
                send(AppearanceCommand::SetShaderFps(*rate));
            }
        }
    });
    parent.append(&choice);
    choice
}

fn tab_title_control(
    parent: &gtk4::Box,
    send: &CommandSender,
) -> Vec<(TerminalTabTitleMode, gtk4::ToggleButton)> {
    let segmented = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(2)
        .css_classes(["appearance-segmented"])
        .build();
    let mut tab_title_choices = Vec::new();
    let mut first: Option<gtk4::ToggleButton> = None;
    for (mode, label) in TAB_TITLE_CHOICES {
        let button = gtk4::ToggleButton::builder()
            .label(label)
            .focus_on_click(false)
            .build();
        if let Some(first) = &first {
            button.set_group(Some(first));
        } else {
            first = Some(button.clone());
        }
        button.connect_toggled(tab_title_toggled(Rc::clone(send), mode));
        segmented.append(&button);
        tab_title_choices.push((mode, button));
    }
    parent.append(&segmented);
    tab_title_choices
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
    fn new(send: &CommandSender) -> Self {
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

    fn show(&self, unsaved: usize, previewing: bool) {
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

fn heading(close: impl Fn() + 'static) -> gtk4::Box {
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
            .label("Previews in every window")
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

/// Whether `widget` is `container` or inside it.
fn within(widget: &gtk4::Widget, container: &impl IsA<gtk4::Widget>) -> bool {
    widget == container.upcast_ref() || widget.is_ancestor(container)
}

/// Whether `widget` takes typed text for a search.
fn in_search(widget: &gtk4::Widget) -> bool {
    widget.is::<gtk4::SearchEntry>() || widget.ancestor(gtk4::SearchEntry::static_type()).is_some()
}

/// The whole percent nearest the slider's `value`.
fn opacity_near(value: f64) -> Option<Opacity> {
    (Opacity::MIN..=Opacity::MAX)
        .find(|percent| f64::from(*percent) + 0.5 > value)
        .and_then(|percent| Opacity::try_new(percent).ok())
}

/// An editor error as a sentence for the panel.
fn sentence(error: &AppearanceEditError) -> String {
    let message = error.to_string();
    let mut characters = message.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}
