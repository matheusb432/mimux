use std::time::{Duration, Instant};

use mimux_client::local_server::{pet_state::PetStateDirectory, usage_display};
use serde::{Deserialize, Serialize};

use super::{
    super::{
        menu::{MenuAction, MenuSettings, MenuStatus},
        monitor::{Monitor, MonitorLayout},
        place::{Drag, ScreenRect, WindowPosition, centre, default_position},
        saved,
        scale::{PixelRepeat, Scale},
        window::{DeskInput, DeskWindow, monitor_layout, picker::BoundsPicker},
    },
    TrackedUsage, UsageMonitor,
    accounts_shown::{AccountVisibility, AccountsShown},
};
use crate::{FrameSize, accounts::AccountName, canvas::Canvas};

pub(in super::super) mod attachment;
pub(in super::super) mod scale;
pub(in super::super) mod tag;
use attachment::{Attachment, PetAnchor};
use scale::WidgetScale;
use tag::{TagChrome, TagRow, WidgetStyle};

const CLICK_TRAVEL_PX_MAX: u32 = 4;
/// How often the line takes up account choices other settings surfaces saved. The desk's hidden
/// check already wakes its loop more often than this.
const SAVED_ACCOUNTS_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// A press on the line, which becomes a drag once the pointer travels.
#[derive(Clone, Copy, Debug)]
struct Press {
    drag: Drag,
    pointer_start: (i32, i32),
    travel_px_max: u32,
}

impl Press {
    fn begin(pointer: (i32, i32), window_start: WindowPosition) -> Self {
        Self {
            drag: Drag::begin(pointer, window_start),
            pointer_start: pointer,
            travel_px_max: 0,
        }
    }

    fn move_to(&mut self, pointer: (i32, i32)) -> WindowPosition {
        let travel_px = self
            .pointer_start
            .0
            .abs_diff(pointer.0)
            .max(self.pointer_start.1.abs_diff(pointer.1));
        self.travel_px_max = self.travel_px_max.max(travel_px);
        self.drag.window_at(pointer)
    }

    fn is_click(&self, scale: WidgetScale) -> bool {
        f64::from(self.travel_px_max)
            <= f64::from(CLICK_TRAVEL_PX_MAX) * f64::from(scale.factor().max(1.0))
    }
}

struct Release {
    position: WindowPosition,
    is_click: bool,
}

/// What a poll of the line asks the desk to do.
#[derive(Default)]
pub(in super::super) struct WidgetPoll {
    /// The actions its menu chose for the desk to carry out.
    pub(in super::super) inputs: Vec<DeskInput>,
    /// A click opens the sessions dashboard beside the line, here.
    pub(in super::super) dashboard_near: Option<ScreenRect>,
    /// The line's menu opens the settings window beside the line, here.
    pub(in super::super) settings_near: Option<ScreenRect>,
}

pub(in super::super) struct UsageWidget {
    window: DeskWindow,
    placement: Placement,
    /// Where the placement and the account choices are saved, if the environment names it.
    state: Option<PetStateDirectory>,
    /// The saved account choices, which other settings surfaces also change.
    accounts_shown: AccountsShown,
    next_saved_accounts_check: Instant,
    position_drawn: WindowPosition,
    press: Option<Press>,
    chrome: TagChrome,
    canvas: Canvas,
    rows_painted: Option<Vec<TagRow>>,
    /// The accounts the widget last drew, by name.
    accounts_drawn: Vec<AccountName>,
    is_present_forced: bool,
    is_window_visible: bool,
}

impl UsageWidget {
    pub(in super::super) fn open(
        pet_position: WindowPosition,
        pet_size: FrameSize,
        pet_position_legacy: WindowPosition,
        pet_monitor: &Monitor,
        pet_scale: Scale,
    ) -> anyhow::Result<Self> {
        let saved = saved::load::<SavedPlacement>(saved::USAGE_WIDGET_FILE_NAME);
        let state = saved::state_directory();
        let accounts_shown = state
            .as_ref()
            .map(usage_display::read_accounts_shown)
            .map(AccountsShown::from)
            .unwrap_or_default();
        let layout = monitor_layout()?;
        let scale = saved
            .as_ref()
            .and_then(SavedPlacement::scale)
            .unwrap_or_else(|| WidgetScale::from_pet_scale(pet_scale));
        let chrome = TagChrome::at(scale);
        let rows = [TagRow::message(LINE_PLACEHOLDER)];
        let size = tag::size(&rows, &chrome, WidgetStyle::default())?;
        let placement = saved
            .map_or_else(
                || Placement::near_pet(pet_position, pet_size, pet_monitor, size),
                |saved| saved.resolve(pet_position_legacy, &layout, size),
            )
            .follow(&layout, size);
        let placement = Placement { scale, ..placement };
        let window = DeskWindow::open(size, PixelRepeat::One, placement.position, "Clawd usage")?;
        let mut widget = Self {
            window,
            position_drawn: placement.position,
            placement,
            state,
            accounts_shown,
            next_saved_accounts_check: Instant::now() + SAVED_ACCOUNTS_CHECK_INTERVAL,
            press: None,
            chrome,
            canvas: Canvas::new(usize::from(size.width_px), usize::from(size.height_px)),
            rows_painted: None,
            accounts_drawn: Vec::new(),
            is_present_forced: true,
            is_window_visible: false,
        };
        widget.window.hide()?;
        widget.save();
        Ok(widget)
    }

    pub(in super::super) fn is_menu_open(&self) -> bool {
        self.window.is_menu_open()
    }

    pub(in super::super) fn is_visible(&self) -> bool {
        self.placement.is_visible
    }

    pub(in super::super) fn is_dragging(&self) -> bool {
        self.press.is_some()
    }

    pub(in super::super) fn style(&self) -> WidgetStyle {
        self.placement.style
    }

    pub(in super::super) fn attachment(&self) -> Attachment {
        self.placement.attachment
    }

    pub(in super::super) fn is_five_hour_shown(&self) -> bool {
        self.placement.is_five_hour_shown
    }

    pub(in super::super) fn scale(&self) -> WidgetScale {
        self.placement.scale
    }

    pub(in super::super) fn accounts_shown(&self) -> &AccountsShown {
        &self.accounts_shown
    }

    pub(in super::super) fn accounts_drawn(&self) -> &[AccountName] {
        &self.accounts_drawn
    }

    /// Saves one account's choice beside the choices other settings surfaces saved.
    pub(in super::super) fn set_account_visibility(
        &mut self,
        name: AccountName,
        visibility: AccountVisibility,
    ) {
        let Some(state) = &self.state else {
            let accounts_shown = self.accounts_shown.with_visibility(name, visibility);
            self.follow_accounts_shown(accounts_shown);
            return;
        };
        match usage_display::save_account_visibility_in(state, name.into(), visibility) {
            Ok(accounts_shown) => self.follow_accounts_shown(accounts_shown.into()),
            Err(error) => eprintln!(
                "could not save the usage widget's account choice: {:#}",
                anyhow::Error::from(error)
            ),
        }
    }

    /// Takes up the account choices saved now, as another settings surface may have changed them,
    /// once a check is due.
    pub(in super::super) fn follow_saved_accounts(&mut self) {
        let now = Instant::now();
        if now < self.next_saved_accounts_check {
            return;
        }
        self.next_saved_accounts_check = now + SAVED_ACCOUNTS_CHECK_INTERVAL;
        if let Some(state) = &self.state {
            let accounts_shown = usage_display::read_accounts_shown(state).into();
            self.follow_accounts_shown(accounts_shown);
        }
    }

    fn follow_accounts_shown(&mut self, accounts_shown: AccountsShown) {
        if accounts_shown != self.accounts_shown {
            self.accounts_shown = accounts_shown;
            self.is_present_forced = true;
        }
    }

    pub(in super::super) fn set_scale(&mut self, scale: WidgetScale) {
        self.placement.scale = scale;
        self.chrome = TagChrome::at(scale);
        self.press = None;
        self.rows_painted = None;
        self.is_present_forced = true;
        self.save();
    }

    pub(in super::super) fn set_five_hour_shown(&mut self, is_shown: bool) {
        self.placement.is_five_hour_shown = is_shown;
        self.is_present_forced = true;
        self.save();
    }

    pub(in super::super) fn set_style(&mut self, style: WidgetStyle) {
        self.placement.style = style;
        self.is_present_forced = true;
        self.save();
    }

    pub(in super::super) fn set_attachment(&mut self, attachment: Attachment) {
        self.placement.attachment = attachment;
        self.press = None;
        self.save();
    }

    pub(in super::super) fn set_visible(&mut self, is_visible: bool) -> anyhow::Result<()> {
        self.placement.is_visible = is_visible;
        self.is_present_forced = true;
        if !is_visible {
            self.press = None;
            self.set_window_visible(false)?;
        }
        self.save();
        Ok(())
    }

    pub(in super::super) fn reset_position(&mut self) -> anyhow::Result<()> {
        self.placement.attachment = Attachment::Free;
        let size = self.window.size();
        self.placement.monitor = self.window.monitor_layout()?.primary().clone();
        self.placement.position = default_position(
            self.placement.monitor.rect,
            u32::from(size.width_px),
            u32::from(size.height_px),
        );
        self.press = None;
        self.window.move_to(self.placement.position)?;
        self.position_drawn = self.placement.position;
        self.save();
        Ok(())
    }

    pub(in super::super) fn wait_for_input(
        &mut self,
        pet: &mut DeskWindow,
        picker: Option<&mut BoundsPicker>,
        timeout: Duration,
    ) -> anyhow::Result<()> {
        self.window.wait_for_input(pet, picker, timeout)
    }

    /// Follows the line's monitor to where it is now and fits the line on it. While no monitor is
    /// on, the line stays put for them to come back.
    pub(in super::super) fn fit_on_screen(&mut self) -> anyhow::Result<()> {
        let Some(layout) = self.window.monitor_layout_if_on()? else {
            return Ok(());
        };
        let placement = self.placement.clone().follow(&layout, self.window.size());
        if placement.position != self.placement.position && placement.attachment == Attachment::Free
        {
            self.window.move_to(placement.position)?;
            self.position_drawn = placement.position;
        }
        if placement != self.placement {
            self.placement = placement;
            self.save();
        }
        Ok(())
    }

    /// `menu_status` says what the line's menu shows above its rows, should it open.
    pub(in super::super) fn poll(
        &mut self,
        settings: MenuSettings,
        menu_status: impl Fn() -> MenuStatus,
    ) -> anyhow::Result<WidgetPoll> {
        let mut poll = WidgetPoll::default();
        let mut target = None;
        let mut is_released = false;
        for input in self.window.poll_events()? {
            match input {
                DeskInput::GrabStart { pointer, .. } => {
                    self.press = Some(Press::begin(pointer, self.position_drawn));
                }
                DeskInput::PointerMoved { pointer, .. } => {
                    target = self
                        .press
                        .as_mut()
                        .map(|press| press.move_to(pointer))
                        .or(target);
                }
                DeskInput::GrabEnd { pointer, .. } => {
                    let release = self.release(pointer);
                    let is_click = release.as_ref().is_some_and(|release| release.is_click);
                    let is_free = self.placement.attachment == Attachment::Free;
                    target = release
                        .as_ref()
                        .map(|release| release.position)
                        .or(target)
                        .filter(|_| !is_click || is_free);
                    poll.dashboard_near = is_click.then(|| self.rect()).or(poll.dashboard_near);
                    is_released = true;
                }
                DeskInput::MenuRequested { pointer, .. } => {
                    target = self
                        .press
                        .take()
                        .map(|press| press.drag.window_at(pointer))
                        .or(target);
                    is_released = true;
                    self.window.open_menu(pointer, settings, &menu_status());
                }
                DeskInput::Action(MenuAction::OpenSessions)
                | DeskInput::Chosen {
                    action: MenuAction::OpenSessions,
                    ..
                } => {
                    poll.dashboard_near = Some(self.rect());
                }
                DeskInput::Action(MenuAction::OpenSettings)
                | DeskInput::Chosen {
                    action: MenuAction::OpenSettings,
                    ..
                } => {
                    poll.settings_near = Some(self.rect());
                }
                input @ (DeskInput::Action(_) | DeskInput::Chosen { .. }) => {
                    poll.inputs.push(input);
                }
                DeskInput::Exposed => self.is_present_forced = true,
                DeskInput::Crossed { .. } | DeskInput::MonitorsChanged => {}
            }
        }
        if self.placement.attachment == Attachment::PetFeet
            && self
                .press
                .is_some_and(|press| press.is_click(self.placement.scale))
        {
            target = None;
        }
        if let Some(position) = target {
            self.placement.attachment = Attachment::Free;
            self.window.move_to(position)?;
            self.window.raise()?;
            self.placement.position = position;
            self.position_drawn = position;
        }
        if is_released {
            let size = self.window.size();
            self.placement.monitor = self
                .window
                .monitor_layout()?
                .at(centre(
                    self.placement.position,
                    u32::from(size.width_px),
                    u32::from(size.height_px),
                ))
                .clone();
            self.save();
        }
        Ok(poll)
    }

    /// Ends a press where the line stays put after a click and follows the pointer after a drag.
    fn release(&mut self, pointer: (i32, i32)) -> Option<Release> {
        let mut press = self.press.take()?;
        let dragged = press.move_to(pointer);
        let is_click = press.is_click(self.placement.scale);
        Some(Release {
            position: if is_click {
                press.drag.window_at(press.pointer_start)
            } else {
                dragged
            },
            is_click,
        })
    }

    fn rect(&self) -> ScreenRect {
        let size = self.window.size();
        ScreenRect {
            x: self.position_drawn.x,
            y: self.position_drawn.y,
            width: u32::from(size.width_px),
            height: u32::from(size.height_px),
        }
    }

    /// Draws the usage `monitor` holds for the accounts the user's choice shows.
    pub(in super::super) fn present(
        &mut self,
        monitor: &UsageMonitor,
        anchor: Option<&PetAnchor>,
    ) -> anyhow::Result<()> {
        let usage = &monitor.view(std::time::SystemTime::now());
        self.accounts_drawn = self.accounts_shown.drawn(usage);
        let rows = tag::tag_rows(
            usage,
            &self.accounts_shown,
            self.placement.is_five_hour_shown,
        );
        if !self.is_visible() || rows.is_empty() {
            self.set_window_visible(false)?;
            return Ok(());
        }
        let size = tag::size(&rows, &self.chrome, self.placement.style)?;
        if size != self.window.size() {
            self.window
                .configure(size, PixelRepeat::One, self.position_drawn)?;
            self.fit_on_screen()?;
            self.save();
        }
        self.follow_pet(anchor)?;
        self.set_window_visible(true)?;
        if !self.is_present_forced && self.rows_painted.as_ref() == Some(&rows) {
            return Ok(());
        }
        self.canvas = Canvas::new(usize::from(size.width_px), usize::from(size.height_px));
        tag::paint(
            &mut self.canvas,
            &rows,
            &mut self.chrome,
            self.placement.style,
        )?;
        self.window.present(&self.canvas)?;
        self.rows_painted = Some(rows);
        self.is_present_forced = false;
        Ok(())
    }

    fn set_window_visible(&mut self, is_visible: bool) -> anyhow::Result<()> {
        if self.is_window_visible == is_visible {
            return Ok(());
        }
        if is_visible {
            self.fit_on_screen()?;
            self.window.show()?;
            self.is_present_forced = true;
        } else {
            self.press = None;
            self.window.hide()?;
        }
        self.is_window_visible = is_visible;
        Ok(())
    }

    fn follow_pet(&mut self, anchor: Option<&PetAnchor>) -> anyhow::Result<()> {
        if self.press.is_some() {
            return Ok(());
        }
        let position = match (self.placement.attachment, anchor) {
            (Attachment::PetFeet, Some(anchor)) => attachment::position(anchor, self.window.size()),
            _ => self.placement.position,
        };
        if position != self.position_drawn {
            self.window.move_to(position)?;
            self.position_drawn = position;
        }
        Ok(())
    }

    /// Saves the placement and takes up the account choices saved beside it.
    fn save(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        match usage_display::save_placement(state, &self.placement) {
            Ok(accounts_shown) => self.follow_accounts_shown(accounts_shown.into()),
            Err(error) => eprintln!(
                "could not save the usage widget's placement: {:#}",
                anyhow::Error::from(error)
            ),
        }
    }
}

/// How the settings window previews the widget: its look, size, and what it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetPreview<'a> {
    pub style: WidgetStyle,
    pub is_five_hour_shown: bool,
    pub scale: WidgetScale,
    pub accounts_shown: &'a AccountsShown,
}

/// The widget as it draws `usage` with `preview`'s settings, for the settings window to preview.
pub fn usage_widget_canvas(
    usage: &TrackedUsage,
    preview: &WidgetPreview<'_>,
) -> anyhow::Result<Option<Canvas>> {
    let WidgetPreview {
        style,
        is_five_hour_shown,
        scale,
        accounts_shown,
    } = *preview;
    let mut chrome = TagChrome::at(scale);
    let rows = tag::tag_rows(usage, accounts_shown, is_five_hour_shown);
    if rows.is_empty() {
        return Ok(None);
    }
    let size = tag::size(&rows, &chrome, style)?;
    let mut canvas = Canvas::new(usize::from(size.width_px), usize::from(size.height_px));
    tag::paint(&mut canvas, &rows, &mut chrome, style)?;
    Ok(Some(canvas))
}

/// Sizes the line before its first usage sample arrives.
const LINE_PLACEHOLDER: &str = "Loading usage";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Placement {
    position: WindowPosition,
    is_visible: bool,
    /// The monitor holding the line, which it follows when monitors join, leave, or move.
    monitor: Monitor,
    style: WidgetStyle,
    attachment: Attachment,
    /// Whether each row shows the 5-hour window beside its week.
    is_five_hour_shown: bool,
    #[serde(rename = "scale_percent")]
    scale: WidgetScale,
}

impl Placement {
    fn near_pet(
        pet_position: WindowPosition,
        pet_size: FrameSize,
        pet_monitor: &Monitor,
        size: FrameSize,
    ) -> Self {
        let monitor = pet_monitor.rect;
        let mut position = WindowPosition {
            x: pet_position
                .x
                .saturating_add((i32::from(pet_size.width_px) - i32::from(size.width_px)) / 2),
            y: pet_position.y.saturating_add(i32::from(pet_size.height_px)),
        };
        if i64::from(position.y) + i64::from(size.height_px)
            > i64::from(monitor.y) + i64::from(monitor.height)
        {
            position.y = pet_position.y.saturating_sub(i32::from(size.height_px));
        }
        Self {
            position: monitor.fit(
                position,
                u32::from(size.width_px),
                u32::from(size.height_px),
            ),
            is_visible: true,
            monitor: pet_monitor.clone(),
            style: WidgetStyle::default(),
            attachment: Attachment::default(),
            is_five_hour_shown: false,
            scale: WidgetScale::default(),
        }
    }

    /// Carries the line to where its monitor is in `layout`, or to the primary monitor once its
    /// monitor is gone, and settles it there.
    fn follow(self, layout: &MonitorLayout, size: FrameSize) -> Self {
        let monitor = layout.find(&self.monitor.name);
        let position = self.monitor.rect.carry_to(monitor.rect, self.position);
        Self {
            position: monitor.rect.settle(
                position,
                u32::from(size.width_px),
                u32::from(size.height_px),
            ),
            monitor: monitor.clone(),
            ..self
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SavedPlacement {
    Absolute {
        position: WindowPosition,
        is_visible: bool,
        /// Older files lack it; their line belongs to the monitor under it.
        monitor: Option<Monitor>,
        #[serde(default)]
        style: WidgetStyle,
        #[serde(default)]
        attachment: Attachment,
        #[serde(default)]
        is_five_hour_shown: bool,
        /// Older files lack it; their widget drew at Clawd's size. Older still files name a
        /// retired size of the widget's own `scale`, which Clawd's size replaced.
        #[serde(rename = "scale_percent")]
        scale: Option<WidgetScale>,
    },
    Relative {
        offset_x_px: i32,
        offset_y_px: i32,
        is_visible: bool,
    },
}

impl SavedPlacement {
    fn scale(&self) -> Option<WidgetScale> {
        match self {
            Self::Absolute { scale, .. } => *scale,
            Self::Relative { .. } => None,
        }
    }

    fn resolve(
        self,
        pet_position: WindowPosition,
        layout: &MonitorLayout,
        size: FrameSize,
    ) -> Placement {
        let (position, is_visible, monitor, style, attachment, is_five_hour_shown) = match self {
            Self::Absolute {
                position,
                is_visible,
                monitor,
                style,
                attachment,
                is_five_hour_shown,
                scale: _,
            } => (
                position,
                is_visible,
                monitor,
                style,
                attachment,
                is_five_hour_shown,
            ),
            Self::Relative {
                offset_x_px,
                offset_y_px,
                is_visible,
            } => (
                WindowPosition {
                    x: pet_position.x.saturating_add(offset_x_px),
                    y: pet_position.y.saturating_add(offset_y_px),
                },
                is_visible,
                None,
                WidgetStyle::default(),
                Attachment::default(),
                false,
            ),
        };
        let monitor = monitor.unwrap_or_else(|| {
            layout
                .at(centre(
                    position,
                    u32::from(size.width_px),
                    u32::from(size.height_px),
                ))
                .clone()
        });
        Placement {
            position,
            is_visible,
            monitor,
            style,
            attachment,
            is_five_hour_shown,
            scale: WidgetScale::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_without_travel_is_a_click_and_travel_makes_it_a_drag() {
        let start = WindowPosition { x: 100, y: 50 };
        let mut press = Press::begin((10, 10), start);
        assert_eq!(press.move_to((13, 12)), WindowPosition { x: 103, y: 52 });
        let size = |percent| WidgetScale::try_from(percent).unwrap();
        assert!(press.is_click(WidgetScale::ONE));
        press.move_to((10, 10));
        assert!(press.is_click(WidgetScale::ONE));
        press.move_to((15, 10));
        assert!(!press.is_click(WidgetScale::ONE));
        assert!(!press.is_click(size(50)));
        assert!(press.is_click(size(150)));
    }
}
