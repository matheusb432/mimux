//! Draws the grouping model's proposals with their reasons and accept marks.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize as _},
    text::{Line, Span},
    widgets::{Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr as _;

use super::{COLOR_ALERT, COLOR_EMPHASIS, COLOR_MUTED, clean, focus_style, markdown, panel, popup};
use crate::{
    app::{App, Dialog},
    browser::Browser,
    grouping_review::{GroupingReview, Proposal, ProposalItem},
};

const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];
const DETAIL_INDENT: &str = "    ";

pub(super) fn render(frame: &mut Frame, bounds: Rect, app: &App) {
    let Some(Dialog::Grouping(review)) = &app.dialog else {
        return;
    };
    let area = popup(bounds, app.arrangement.popup_width_percent(86), 86);
    frame.render_widget(Clear, area);
    let block = panel(format!(" Grouping proposals · {} ", review.project));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(items) = &review.items else {
        frame.render_widget(
            Paragraph::new(waiting_lines(review, app.tick)).wrap(Wrap { trim: false }),
            inner,
        );
        return;
    };
    let applying = app.pending.as_ref().is_some_and(|pending| pending.writes);
    let [summary, list] =
        Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(inner);
    let mut status = vec![
        format!("{} of {} accepted", review.accepted_count(), items.len()).bold(),
        Span::raw("  "),
    ];
    status.push(if applying {
        format!("{} applying…", SPINNER[app.tick % SPINNER.len()]).fg(COLOR_EMPHASIS)
    } else {
        "Space accepts or rejects · Ctrl-s applies the accepted proposals · Esc discards"
            .fg(COLOR_MUTED)
    });
    let mut summary_lines = vec![Line::from(status)];
    if let Some(error) = &review.error {
        summary_lines.push(Line::from(clean(error)).fg(COLOR_ALERT));
    }
    frame.render_widget(Paragraph::new(summary_lines), summary);
    let width = usize::from(list.width).max(1);
    let rows = items
        .iter()
        .map(|item| ListItem::new(item_lines(item, &app.browser, width)))
        .collect::<Vec<_>>();
    frame.render_stateful_widget(
        List::new(rows).highlight_style(focus_style()),
        list,
        &mut ListState::default().with_selected(Some(review.selected)),
    );
}

/// While the model works, or after it failed before answering.
fn waiting_lines(review: &GroupingReview, tick: usize) -> Vec<Line<'static>> {
    if let Some(error) = &review.error {
        return vec![
            Line::from("The grouping model did not answer.")
                .fg(COLOR_ALERT)
                .bold(),
            Line::from(clean(error)).fg(COLOR_ALERT),
            Line::default(),
            Line::from("Esc returns; G asks again.").fg(COLOR_MUTED),
        ];
    }
    vec![
        Line::from(vec![
            SPINNER[tick % SPINNER.len()].fg(COLOR_EMPHASIS),
            Span::raw(format!(
                " Asking the grouping model about {}'s open tasks… {} s",
                review.project,
                review.started.elapsed().as_secs()
            )),
        ]),
        Line::default(),
        Line::from(
            "Answers can take up to two minutes. Nothing changes until you accept proposals and apply them; Esc cancels.",
        )
        .fg(COLOR_MUTED),
    ]
}

/// The proposal and its accept mark, then its reason and the tasks it names.
fn item_lines(item: &ProposalItem, browser: &Browser, width: usize) -> Vec<Line<'static>> {
    let mark = if item.accepted { "[x] " } else { "[ ] " };
    let style = if item.accepted {
        Style::new()
    } else {
        Style::new().fg(COLOR_MUTED)
    };
    let mut lines = Vec::new();
    let (heading, reason, tasks) = match &item.proposal {
        Proposal::Group(group) => {
            let kind = if group.existing { "existing" } else { "new" };
            let parent = group
                .parent
                .as_ref()
                .map_or_default(|parent| format!(" under {parent}"));
            let count = group.members.len();
            let heading = format!(
                "{kind} group {}{parent} · {count} task{}",
                group.name,
                if count == 1 { "" } else { "s" }
            );
            (
                heading,
                &group.reason,
                group.members.iter().collect::<Vec<_>>(),
            )
        }
        Proposal::Fold(fold) => {
            let effect = if fold.choice.is_followup() {
                "folds under its blocker (followup)"
            } else {
                "keeps its own row (independent)"
            };
            (
                format!("{} {effect}", fold.task),
                &fold.reason,
                vec![&fold.task],
            )
        }
    };
    lines.push(Line::from(vec![
        Span::styled(mark, style.bold()),
        Span::styled(clean(&heading), style.bold()),
    ]));
    let detail_width = width.saturating_sub(DETAIL_INDENT.width()).max(1);
    for row in markdown::wrap(clean(reason), detail_width, detail_width) {
        lines.push(Line::from(format!("{DETAIL_INDENT}{row}")).fg(COLOR_MUTED));
    }
    for id in tasks {
        let title = browser
            .records
            .iter()
            .find(|record| record.id.task() == Some(id))
            .map_or_else(|| "(not loaded)".to_string(), |record| clean(&record.title));
        lines.push(Line::from(vec![
            Span::raw(DETAIL_INDENT),
            Span::styled(format!("{:<9} ", id.as_ref()), style),
            Span::styled(title, style),
        ]));
    }
    lines
}
