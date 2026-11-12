//! Where the card's heading and rows sit, which row a point is on, and where the card opens
//! beside Clawd, decided without X.

use super::super::{menu::MenuMetrics, session_rows::SessionColumns};
use crate::desk::{
    chrome::{BlockEdges, PixelRect, typeface::Typesetter},
    place::{ScreenRect, WindowPosition},
    waiting::WaitingRow,
};

/// What follows the count in the card's heading.
pub(super) const HEADING_SUFFIX: &str = " waiting on you";

/// Where every piece of the card sits in its window: the heading sunk into its top, then a row
/// per waiting session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CardLayout {
    pub(super) width_px: usize,
    pub(super) height_px: usize,
    pub(super) heading: PixelRect,
    /// The left of the heading's text, and its count.
    pub(super) heading_text_left_px: usize,
    pub(super) count: String,
    pub(super) rows: Vec<PixelRect>,
    pub(super) columns: SessionColumns,
}

pub(super) fn layout_card(
    rows: &[WaitingRow],
    metrics: &MenuMetrics,
    typesetter: &Typesetter,
) -> CardLayout {
    let edges = BlockEdges::at(&metrics.chrome);
    let columns = SessionColumns::measure(rows, typesetter);
    let count = rows.len().to_string();
    let heading_width_px = typesetter.width_px(&count)
        + typesetter.width_px(HEADING_SUFFIX)
        + 2 * metrics.padding_x_px;
    let inner_width_px = heading_width_px.max(columns.width_px() + 2 * metrics.padding_x_px);
    let heading = PixelRect {
        left_px: edges.side_px,
        top_px: edges.lip_px,
        width_px: inner_width_px,
        height_px: 2 * metrics.strip_inset_y_px + metrics.chrome.line_height_px,
    };
    let mut top_px = heading.bottom_px() + metrics.inset_y_px;
    let rows = rows
        .iter()
        .map(|_| {
            let row = PixelRect {
                left_px: edges.side_px,
                top_px,
                width_px: inner_width_px,
                height_px: metrics.row_height_px,
            };
            top_px += metrics.row_height_px;
            row
        })
        .collect();
    CardLayout {
        width_px: inner_width_px + edges.side_px,
        height_px: top_px + metrics.inset_y_px + edges.base_px,
        heading_text_left_px: heading.left_px + metrics.padding_x_px,
        heading,
        count,
        rows,
        columns,
    }
}

impl CardLayout {
    /// The row under a point of the card, if any.
    pub(super) fn row_at(&self, point: (usize, usize)) -> Option<usize> {
        self.rows.iter().position(|row| row.contains(point))
    }
}

/// Where a card of `size` opens: beside Clawd's column `pet`, on his right unless only his left
/// has room, its base level with his feet, and inside `monitor`.
pub(super) fn card_position(
    pet: ScreenRect,
    monitor: ScreenRect,
    (width_px, height_px): (u32, u32),
    gap_px: u32,
) -> WindowPosition {
    let pet_right = i64::from(pet.x) + i64::from(pet.width);
    let monitor_right = i64::from(monitor.x) + i64::from(monitor.width);
    let right_x = pet_right + i64::from(gap_px);
    let left_x = i64::from(pet.x) - i64::from(gap_px) - i64::from(width_px);
    let x = if right_x + i64::from(width_px) <= monitor_right || left_x < i64::from(monitor.x) {
        right_x
    } else {
        left_x
    };
    let y = i64::from(pet.y) + i64::from(pet.height) - i64::from(height_px);
    let saturate =
        |value: i64| i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX });
    monitor.fit(
        WindowPosition {
            x: saturate(x),
            y: saturate(y),
        },
        width_px,
        height_px,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{HostSession, SessionName};
    use mimux_wire::pet::Scale;

    use super::*;
    use crate::desk::chrome::ChromeMetrics;

    const MONITOR: ScreenRect = ScreenRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };

    fn row(name: &str) -> WaitingRow {
        WaitingRow {
            session: HostSession::local(SessionName::try_new(name.to_owned()).unwrap()),
            name: name.to_owned(),
            project: Some("Greenhouse".to_owned()),
            host: None,
        }
    }

    fn pet_at(x: i32) -> ScreenRect {
        ScreenRect {
            x,
            y: 900,
            width: 100,
            height: 120,
        }
    }

    #[test]
    fn rows_stack_below_the_heading_and_the_pointer_finds_each_one() {
        for scale in Scale::ALL {
            let chrome = ChromeMetrics::at(scale);
            let typesetter = Typesetter::new(chrome.text_size_px);
            let metrics = MenuMetrics::new(chrome, &typesetter);
            let layout = layout_card(&[row("orchard"), row("shed")], &metrics, &typesetter);
            let edges = BlockEdges::at(&chrome);

            assert_eq!(layout.count, "2");
            assert_eq!(
                layout.rows[0].top_px,
                layout.heading.bottom_px() + metrics.inset_y_px,
                "{scale:?}"
            );
            assert_eq!(
                layout.rows[1].top_px,
                layout.rows[0].bottom_px(),
                "{scale:?}"
            );
            assert_eq!(
                layout.height_px,
                layout.rows[1].bottom_px() + metrics.inset_y_px + edges.base_px,
                "{scale:?}"
            );
            assert!(
                layout.rows[0].width_px >= layout.columns.width_px() + 2 * metrics.padding_x_px,
                "{scale:?}: a row holds its columns"
            );
            for (index, rect) in layout.rows.iter().enumerate() {
                let center = (
                    rect.left_px + rect.width_px / 2,
                    rect.top_px + rect.height_px / 2,
                );
                assert_eq!(layout.row_at(center), Some(index), "{scale:?}");
            }
            assert_eq!(layout.row_at((edges.side_px + 1, edges.lip_px + 1)), None);
        }
    }

    #[test]
    fn the_card_opens_on_clawds_right_with_its_base_at_his_feet() {
        assert_eq!(
            card_position(pet_at(500), MONITOR, (300, 90), 4),
            WindowPosition { x: 604, y: 930 }
        );
    }

    #[test]
    fn the_card_opens_on_clawds_left_at_the_monitors_right_edge_and_stays_inside_it() {
        assert_eq!(
            card_position(pet_at(1700), MONITOR, (300, 90), 4),
            WindowPosition { x: 1396, y: 930 }
        );
        let narrow = ScreenRect {
            width: 400,
            ..MONITOR
        };
        assert_eq!(
            card_position(pet_at(150), narrow, (300, 200), 4),
            WindowPosition { x: 100, y: 820 },
            "with room on neither side it keeps inside the monitor"
        );
        let short = ScreenRect {
            height: 950,
            ..MONITOR
        };
        assert_eq!(card_position(pet_at(500), short, (300, 90), 4).y, 860);
    }
}
