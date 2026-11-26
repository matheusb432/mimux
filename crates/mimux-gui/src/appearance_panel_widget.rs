//! The Appearance panel in the window's side panel slot, after the MUX-0287 grouped list pick:
//! the Editing row, which picks the window whose values the rows edit, starting with the one that
//! shows the panel, then titled groups of rows (Shaders, Text, Colors, Window, Tabs) where a
//! custom value carries a `custom ↺` chip that returns it to Ghostty's and an amber bar marks an
//! unsaved one, the shader roles' rows, whose strip opens over the terminal, font and theme lists
//! that expand in place, and Revert and Save beside the unsaved count.
//!
//! [`AppearancePanel`] decides; this view draws it, turns input into its commands, previews the
//! draft once it settles, after [`AppearancePanel::preview_delay`], and sends its requests to the
//! window's [`AppearanceEditor`] one at a time. The panel takes the keyboard while it shows: arrows
//! move between rows and step values, Enter expands a row's list or opens a role's strip,
//! Backspace returns a value to Ghostty's, Ctrl+S saves, and Esc closes the strip or collapses a
//! list and then closes the panel. Its errors show in the panel.

mod choice_list;
mod rows;
mod shader_list;
mod shader_strip;
mod swatch;

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::{
    appearance_choices::{
        AppearanceChoices, ChoiceReadError, ShaderFiles, load_appearance_choices,
    },
    appearance_panel::{
        AppearanceCommand, AppearancePanel, AppearancePanelView, EditorRequest, ExpandedView,
        PanelEffect, PanelNotice,
    },
    desktop::appearance::AppearanceEditor,
    key_classes::{is_plain, main_key},
};
use mimux_models::ghostty::DesktopWindow;

pub(crate) use self::shader_strip::ShaderStrip;
use self::{
    choice_list::ChoiceList,
    rows::{Footer, Rows, heading},
    shader_list::ShaderList,
};
use crate::{
    overlay_layer::OverlayLayer, sentence::capitalized, shader_pictures::ShaderPictures,
    side_panel_view::SlotPanel,
};

const PANEL_WIDTH_MIN_PX: i32 = 280;

pub(crate) type CommandSender = Rc<dyn Fn(AppearanceCommand)>;

/// What the panel needs from the window's composition.
pub(crate) struct AppearanceLink {
    pub(crate) editor: AppearanceEditor,
    /// Mimux's configuration, which names the shader catalog.
    pub(crate) configuration: PathBuf,
    /// The shader files the catalog describes.
    pub(crate) shader_files: ShaderFiles,
    /// Reads the choice lists off the GTK main thread.
    pub(crate) runtime: tokio::runtime::Handle,
    /// The window that shows the panel, whose values it edits first.
    pub(crate) window: DesktopWindow,
}

/// What the panel asks of the window.
pub(crate) struct AppearanceHooks {
    /// Hides the panel, as its close button and Esc ask.
    pub(crate) close: Box<dyn Fn()>,
    /// Moves the cursor custom shaders read while a previewed shader follows it.
    pub(crate) cursor_motion: Box<dyn Fn(bool)>,
    /// The strip over the window's terminal where shaders are chosen; without it, a role's row
    /// opens nothing.
    pub(crate) strip: Option<Rc<ShaderStrip>>,
    /// The shaders' pictures, which the strip and the roles' rows show.
    pub(crate) pictures: Option<Rc<ShaderPictures>>,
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
    shader_files: ShaderFiles,
    runtime: tokio::runtime::Handle,
    hooks: AppearanceHooks,
    /// Widgets change while drawing; their signals are not the user's.
    drawing: Cell<bool>,
    open: Cell<bool>,
    loading_choices: Cell<bool>,
    scheduled_revision: Cell<u64>,
    cursor_moving: Cell<bool>,
    search_shown: RefCell<Option<gtk4::SearchEntry>>,
    /// Whether the next draw shows a command's result, which scrolls to the keyboard's row;
    /// an editor's reply or a published state leaves the scroll where the user put it.
    follows_command: Cell<bool>,
}

impl AppearancePanelWidget {
    /// A panel whose choice lists open on `layer`.
    pub(crate) fn new(
        layer: &OverlayLayer,
        link: AppearanceLink,
        hooks: AppearanceHooks,
    ) -> Rc<Self> {
        let AppearanceLink {
            editor,
            configuration,
            shader_files,
            runtime,
            window,
        } = link;
        let view = Rc::new_cyclic(|this: &Weak<Self>| {
            let send = command_sender(this.clone());
            let close = close_handler(this.clone());
            let fonts = ChoiceList::new("Search fonts", &send);
            let themes = ChoiceList::new("Search themes", &send);
            let shaders = ShaderList::new(&send, hooks.pictures.clone());
            if let Some(strip) = &hooks.strip {
                strip.connect(&send, hooks.pictures.clone());
            }
            let rows = Rows::new(layer, &send);
            let footer = Footer::new(&send);
            let notice = gtk4::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .visible(false)
                .css_classes(["appearance-notice"])
                .build();
            let body = rows.groups(
                fonts.widget().upcast_ref(),
                themes.widget().upcast_ref(),
                shaders.widget().upcast_ref(),
            );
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
            root.append(&heading(window, close));
            root.append(&notice);
            root.append(&scroller);
            root.append(footer.widget());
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
                panel: RefCell::new(AppearancePanel::new(editor.state(), window)),
                editor,
                configuration,
                shader_files,
                runtime,
                hooks,
                drawing: Cell::new(false),
                open: Cell::new(false),
                loading_choices: Cell::new(false),
                scheduled_revision: Cell::new(0),
                cursor_moving: Cell::new(false),
                search_shown: RefCell::new(None),
                follows_command: Cell::new(false),
            }
        });
        view.install_keys();
        view.follow(view.editor.clone());
        view.follow_pictures();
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
        let typing = in_search(&focus);
        let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        let command = match main_key(key) {
            gdk::Key::s | gdk::Key::S if control => AppearanceCommand::Save,
            _ if !is_plain(modifiers) => return glib::Propagation::Proceed,
            gdk::Key::Escape => AppearanceCommand::Dismiss,
            _ if !typing && &focus != self.root.upcast_ref::<gtk4::Widget>() => {
                return glib::Propagation::Proceed;
            }
            gdk::Key::Up => AppearanceCommand::Up,
            gdk::Key::Down => AppearanceCommand::Down,
            gdk::Key::Return => AppearanceCommand::Activate,
            gdk::Key::Left if !typing => AppearanceCommand::Left,
            gdk::Key::Right if !typing => AppearanceCommand::Right,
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

    /// Applies `command` as the panel's keys and clicks do; a closed panel, which dropped its
    /// draft, takes none, such as a click on the strip or a row while the panel fades out.
    pub(crate) fn command(&self, command: AppearanceCommand) {
        if self.drawing.get() || !self.open.get() {
            return;
        }
        let effect = self.panel.borrow_mut().command(command);
        if effect == Some(PanelEffect::ClosePanel) {
            (self.hooks.close)();
            return;
        }
        self.follows_command.set(true);
        self.changed();
    }

    /// Redraws while open, previews a settled draft, sends waiting requests, and moves the cursor
    /// for a previewed cursor shader. A closed panel keeps what it last drew while it leaves.
    fn changed(&self) {
        if self.open.get() {
            self.draw();
        }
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
        let delay = self.panel.borrow().preview_delay();
        glib::timeout_add_local_once(delay, move || {
            if let Some(view) = this.upgrade() {
                view.panel.borrow_mut().preview_due(revision);
                view.send_requests();
            }
        });
    }

    /// Sends the panel's next request unless one is in flight; its answer sends the next.
    fn send_requests(&self) {
        let Some(request) = self.panel.borrow_mut().next_request() else {
            return;
        };
        let editor = self.editor.clone();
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
            if let Err(error) = &answer
                && !view.open.get()
            {
                eprintln!("the closed Appearance panel's request failed: {error}");
            }
            let retry = view
                .panel
                .borrow_mut()
                .finished(answer.map_err(|error| capitalized(&error.to_string())));
            if let Some(delay) = retry {
                view.retry_revert_after(delay);
            }
            view.changed();
        });
    }

    fn retry_revert_after(&self, delay: Duration) {
        let this = self.this.clone();
        glib::timeout_add_local_once(delay, move || {
            if let Some(view) = this.upgrade() {
                view.panel.borrow_mut().retry_revert();
                view.send_requests();
            }
        });
    }

    fn follow_cursor_motion(&self) {
        let moving = self.open.get() && self.panel.borrow().cursor_motion();
        if self.cursor_moving.replace(moving) != moving {
            (self.hooks.cursor_motion)(moving);
        }
    }

    /// Draws the roles' rows again as their pictures arrive.
    fn follow_pictures(&self) {
        if let Some(pictures) = &self.hooks.pictures {
            pictures.connect_changed(drawn_while_open(self.this.clone()));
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
        let reading = self.runtime.spawn(load_appearance_choices(
            self.configuration.clone(),
            self.shader_files.clone(),
        ));
        let this = self.this.clone();
        glib::spawn_future_local(async move {
            let read = reading.await;
            let Some(view) = this.upgrade() else {
                return;
            };
            view.loading_choices.set(false);
            let choices = read.unwrap_or_else(|error| {
                eprintln!("reading the appearance choices failed: {error}");
                AppearanceChoices::unread(&ChoiceReadError::Stopped)
            });
            view.panel.borrow_mut().set_choices(choices);
            view.changed();
        });
    }

    fn draw(&self) {
        let view = self.panel.borrow().view();
        let follows_command = self.follows_command.take();
        self.drawing.set(true);
        self.draw_view(&view, follows_command);
        self.drawing.set(false);
    }

    fn draw_view(&self, view: &AppearancePanelView, follows_command: bool) {
        self.rows.show(view);
        self.draw_expansion(view, follows_command);
        if follows_command
            && let Some(row) = view.keyboard_row.and_then(|row| self.rows.row_widget(row))
        {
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

    fn draw_expansion(&self, view: &AppearancePanelView, follows_command: bool) {
        let focus = self.root.root().and_then(|root| root.focus());
        let fonts = match &view.expanded {
            Some(ExpandedView::Fonts(list)) => Some(list),
            _ => None,
        };
        let themes = match &view.expanded {
            Some(ExpandedView::Themes(list)) => Some(list),
            _ => None,
        };
        let strip = match &view.expanded {
            Some(ExpandedView::Shaders(strip)) => Some(strip),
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
        self.rows.show_expanded(fonts.is_some(), themes.is_some());
        self.shaders.show(
            &view.shaders,
            view.keyboard_row,
            &self.scroller,
            follows_command,
        );
        if let Some(shader_strip) = &self.hooks.strip {
            shader_strip.show(strip.filter(|_| self.open.get()));
        }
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
}

impl SlotPanel for AppearancePanelWidget {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    /// Takes the keyboard and reads the Ghostty configuration and choice lists again.
    /// Starts showing from the top, editing the shown window's values.
    fn opened(&self) {
        self.open.set(true);
        self.panel.borrow_mut().open();
        self.scroller.vadjustment().set_value(0.0);
        self.load_choices();
        self.root.grab_focus();
        self.changed();
    }

    /// Drops unsaved changes, ends the panel's preview, closes the shader strip, and stops moving
    /// the cursor as the slot starts hiding the panel, since its motion may stop short when the
    /// window draws no frames. A closed panel draws nothing, so the strip closes here.
    fn closing(&self) {
        self.open.set(false);
        self.panel.borrow_mut().close();
        if let Some(strip) = &self.hooks.strip {
            strip.show(None);
        }
        self.changed();
    }
}

/// Draws the panel again while it is open.
fn drawn_while_open(view: Weak<AppearancePanelWidget>) -> impl Fn() {
    move || {
        if let Some(view) = view.upgrade()
            && view.open.get()
        {
            view.draw();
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

/// Whether `widget` is `container` or inside it.
fn within(widget: &gtk4::Widget, container: &impl IsA<gtk4::Widget>) -> bool {
    widget == container.upcast_ref() || widget.is_ancestor(container)
}

/// Whether `widget` takes typed text for a search.
fn in_search(widget: &gtk4::Widget) -> bool {
    widget.is::<gtk4::SearchEntry>() || widget.ancestor(gtk4::SearchEntry::static_type()).is_some()
}

#[cfg(test)]
mod tests;
