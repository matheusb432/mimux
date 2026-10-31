//! The usage widget's two looks, each a flat panel of Clawd's dark face with softly rounded
//! corners: **Block**, each account's name and bold weekly percentage, and **Card**, a table of
//! each week's meter, percentage, and reset. With the 5-hour window shown, Block adds its
//! percentage beside each weekly one and Card adds a row of its own under each week.

use serde::{Deserialize, Serialize};

use super::scale::WidgetScale;
use crate::{
    FrameSize,
    accounts::AccountName,
    canvas::{Canvas, Rgba, to_f32},
    desk::{
        chrome::{
            self, ALERT, CLAWD, FACE, FAINT, INK, LIP, MUTED, PixelRect,
            typeface::{Typesetter, Weight},
            whole_px,
        },
        usage::{TrackedUsage, UsageView, Utilization, WindowView, accounts_shown::AccountsShown},
    },
    panel_window::style::TEXT_SIZE,
};

/// Names the week of a lone account, where no account name stands.
const WEEK_LABEL: &str = "week";
const FIVE_HOUR_LABEL: &str = "5h";
const FIVE_HOUR_MISSING: &str = "–";
const FIVE_HOUR_UPDATING: &str = "updating";
const FIVE_HOUR_UNKNOWN: &str = "not reported";
/// The widest percentage, which every percentage column fits.
const PERCENT_WIDEST: &str = "100%";
const METER_CELL_COUNT: usize = 10;
/// A meter's width in regular text advances.
const METER_ADVANCES: usize = 8;
const SMALL_TEXT_RATIO: f32 = 13.0 / 15.0;
/// The panel's lengths at the 100% size, in screen pixels.
const LINE_PX: f32 = 20.0;
const PADDING_ACROSS_PX: f32 = 10.0;
const PADDING_DOWN_PX: f32 = 5.0;
const CORNER_RADIUS_PX: f32 = 7.0;
const BORDER_PX: f32 = 1.0;
const WEEKLY_METER_HEIGHT_PX: f32 = 6.0;
const FIVE_HOUR_METER_HEIGHT_PX: f32 = 4.0;
const METER_GAP_PX: f32 = 2.0;
const ACCOUNT_GAP_PX: f32 = 4.0;
/// Lets the desktop show faintly through the panel.
const PANEL_OPACITY: f32 = 0.94;
/// The panel's hairline border, which sets it apart from a dark desktop.
const PANEL_EDGE: Rgba = LIP;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetStyle {
    /// Older files name the compact looks this replaces.
    #[serde(alias = "line", alias = "badge")]
    Block,
    /// Older files name the ribbon, which also showed a meter and the reset.
    #[default]
    #[serde(alias = "ribbon")]
    Card,
}

impl WidgetStyle {
    pub const ALL: [Self; 2] = [Self::Block, Self::Card];

    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "Block",
            Self::Card => "Card",
        }
    }
}

/// A sampled usage window: how much is used and when it resets, when known.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Figure {
    used: Utilization,
    resets_in: Option<String>,
}

/// The 5-hour window beside a row's week.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum FiveHour {
    Hidden,
    Sampled(Figure),
    /// Shown without a figure, saying why in a word.
    Missing(&'static str),
}

impl FiveHour {
    fn from_view(window: &WindowView) -> Self {
        match window {
            WindowView::Sampled { used, resets_in } => Self::Sampled(Figure {
                used: *used,
                resets_in: resets_in.clone(),
            }),
            WindowView::Updating => Self::Missing(FIVE_HOUR_UPDATING),
            WindowView::Unknown => Self::Missing(FIVE_HOUR_UNKNOWN),
        }
    }
}

/// What one row of the widget says: an account's week and maybe its 5-hour window, or why it has
/// no week to show.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum UsageLine {
    Windows { weekly: Figure, five_hour: FiveHour },
    Message(&'static str),
}

impl UsageLine {
    pub(super) fn from_view(view: &UsageView, is_five_hour_shown: bool) -> Self {
        let (five_hour, seven_day) = match view {
            UsageView::Unavailable(message) => return Self::Message(message),
            UsageView::Windows {
                five_hour,
                seven_day,
            } => (five_hour, seven_day),
        };
        match seven_day {
            WindowView::Sampled { used, resets_in } => Self::Windows {
                weekly: Figure {
                    used: *used,
                    resets_in: resets_in.clone(),
                },
                five_hour: if is_five_hour_shown {
                    FiveHour::from_view(five_hour)
                } else {
                    FiveHour::Hidden
                },
            },
            WindowView::Updating => Self::Message("Weekly usage updating"),
            WindowView::Unknown => Self::Message("Weekly usage unavailable"),
        }
    }
}

/// One row of the widget, which names its account while Clawd tracks several.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TagRow {
    pub(super) name: Option<AccountName>,
    pub(super) line: UsageLine,
}

impl TagRow {
    pub(super) fn message(message: &'static str) -> Self {
        Self {
            name: None,
            line: UsageLine::Message(message),
        }
    }
}

/// Each eligible account keeps its name while several are tracked, even when only one is drawn.
pub(super) fn tag_rows(
    usage: &TrackedUsage,
    shown: &AccountsShown,
    is_five_hour_shown: bool,
) -> Vec<TagRow> {
    match usage {
        TrackedUsage::Unavailable(message) if shown.is_placeholder_shown() => {
            vec![TagRow::message(message)]
        }
        TrackedUsage::Unavailable(_) => Vec::new(),
        TrackedUsage::Accounts(accounts) => {
            let drawn = shown.drawn(usage);
            accounts
                .iter()
                .filter(|account| drawn.contains(&account.account.name))
                .map(|account| TagRow {
                    name: usage.is_named().then(|| account.account.name.clone()),
                    line: UsageLine::from_view(&account.view, is_five_hour_shown),
                })
                .collect()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextSize {
    Small,
    Regular,
}

/// The widget's lengths and text at its size.
pub(super) struct TagChrome {
    small: Typesetter,
    regular: Typesetter,
    line_px: usize,
    padding_across_px: usize,
    padding_down_px: usize,
    corner_radius_px: f32,
    border_px: usize,
    weekly_meter_height_px: usize,
    five_hour_meter_height_px: usize,
    meter_gap_px: usize,
    account_gap_px: usize,
}

impl TagChrome {
    pub(super) fn at(scale: WidgetScale) -> Self {
        let factor = scale.factor();
        let length_px = |length_px: f32| whole_px(length_px * factor).max(1);
        Self {
            small: Typesetter::new(TEXT_SIZE * SMALL_TEXT_RATIO * factor),
            regular: Typesetter::new(TEXT_SIZE * factor),
            line_px: length_px(LINE_PX),
            padding_across_px: length_px(PADDING_ACROSS_PX),
            padding_down_px: length_px(PADDING_DOWN_PX),
            corner_radius_px: CORNER_RADIUS_PX * factor,
            border_px: length_px(BORDER_PX),
            weekly_meter_height_px: length_px(WEEKLY_METER_HEIGHT_PX),
            five_hour_meter_height_px: length_px(FIVE_HOUR_METER_HEIGHT_PX),
            meter_gap_px: length_px(METER_GAP_PX),
            account_gap_px: length_px(ACCOUNT_GAP_PX),
        }
    }

    fn typesetter_mut(&mut self, size: TextSize) -> &mut Typesetter {
        match size {
            TextSize::Small => &mut self.small,
            TextSize::Regular => &mut self.regular,
        }
    }

    fn width_px(&self, size: TextSize, text: &str) -> usize {
        match size {
            TextSize::Small => self.small.width_px(text),
            TextSize::Regular => self.regular.width_px(text),
        }
    }

    fn gap_px(&self) -> usize {
        self.width_px(TextSize::Regular, " ")
    }

    /// Where content starts inside the panel's padding.
    fn content_origin(&self) -> (usize, usize) {
        (
            self.border_px + self.padding_across_px,
            self.border_px + self.padding_down_px,
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PlacedText {
    left_px: usize,
    top_px: usize,
    size: TextSize,
    text: String,
    weight: Weight,
    color: Rgba,
}

/// A row of equal cells filling `rect`, the first `filled_cell_count` lit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Meter {
    rect: PixelRect,
    cell_count: usize,
    filled_cell_count: usize,
    color: Rgba,
}

/// Where every part of the widget goes, in window pixels; sizing and painting read the same
/// layout.
#[derive(Clone, Debug, PartialEq)]
struct TagLayout {
    size: FrameSize,
    texts: Vec<PlacedText>,
    meters: Vec<Meter>,
}

/// Lays out one look's parts inside the panel's padding.
struct LayoutBuilder<'a> {
    chrome: &'a TagChrome,
    texts: Vec<PlacedText>,
    meters: Vec<Meter>,
}

impl<'a> LayoutBuilder<'a> {
    fn new(chrome: &'a TagChrome) -> Self {
        Self {
            chrome,
            texts: Vec::new(),
            meters: Vec::new(),
        }
    }

    /// Places `text` in the line starting at `top_px` and returns where it ends.
    fn text(&mut self, (left_px, top_px): (usize, usize), style: TextStyle, text: &str) -> usize {
        self.texts.push(PlacedText {
            left_px,
            top_px,
            size: style.size,
            text: text.to_owned(),
            weight: style.weight,
            color: style.color,
        });
        left_px + self.chrome.width_px(style.size, text)
    }

    /// Places `text` so it ends at `right_px`.
    fn text_ending_at(&mut self, (right_px, top_px): (usize, usize), style: TextStyle, text: &str) {
        let left_px = right_px.saturating_sub(self.chrome.width_px(style.size, text));
        self.text((left_px, top_px), style, text);
    }

    /// Places a meter `height_px` tall and `width_px` wide, centred in the line at `top_px`.
    fn meter(
        &mut self,
        (left_px, top_px): (usize, usize),
        (width_px, height_px): (usize, usize),
        used: Utilization,
    ) {
        self.meters.push(Meter {
            rect: PixelRect {
                left_px,
                top_px: top_px + self.chrome.line_px.saturating_sub(height_px) / 2,
                width_px,
                height_px,
            },
            cell_count: METER_CELL_COUNT,
            filled_cell_count: cells_filled(used, METER_CELL_COUNT),
            color: usage_color(used),
        });
    }

    /// The layout of a panel holding `content_size` of content inside its padding.
    fn finish(
        self,
        (content_width_px, content_height_px): (usize, usize),
    ) -> anyhow::Result<TagLayout> {
        let (left_px, top_px) = self.chrome.content_origin();
        Ok(TagLayout {
            size: FrameSize {
                width_px: u16::try_from(2 * left_px + content_width_px)?,
                height_px: u16::try_from(2 * top_px + content_height_px)?,
            },
            texts: self.texts,
            meters: self.meters,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct TextStyle {
    size: TextSize,
    weight: Weight,
    color: Rgba,
}

impl TextStyle {
    const fn regular(size: TextSize, color: Rgba) -> Self {
        Self {
            size,
            weight: Weight::Regular,
            color,
        }
    }

    const fn bold(size: TextSize, color: Rgba) -> Self {
        Self {
            size,
            weight: Weight::Bold,
            color,
        }
    }
}

fn usage_color(used: Utilization) -> Rgba {
    if used.is_nearly_spent() { ALERT } else { CLAWD }
}

fn percent_color(used: Utilization) -> Rgba {
    if used.is_nearly_spent() { ALERT } else { INK }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a meter has a handful of cells and a share from 0 to 1"
)]
fn cells_filled(used: Utilization, cell_count: usize) -> usize {
    ((used.share() * cell_count as f32).round().max(0.0) as usize).min(cell_count)
}

fn layout(rows: &[TagRow], chrome: &TagChrome, style: WidgetStyle) -> anyhow::Result<TagLayout> {
    match style {
        WidgetStyle::Block => layout_block(rows, chrome),
        WidgetStyle::Card => layout_card(rows, chrome),
    }
}

fn week_label(row: &TagRow) -> &str {
    row.name.as_ref().map_or(WEEK_LABEL, AccountName::as_str)
}

/// The widest of `texts` at `size`, none when there are none.
fn column_px<'a>(
    chrome: &TagChrome,
    size: TextSize,
    texts: impl Iterator<Item = &'a str>,
) -> usize {
    texts
        .map(|text| chrome.width_px(size, text))
        .max()
        .unwrap_or_default()
}

/// A line per account: its name, its weekly percentage in bold, and the 5-hour one small beside
/// it while shown; each column aligned across the rows.
fn layout_block(rows: &[TagRow], chrome: &TagChrome) -> anyhow::Result<TagLayout> {
    let (left_px, top_px) = chrome.content_origin();
    let gap_px = chrome.gap_px();
    let label_column_px = column_px(chrome, TextSize::Regular, rows.iter().map(week_label));
    let percent_right_px =
        left_px + label_column_px + gap_px + chrome.width_px(TextSize::Regular, PERCENT_WIDEST);
    let five_hour_left_px = percent_right_px + gap_px;
    let five_hour_right_px = five_hour_left_px
        + chrome.width_px(TextSize::Small, FIVE_HOUR_LABEL)
        + chrome.width_px(TextSize::Small, " ")
        + chrome.width_px(TextSize::Small, PERCENT_WIDEST);
    let mut builder = LayoutBuilder::new(chrome);
    let mut right_px_max = left_px;
    for (index, row) in rows.iter().enumerate() {
        let row_top_px = top_px + index * chrome.line_px;
        let right_px = match (&row.line, &row.name) {
            (UsageLine::Message(message), None) => builder.text(
                (left_px, row_top_px),
                TextStyle::regular(TextSize::Small, MUTED),
                message,
            ),
            (UsageLine::Message(message), Some(name)) => {
                let label_right_px = builder.text(
                    (left_px, row_top_px),
                    TextStyle::regular(TextSize::Regular, MUTED),
                    name.as_str(),
                );
                builder.text(
                    (
                        label_right_px.max(left_px + label_column_px) + gap_px,
                        row_top_px,
                    ),
                    TextStyle::regular(TextSize::Small, FAINT),
                    message,
                )
            }
            (UsageLine::Windows { weekly, five_hour }, _) => {
                builder.text(
                    (left_px, row_top_px),
                    TextStyle::regular(TextSize::Regular, MUTED),
                    week_label(row),
                );
                builder.text_ending_at(
                    (percent_right_px, row_top_px),
                    TextStyle::bold(TextSize::Regular, percent_color(weekly.used)),
                    &weekly.used.label(),
                );
                let (label_color, figure, figure_style) = match five_hour {
                    FiveHour::Hidden => (FAINT, None, TextStyle::regular(TextSize::Small, FAINT)),
                    FiveHour::Sampled(figure) => (
                        FAINT,
                        Some(figure.used.label()),
                        TextStyle::bold(TextSize::Small, percent_color(figure.used)),
                    ),
                    FiveHour::Missing(_) => (
                        FAINT,
                        Some(FIVE_HOUR_MISSING.to_owned()),
                        TextStyle::regular(TextSize::Small, FAINT),
                    ),
                };
                match figure {
                    None => percent_right_px,
                    Some(figure) => {
                        builder.text(
                            (five_hour_left_px, row_top_px),
                            TextStyle::regular(TextSize::Small, label_color),
                            FIVE_HOUR_LABEL,
                        );
                        builder.text_ending_at(
                            (five_hour_right_px, row_top_px),
                            figure_style,
                            &figure,
                        );
                        five_hour_right_px
                    }
                }
            }
        };
        right_px_max = right_px_max.max(right_px);
    }
    builder.finish((right_px_max - left_px, rows.len() * chrome.line_px))
}

/// Where each of the Card's columns starts or ends, in window pixels.
struct CardColumns {
    label_left_px: usize,
    meter_left_px: usize,
    meter_width_px: usize,
    percent_right_px: usize,
    reset_left_px: usize,
    /// The table's right edge: past the resets, or the percentages when no window resets.
    right_px: usize,
}

impl CardColumns {
    fn new(rows: &[TagRow], chrome: &TagChrome) -> Self {
        let (label_left_px, _) = chrome.content_origin();
        let gap_px = chrome.gap_px();
        let figures = || {
            rows.iter().flat_map(|row| match &row.line {
                UsageLine::Windows { weekly, five_hour } => {
                    let five_hour = match five_hour {
                        FiveHour::Sampled(figure) => Some(figure),
                        FiveHour::Hidden | FiveHour::Missing(_) => None,
                    };
                    [Some(weekly), five_hour]
                }
                UsageLine::Message(_) => [None, None],
            })
        };
        let label_column_px = column_px(
            chrome,
            TextSize::Regular,
            rows.iter()
                .filter(|row| matches!(row.line, UsageLine::Windows { .. }) || row.name.is_some())
                .map(week_label),
        )
        .max(column_px(
            chrome,
            TextSize::Small,
            rows.iter()
                .filter(|row| {
                    matches!(
                        row.line,
                        UsageLine::Windows {
                            five_hour: FiveHour::Sampled(_) | FiveHour::Missing(_),
                            ..
                        }
                    )
                })
                .map(|_| FIVE_HOUR_LABEL),
        ));
        let reset_column_px = column_px(
            chrome,
            TextSize::Small,
            figures()
                .flatten()
                .filter_map(|figure| figure.resets_in.as_deref()),
        );
        let meter_left_px = label_left_px + label_column_px + gap_px;
        let meter_width_px = METER_ADVANCES * gap_px;
        let percent_right_px = meter_left_px
            + meter_width_px
            + gap_px
            + chrome.width_px(TextSize::Regular, PERCENT_WIDEST);
        let reset_left_px = percent_right_px + gap_px;
        Self {
            label_left_px,
            meter_left_px,
            meter_width_px,
            percent_right_px,
            reset_left_px,
            right_px: if reset_column_px > 0 {
                reset_left_px + reset_column_px
            } else {
                percent_right_px
            },
        }
    }
}

/// Places one window's meter, percentage, and reset in the Card's columns at `top_px`.
fn place_card_figure(
    builder: &mut LayoutBuilder<'_>,
    columns: &CardColumns,
    top_px: usize,
    (figure, meter_height_px, percent_size): (&Figure, usize, TextSize),
) {
    builder.meter(
        (columns.meter_left_px, top_px),
        (columns.meter_width_px, meter_height_px),
        figure.used,
    );
    builder.text_ending_at(
        (columns.percent_right_px, top_px),
        TextStyle::bold(percent_size, percent_color(figure.used)),
        &figure.used.label(),
    );
    if let Some(reset) = &figure.resets_in {
        builder.text(
            (columns.reset_left_px, top_px),
            TextStyle::regular(TextSize::Small, FAINT),
            reset,
        );
    }
}

/// A table with a row per window: the account's name or `5h`, a meter, the percentage in bold,
/// and when the window resets; a little space between accounts.
fn layout_card(rows: &[TagRow], chrome: &TagChrome) -> anyhow::Result<TagLayout> {
    let columns = CardColumns::new(rows, chrome);
    let (left_px, top_px) = chrome.content_origin();
    let mut builder = LayoutBuilder::new(chrome);
    let mut right_px_max = columns.right_px;
    let mut line_top_px = top_px;
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            line_top_px += chrome.account_gap_px;
        }
        match &row.line {
            UsageLine::Windows { weekly, five_hour } => {
                builder.text(
                    (columns.label_left_px, line_top_px),
                    TextStyle::regular(TextSize::Regular, MUTED),
                    week_label(row),
                );
                place_card_figure(
                    &mut builder,
                    &columns,
                    line_top_px,
                    (weekly, chrome.weekly_meter_height_px, TextSize::Regular),
                );
                line_top_px += chrome.line_px;
                let five_hour_label = TextStyle::regular(TextSize::Small, FAINT);
                match five_hour {
                    FiveHour::Hidden => {}
                    FiveHour::Sampled(figure) => {
                        builder.text(
                            (columns.label_left_px, line_top_px),
                            five_hour_label,
                            FIVE_HOUR_LABEL,
                        );
                        place_card_figure(
                            &mut builder,
                            &columns,
                            line_top_px,
                            (figure, chrome.five_hour_meter_height_px, TextSize::Small),
                        );
                        line_top_px += chrome.line_px;
                    }
                    FiveHour::Missing(word) => {
                        builder.text(
                            (columns.label_left_px, line_top_px),
                            five_hour_label,
                            FIVE_HOUR_LABEL,
                        );
                        builder.text((columns.meter_left_px, line_top_px), five_hour_label, word);
                        line_top_px += chrome.line_px;
                    }
                }
            }
            UsageLine::Message(message) => {
                let message_left_px = match &row.name {
                    Some(name) => {
                        builder.text(
                            (columns.label_left_px, line_top_px),
                            TextStyle::regular(TextSize::Regular, MUTED),
                            name.as_str(),
                        );
                        columns.meter_left_px
                    }
                    None => left_px,
                };
                let message_right_px = builder.text(
                    (message_left_px, line_top_px),
                    TextStyle::regular(TextSize::Small, MUTED),
                    message,
                );
                right_px_max = right_px_max.max(message_right_px);
                line_top_px += chrome.line_px;
            }
        }
    }
    builder.finish((right_px_max - left_px, line_top_px - top_px))
}

pub(super) fn size(
    rows: &[TagRow],
    chrome: &TagChrome,
    style: WidgetStyle,
) -> anyhow::Result<FrameSize> {
    Ok(layout(rows, chrome, style)?.size)
}

pub(super) fn paint(
    canvas: &mut Canvas,
    rows: &[TagRow],
    chrome: &mut TagChrome,
    style: WidgetStyle,
) -> anyhow::Result<()> {
    let layout = layout(rows, chrome, style)?;
    draw_panel(canvas, chrome.corner_radius_px, to_f32(chrome.border_px));
    for meter in &layout.meters {
        draw_cells(canvas, meter, chrome.meter_gap_px);
    }
    let line_px = chrome.line_px;
    for placed in &layout.texts {
        chrome.typesetter_mut(placed.size).draw(
            canvas,
            (placed.left_px, placed.top_px),
            line_px,
            &placed.text,
            placed.weight,
            placed.color,
        );
    }
    Ok(())
}

/// A flat panel filling `canvas`: `FACE` inside a `PANEL_EDGE` border `border_px` wide, its
/// corners rounded by `radius_px` with smoothed edges, at `PANEL_OPACITY`.
fn draw_panel(canvas: &mut Canvas, radius_px: f32, border_px: f32) {
    let (width_px, height_px) = (to_f32(canvas.width_px()), to_f32(canvas.height_px()));
    let outer = RoundedRect {
        left_px: 0.0,
        top_px: 0.0,
        right_px: width_px,
        bottom_px: height_px,
        radius_px,
    };
    let inner = RoundedRect {
        left_px: border_px,
        top_px: border_px,
        right_px: width_px - border_px,
        bottom_px: height_px - border_px,
        radius_px: (radius_px - border_px).max(0.0),
    };
    for y_px in 0..canvas.height_px() {
        for x_px in 0..canvas.width_px() {
            let center = (to_f32(x_px) + 0.5, to_f32(y_px) + 0.5);
            let outer_coverage = outer.coverage(center);
            if outer_coverage <= 0.0 {
                continue;
            }
            let face_share = inner.coverage(center) / outer_coverage;
            let (left, top) = (to_f32(x_px), to_f32(y_px));
            canvas.fill_rect(
                left,
                top,
                left + 1.0,
                top + 1.0,
                mix(PANEL_EDGE, FACE, face_share).faded(outer_coverage * PANEL_OPACITY),
            );
        }
    }
}

/// A rectangle with corners rounded by `radius_px`, in fractional pixels.
struct RoundedRect {
    left_px: f32,
    top_px: f32,
    right_px: f32,
    bottom_px: f32,
    radius_px: f32,
}

impl RoundedRect {
    /// How much of the pixel centred on `point` the shape covers, from 0 to 1, by the point's
    /// signed distance from its edge.
    fn coverage(&self, (x_px, y_px): (f32, f32)) -> f32 {
        let nearest_x = x_px.clamp(
            self.left_px + self.radius_px,
            self.right_px - self.radius_px,
        );
        let nearest_y = y_px.clamp(
            self.top_px + self.radius_px,
            self.bottom_px - self.radius_px,
        );
        let outside_px = (x_px - nearest_x).hypot(y_px - nearest_y) - self.radius_px;
        let inside_px = (x_px - self.left_px)
            .min(self.right_px - x_px)
            .min(y_px - self.top_px)
            .min(self.bottom_px - y_px);
        let distance_px = if outside_px > -self.radius_px || self.radius_px == 0.0 {
            outside_px.max(-inside_px)
        } else {
            -inside_px
        };
        (0.5 - distance_px).clamp(0.0, 1.0)
    }
}

fn mix(from: Rgba, to: Rgba, share: f32) -> Rgba {
    let channel = |from: u8, to: u8| {
        let mixed = f32::from(from) + (f32::from(to) - f32::from(from)) * share.clamp(0.0, 1.0);
        u8::try_from(whole_px(mixed)).unwrap_or(u8::MAX)
    };
    Rgba::rgb(
        channel(from.red, to.red),
        channel(from.green, to.green),
        channel(from.blue, to.blue),
    )
}

/// The meter's cells, as wide as its rect allows with `gap_px` between them; the leftover pixels
/// widen the first cells so the meter ends flush with its rect.
fn draw_cells(canvas: &mut Canvas, meter: &Meter, gap_px: usize) {
    let cell_count = meter.cell_count.max(1);
    let cells_px = meter
        .rect
        .width_px
        .saturating_sub(gap_px * (cell_count - 1));
    let mut cell_left_px = meter.rect.left_px;
    for index in 0..cell_count {
        let width_px = cells_px / cell_count + usize::from(index < cells_px % cell_count);
        let color = if index < meter.filled_cell_count {
            meter.color
        } else {
            LIP
        };
        chrome::fill(
            canvas,
            PixelRect {
                left_px: cell_left_px,
                width_px,
                ..meter.rect
            },
            color,
        );
        cell_left_px += width_px + gap_px;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accounts::{Account, ClaudeHome},
        desk::usage::AccountUsage,
    };

    fn used(percent: f32) -> Utilization {
        Utilization::try_from(percent).unwrap()
    }

    fn figure(percent: f32, resets_in: Option<&str>) -> Figure {
        Figure {
            used: used(percent),
            resets_in: resets_in.map(str::to_owned),
        }
    }

    fn windows(weekly: Figure, five_hour: FiveHour) -> UsageLine {
        UsageLine::Windows { weekly, five_hour }
    }

    fn weekly(percent: f32, resets_in: Option<&str>) -> UsageLine {
        windows(figure(percent, resets_in), FiveHour::Hidden)
    }

    fn lone(line: UsageLine) -> Vec<TagRow> {
        vec![TagRow { name: None, line }]
    }

    fn named(name: &str, line: UsageLine) -> TagRow {
        TagRow {
            name: AccountName::parse(name),
            line,
        }
    }

    fn placed<'a>(layout: &'a TagLayout, text: &str) -> &'a PlacedText {
        layout
            .texts
            .iter()
            .find(|placed| placed.text == text)
            .unwrap()
    }

    fn right_px(layout: &TagLayout, chrome: &TagChrome, text: &str) -> usize {
        let text = placed(layout, text);
        text.left_px + chrome.width_px(text.size, &text.text)
    }

    fn sizes() -> impl Iterator<Item = WidgetScale> {
        std::iter::successors(WidgetScale::try_from(50).ok(), |scale| scale.larger())
    }

    #[test]
    fn saved_styles_of_the_retired_looks_read_as_the_nearest_kept_look() {
        for (saved, style) in [
            ("line", WidgetStyle::Block),
            ("badge", WidgetStyle::Block),
            ("block", WidgetStyle::Block),
            ("ribbon", WidgetStyle::Card),
            ("card", WidgetStyle::Card),
        ] {
            assert_eq!(
                serde_json::from_str::<WidgetStyle>(&format!("{saved:?}")).unwrap(),
                style,
                "{saved}"
            );
        }
        assert_eq!(WidgetStyle::default(), WidgetStyle::Card);
    }

    #[test]
    fn a_block_aligns_each_column_across_its_rows() {
        let chrome = TagChrome::at(WidgetScale::ONE);
        let rows = [
            named(
                "main",
                windows(figure(93.0, None), FiveHour::Sampled(figure(41.0, None))),
            ),
            named(
                "alt",
                windows(figure(5.0, None), FiveHour::Sampled(figure(6.0, None))),
            ),
        ];
        let layout = layout(&rows, &chrome, WidgetStyle::Block).unwrap();

        assert_eq!(
            placed(&layout, "main").left_px,
            placed(&layout, "alt").left_px
        );
        assert_eq!(
            right_px(&layout, &chrome, "93%"),
            right_px(&layout, &chrome, "5%"),
            "weekly percentages end at one edge"
        );
        assert_eq!(
            right_px(&layout, &chrome, "41%"),
            right_px(&layout, &chrome, "6%")
        );
        assert!(placed(&layout, "93%").left_px > right_px(&layout, &chrome, "main"));
        assert_eq!(placed(&layout, "93%").color, ALERT);
        assert_eq!(placed(&layout, "5%").color, INK);
        assert_eq!(layout.meters, []);
    }

    #[test]
    fn a_lone_account_names_its_week_by_what_it_measures() {
        let chrome = TagChrome::at(WidgetScale::ONE);
        let rows = lone(weekly(62.0, Some("3d 9h")));

        for style in WidgetStyle::ALL {
            let layout = layout(&rows, &chrome, style).unwrap();
            assert_eq!(placed(&layout, WEEK_LABEL).color, MUTED, "{style:?}");
        }
        let card = layout(&rows, &chrome, WidgetStyle::Card).unwrap();
        assert_eq!(placed(&card, "3d 9h").color, FAINT);
    }

    #[test]
    fn the_five_hour_window_shows_only_while_asked_for() {
        let chrome = TagChrome::at(WidgetScale::ONE);
        let five_hour = FiveHour::Sampled(figure(41.0, Some("2h 13m")));
        for style in WidgetStyle::ALL {
            let hidden = layout(
                &lone(windows(figure(62.0, None), FiveHour::Hidden)),
                &chrome,
                style,
            )
            .unwrap();
            let shown = layout(
                &lone(windows(figure(62.0, None), five_hour.clone())),
                &chrome,
                style,
            )
            .unwrap();
            assert!(
                hidden
                    .texts
                    .iter()
                    .all(|placed| placed.text != FIVE_HOUR_LABEL)
            );
            assert_eq!(placed(&shown, "41%").weight, Weight::Bold, "{style:?}");
            assert!(
                shown.size.width_px > hidden.size.width_px
                    || shown.size.height_px > hidden.size.height_px,
                "{style:?} makes room for it"
            );
        }
    }

    #[test]
    fn a_card_lines_up_each_windows_meter_percentage_and_reset_in_columns() {
        let chrome = TagChrome::at(WidgetScale::ONE);
        let rows = [
            named(
                "main",
                windows(
                    figure(62.0, Some("3d 9h")),
                    FiveHour::Sampled(figure(28.0, Some("1h 52m"))),
                ),
            ),
            named("alt", weekly(5.0, Some("6d 1h"))),
        ];
        let layout = layout(&rows, &chrome, WidgetStyle::Card).unwrap();

        let counts: Vec<(usize, usize)> = layout
            .meters
            .iter()
            .map(|meter| (meter.cell_count, meter.filled_cell_count))
            .collect();
        assert_eq!(counts, [(10, 6), (10, 3), (10, 1)]);
        assert!(
            layout
                .meters
                .windows(2)
                .all(|pair| pair[0].rect.left_px == pair[1].rect.left_px
                    && pair[0].rect.width_px == pair[1].rect.width_px)
        );
        assert!(layout.meters[1].rect.height_px < layout.meters[0].rect.height_px);
        assert_eq!(
            right_px(&layout, &chrome, "62%"),
            right_px(&layout, &chrome, "28%")
        );
        assert_eq!(
            placed(&layout, "3d 9h").left_px,
            placed(&layout, "1h 52m").left_px
        );
        assert!(placed(&layout, "1h 52m").top_px > placed(&layout, "3d 9h").top_px);
        assert!(placed(&layout, "alt").top_px > placed(&layout, "1h 52m").top_px);
    }

    #[test]
    fn a_missing_five_hour_window_says_why_without_a_figure() {
        let chrome = TagChrome::at(WidgetScale::ONE);
        let rows = lone(windows(
            figure(62.0, None),
            FiveHour::Missing(FIVE_HOUR_UPDATING),
        ));

        let card = layout(&rows, &chrome, WidgetStyle::Card).unwrap();
        assert_eq!(placed(&card, FIVE_HOUR_UPDATING).color, FAINT);
        assert_eq!(card.meters.len(), 1);
        let block = layout(&rows, &chrome, WidgetStyle::Block).unwrap();
        assert_eq!(placed(&block, FIVE_HOUR_MISSING).color, FAINT);
    }

    fn assert_fits_inside(layout: &TagLayout, chrome: &TagChrome, context: &str) {
        let (inset_px, _) = chrome.content_origin();
        let right_edge_px = usize::from(layout.size.width_px) - inset_px;
        let bottom_edge_px = usize::from(layout.size.height_px) - chrome.border_px;
        for placed in &layout.texts {
            let right_px = placed.left_px + chrome.width_px(placed.size, &placed.text);
            let bottom_px = placed.top_px + chrome.line_px;
            assert!(
                placed.left_px >= inset_px
                    && right_px <= right_edge_px
                    && bottom_px <= bottom_edge_px,
                "{context}: {:?} leaves the panel's padding",
                placed.text
            );
        }
        for meter in &layout.meters {
            assert!(
                meter.rect.left_px >= inset_px
                    && meter.rect.right_px() <= right_edge_px
                    && meter.rect.bottom_px() <= bottom_edge_px,
                "{context}: a meter leaves the panel's padding"
            );
        }
    }

    fn assert_texts_stay_apart(layout: &TagLayout, chrome: &TagChrome, context: &str) {
        let mut texts = layout.texts.clone();
        texts.sort_by_key(|placed| (placed.top_px, placed.left_px));
        for pair in texts.windows(2) {
            if pair[0].top_px == pair[1].top_px {
                assert!(
                    pair[0].left_px + chrome.width_px(pair[0].size, &pair[0].text)
                        <= pair[1].left_px,
                    "{context}: {:?} runs into {:?}",
                    pair[0].text,
                    pair[1].text
                );
            } else {
                assert!(
                    pair[0].top_px + chrome.line_px <= pair[1].top_px,
                    "{context}: {:?} overlaps the line of {:?}",
                    pair[0].text,
                    pair[1].text
                );
            }
        }
        for meter in &layout.meters {
            assert!(
                texts.iter().all(|placed| {
                    let right_px = placed.left_px + chrome.width_px(placed.size, &placed.text);
                    let is_beside =
                        right_px <= meter.rect.left_px || placed.left_px >= meter.rect.right_px();
                    let is_apart = placed.top_px + chrome.line_px <= meter.rect.top_px
                        || placed.top_px >= meter.rect.bottom_px();
                    is_beside || is_apart
                }),
                "{context}: a meter runs into text"
            );
        }
    }

    #[test]
    fn every_part_of_every_look_fits_inside_its_panel_at_every_size() {
        let row_sets = &[
            lone(weekly(62.0, Some("1d 6h"))),
            lone(weekly(100.0, None)),
            lone(UsageLine::Message("Weekly usage unavailable")),
            lone(UsageLine::Message("Offline")),
            lone(windows(
                figure(62.0, Some("1d 6h")),
                FiveHour::Sampled(figure(19.0, Some("4h 40m"))),
            )),
            vec![
                named(
                    "main",
                    windows(
                        figure(96.0, Some("1d 2h")),
                        FiveHour::Sampled(figure(92.0, Some("38m"))),
                    ),
                ),
                named("alt", UsageLine::Message("Open Claude Code to sign in")),
            ],
            vec![
                named("alt", UsageLine::Message("Offline")),
                named(
                    "a-long-name1",
                    windows(figure(100.0, None), FiveHour::Missing(FIVE_HOUR_UNKNOWN)),
                ),
                named("main", weekly(9.0, Some("12m"))),
            ],
        ];
        let chromes: Vec<(WidgetScale, TagChrome)> =
            sizes().map(|scale| (scale, TagChrome::at(scale))).collect();
        let cases = chromes.iter().flat_map(|(scale, chrome)| {
            WidgetStyle::ALL.into_iter().flat_map(move |style| {
                row_sets
                    .iter()
                    .map(move |rows| (scale, chrome, style, rows))
            })
        });
        for (scale, chrome, style, rows) in cases {
            let layout = layout(rows, chrome, style).unwrap();
            let context = format!("{style:?} {rows:?} at {}", scale.label());
            assert_fits_inside(&layout, chrome, &context);
            assert_texts_stay_apart(&layout, chrome, &context);
        }
    }

    #[test]
    fn a_smaller_size_draws_a_smaller_widget() {
        let rows = lone(windows(
            figure(62.0, Some("1d 6h")),
            FiveHour::Sampled(figure(19.0, Some("4h 40m"))),
        ));
        for style in WidgetStyle::ALL {
            let widths: Vec<u16> = sizes()
                .map(|scale| size(&rows, &TagChrome::at(scale), style).unwrap().width_px)
                .collect();
            assert!(widths.is_sorted(), "{style:?}: {widths:?}");
            assert!(widths.first() < widths.last(), "{style:?}");
        }
    }

    #[test]
    fn ninety_percent_as_labeled_turns_pink_in_both_windows_and_looks() {
        let chrome = TagChrome::at(WidgetScale::ONE);
        let rows = lone(windows(
            figure(89.5, None),
            FiveHour::Sampled(figure(95.0, None)),
        ));
        for style in WidgetStyle::ALL {
            let layout = layout(&rows, &chrome, style).unwrap();
            assert_eq!(placed(&layout, "90%").color, ALERT, "{style:?}");
            assert_eq!(placed(&layout, "95%").color, ALERT, "{style:?}");
            assert!(layout.meters.iter().all(|meter| meter.color == ALERT));
        }
    }

    #[test]
    fn a_painted_panel_is_flat_with_soft_corners_and_a_full_meter_ends_flush() {
        let mut chrome = TagChrome::at(WidgetScale::ONE);
        let rows = lone(weekly(100.0, None));
        let layout = layout(&rows, &chrome, WidgetStyle::Card).unwrap();
        let (width_px, height_px) = (
            usize::from(layout.size.width_px),
            usize::from(layout.size.height_px),
        );
        let mut canvas = Canvas::new(width_px, height_px);
        paint(&mut canvas, &rows, &mut chrome, WidgetStyle::Card).unwrap();

        let meter = layout.meters[0].rect;
        let middle_px = meter.top_px + meter.height_px / 2;
        assert_eq!(canvas.pixel(meter.left_px, middle_px), ALERT);
        assert_eq!(canvas.pixel(meter.right_px() - 1, middle_px), ALERT);
        assert_eq!(canvas.pixel(0, 0), Rgba::TRANSPARENT, "a rounded corner");
        let face = canvas.pixel(width_px / 2, height_px - 1 - chrome.border_px);
        let left_edge = canvas.pixel(0, height_px / 2);
        let bottom_edge = canvas.pixel(width_px / 2, height_px - 1);
        assert_eq!(
            Rgba { alpha: 255, ..face },
            FACE,
            "the face runs to its border"
        );
        assert_eq!(left_edge, bottom_edge, "no side or base stands out");
        assert!(face.alpha > 200 && face.alpha < 255, "slightly see-through");
    }

    /// The line for usage the service reported as `usage`, read at 2026-10-09T03:00:00Z.
    fn line_for(usage: &str, is_five_hour_shown: bool) -> anyhow::Result<UsageLine> {
        use mimux_models::{
            agents::AgentTime,
            claude_usage::{ClaudeUsage, UsagePercent, UsageWindow, UsageWindows},
        };

        let time = |text: &str| -> anyhow::Result<AgentTime> {
            Ok(AgentTime::from_unix_micros(
                text.parse::<jiff::Timestamp>()?.as_microsecond(),
            ))
        };
        let now = time("2026-10-09T03:00:00Z")?;
        let usage: serde_json::Value = serde_json::from_str(usage)?;
        let window = |name: &str| -> anyhow::Result<Option<UsageWindow>> {
            let Some(window) = usage.get(name).filter(|window| !window.is_null()) else {
                return Ok(None);
            };
            Ok(Some(UsageWindow {
                #[expect(clippy::cast_possible_truncation, reason = "test percentages")]
                used: window["utilization"]
                    .as_f64()
                    .map(|used| UsagePercent::try_new(used as f32))
                    .transpose()?,
                resets_at: window["resets_at"].as_str().map(time).transpose()?,
            }))
        };
        let usage = ClaudeUsage::Sampled {
            windows: UsageWindows {
                five_hour: window("five_hour")?,
                seven_day: window("seven_day")?,
            },
            sampled_at: now,
        };
        Ok(UsageLine::from_view(
            &UsageView::from_server(&usage, now),
            is_five_hour_shown,
        ))
    }

    #[test]
    fn a_row_reads_the_week_and_the_five_hour_window_only_when_shown() -> anyhow::Result<()> {
        let both = r#"{"five_hour":{"utilization":19,"resets_at":"2026-10-09T05:00:00Z"},
            "seven_day":{"utilization":62.4,"resets_at":"2026-10-10T09:00:00Z"}}"#;
        assert_eq!(line_for(both, false)?, weekly(62.4, Some("1d 6h")));
        assert_eq!(
            line_for(both, true)?,
            windows(
                figure(62.4, Some("1d 6h")),
                FiveHour::Sampled(figure(19.0, Some("2h 0m")))
            )
        );
        assert_eq!(
            line_for(r#"{"seven_day":{"utilization":5}}"#, true)?,
            windows(figure(5.0, None), FiveHour::Missing(FIVE_HOUR_UNKNOWN))
        );
        assert_eq!(
            line_for(r#"{"five_hour":{"utilization":19}}"#, true)?,
            UsageLine::Message("Weekly usage unavailable")
        );
        assert_eq!(
            line_for(
                r#"{"seven_day":{"utilization":19,"resets_at":"2026-10-09T02:00:00Z"}}"#,
                true
            )?,
            UsageLine::Message("Weekly usage updating")
        );
        Ok(())
    }

    fn account(name: &str, home: &str) -> AccountUsage {
        AccountUsage {
            account: Account {
                name: AccountName::parse(name).unwrap(),
                home: ClaudeHome::try_new(String::from(home)).unwrap(),
                harness: mimux_models::agents::AgentHarness::ClaudeCode,
            },
            view: UsageView::Unavailable("Loading usage"),
        }
    }

    fn row_names(rows: Vec<TagRow>) -> Vec<Option<String>> {
        rows.into_iter()
            .map(|row| row.name.map(String::from))
            .collect()
    }

    #[test]
    fn rows_name_their_accounts_only_while_several_are_tracked() {
        let main = account("main", "/home/ana/.claude");
        let alt = account("alt", "/home/ana/.claude-alt");

        assert_eq!(
            tag_rows(
                &TrackedUsage::Accounts(vec![main.clone()]),
                &AccountsShown::default(),
                true
            ),
            lone(UsageLine::Message("Loading usage"))
        );
        let both = TrackedUsage::Accounts(vec![main, alt]);
        assert_eq!(
            row_names(tag_rows(&both, &AccountsShown::default(), false)),
            [Some("main".to_owned()), Some("alt".to_owned())]
        );
        assert_eq!(
            tag_rows(
                &TrackedUsage::Unavailable("Usage unavailable"),
                &AccountsShown::default(),
                false
            ),
            lone(UsageLine::Message("Usage unavailable"))
        );
    }

    #[test]
    fn rows_draw_only_the_accounts_drawn_and_keep_their_names() {
        let both = TrackedUsage::Accounts(vec![
            account("main", "/home/ana/.claude"),
            account("alt", "/home/ana/.claude-alt"),
        ]);
        let shown = AccountsShown::default().with_visibility(
            AccountName::parse("main").unwrap(),
            crate::desk::AccountVisibility::Hide,
        );
        assert_eq!(
            row_names(tag_rows(&both, &shown, false)),
            [Some("alt".to_owned())]
        );
        let hidden = shown.with_visibility(
            AccountName::parse("alt").unwrap(),
            crate::desk::AccountVisibility::Hide,
        );
        assert_eq!(tag_rows(&both, &hidden, false), []);
    }
}
