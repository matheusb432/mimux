//! A waiting session's row as Clawd's card and menu both draw it: Clawd's question mark, the
//! session's name, its project, and `on` another host's name at the row's right end, each in a
//! column shared by every row of the list so they line up.

use crate::{
    canvas::{Canvas, Rgba},
    desk::{
        chrome::{
            CLAWD, FAINT, INK, MUTED, PixelRect,
            typeface::{Typesetter, Weight},
        },
        waiting::WaitingRow,
    },
};

const MARKER: &str = "?";
/// Leads another host's name.
const HOST_PREFIX: &str = "on ";
/// The spaces between the marker and the name.
const MARKER_GAP_ADVANCES: usize = 2;
/// The spaces before the project and before the host.
const COLUMN_GAP_ADVANCES: usize = 3;

/// Where each piece of a list's session rows starts, from the left of the row's text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SessionColumns {
    name_left_px: usize,
    project_left_px: usize,
    /// The text's whole width, its host's right end included.
    width_px: usize,
}

impl SessionColumns {
    pub(super) fn measure<'a>(
        rows: impl IntoIterator<Item = &'a WaitingRow>,
        typesetter: &Typesetter,
    ) -> Self {
        let advance_px = typesetter.width_px(" ");
        let (mut name_px, mut project_px, mut host_px) = (0, 0, 0);
        for row in rows {
            name_px = name_px.max(typesetter.width_px(&row.name));
            project_px = project_px.max(row.project.as_deref().map_or(0, |project| {
                COLUMN_GAP_ADVANCES * advance_px + typesetter.width_px(project)
            }));
            host_px = host_px.max(row.host.as_deref().map_or(0, |host| {
                COLUMN_GAP_ADVANCES * advance_px
                    + typesetter.width_px(HOST_PREFIX)
                    + typesetter.width_px(host)
            }));
        }
        let name_left_px = typesetter.width_px(MARKER) + MARKER_GAP_ADVANCES * advance_px;
        Self {
            name_left_px,
            project_left_px: name_left_px + name_px + COLUMN_GAP_ADVANCES * advance_px,
            width_px: name_left_px + name_px + project_px + host_px,
        }
    }

    pub(super) fn width_px(self) -> usize {
        self.width_px
    }
}

/// Draws `row` in `rect`, its text inset by `padding_x_px` and centred in a line of
/// `line_height_px`.
pub(super) fn paint_session_row(
    canvas: &mut Canvas,
    typesetter: &mut Typesetter,
    (rect, padding_x_px, line_height_px): (PixelRect, usize, usize),
    columns: SessionColumns,
    row: &WaitingRow,
) {
    let text_left_px = rect.left_px + padding_x_px;
    let line_top_px = rect.top_px + rect.height_px.saturating_sub(line_height_px) / 2;
    let mut write = |left_px: usize, text: &str, weight: Weight, color: Rgba| {
        typesetter.draw(
            canvas,
            (left_px, line_top_px),
            line_height_px,
            text,
            weight,
            color,
        );
    };
    write(text_left_px, MARKER, Weight::Bold, CLAWD);
    write(
        text_left_px + columns.name_left_px,
        &row.name,
        Weight::Regular,
        INK,
    );
    if let Some(project) = &row.project {
        write(
            text_left_px + columns.project_left_px,
            project,
            Weight::Regular,
            MUTED,
        );
    }
    if let Some(host) = &row.host {
        let host_left_px = rect
            .right_px()
            .saturating_sub(padding_x_px + typesetter.width_px(host));
        let prefix_left_px = host_left_px.saturating_sub(typesetter.width_px(HOST_PREFIX));
        typesetter.draw(
            canvas,
            (prefix_left_px, line_top_px),
            line_height_px,
            HOST_PREFIX,
            Weight::Regular,
            FAINT,
        );
        typesetter.draw(
            canvas,
            (host_left_px, line_top_px),
            line_height_px,
            host,
            Weight::Regular,
            MUTED,
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{HostSession, SessionName};

    use super::*;

    fn row(name: &str, project: Option<&str>, host: Option<&str>) -> WaitingRow {
        WaitingRow {
            session: HostSession::local(SessionName::try_new(name.to_owned()).unwrap()),
            name: name.to_owned(),
            project: project.map(str::to_owned),
            host: host.map(str::to_owned),
        }
    }

    #[test]
    fn columns_fit_the_longest_name_project_and_host_of_the_list() {
        let typesetter = Typesetter::new(14.0);
        let advance_px = typesetter.width_px(" ");
        let rows = [
            row("orchard-12", None, None),
            row("shed", Some("Greenhouse"), Some("gus")),
        ];

        let columns = SessionColumns::measure(&rows, &typesetter);

        assert_eq!(columns.name_left_px, 3 * advance_px);
        assert_eq!(columns.project_left_px, (3 + 10 + 3) * advance_px);
        assert_eq!(columns.width_px(), (3 + 10 + 3 + 10 + 3 + 6) * advance_px);
        assert_eq!(
            SessionColumns::measure(&rows[..1], &typesetter).width_px(),
            (3 + 10) * advance_px,
            "a list without projects or hosts leaves no room for them"
        );
    }
}
