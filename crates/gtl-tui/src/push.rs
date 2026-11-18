use std::time::{Duration, Instant};

use gtl_models::{
    diffs::{CommitId, CommitIdAbbreviation},
    failure::{Failure, PushFailure},
    paths::RepositoryRoot,
};
use gtl_wire::viewer::push::{ViewerPushPreview, ViewerPushRequest};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph},
};
use unicode_width::UnicodeWidthStr as _;

use super::{
    browser::{self, Ellipsis},
    dialog::{ConfirmDialog, Confirmation},
    document::printable,
    theme::ThemeStyles,
};

pub(super) const CONFIRM_NAME: &str = "Push";
/// Follows a pushed commit, or a diff whose shown commits are all pushed.
pub(super) const PUSHED_MARK: &str = " ✓ pushed";
pub(super) const ANIMATION_INTERVAL: Duration = Duration::from_millis(80);
const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Names one push from its plan to its result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PushId(u64);

impl PushId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
}

/// The running pushes a screen started, oldest first.
#[derive(Default)]
pub(super) struct PushProgress {
    running: Vec<RunningPush>,
}

struct RunningPush {
    id: PushId,
    commits: u64,
    started: Instant,
}

impl PushProgress {
    pub fn start(&mut self, start: &PushStart) {
        self.running.push(RunningPush {
            id: start.id,
            commits: start.commits,
            started: Instant::now(),
        });
    }

    pub fn finish(&mut self, id: PushId) {
        self.running.retain(|push| push.id != id);
    }

    pub const fn is_running(&self) -> bool {
        !self.running.is_empty()
    }

    fn label(&self) -> String {
        match self.running.as_slice() {
            [push] => started_text(push.commits),
            running => format!(
                "Pushing {} in {} pushes…",
                commits_label(running.iter().map(|push| push.commits).sum()),
                running.len()
            ),
        }
    }

    pub const fn height(area_height: u16) -> u16 {
        match area_height {
            12.. => 3,
            _ => 1,
        }
    }

    pub fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: &ThemeStyles) {
        let Some(oldest) = self.running.first() else {
            return;
        };
        let elapsed = oldest.started.elapsed();
        let label = self.label();
        let tick = usize::try_from(elapsed.as_millis() / ANIMATION_INTERVAL.as_millis())
            .unwrap_or(usize::MAX);
        let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
        let block = if area.height >= 3 {
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(theme.accent)
                .title(Span::styled(" PUSHING ", theme.accent_bold))
        } else {
            Block::new()
        }
        .padding(Padding::horizontal(1))
        .style(theme.surface);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let elapsed_label = format!("{}:{:02}", elapsed.as_secs() / 60, elapsed.as_secs() % 60);
        let width = usize::from(inner.width);
        let show_elapsed = width >= label.width() + elapsed_label.width() + 4;
        let label_width = width.saturating_sub(
            2 + if show_elapsed {
                elapsed_label.width() + 2
            } else {
                0
            },
        );
        let fitted = browser::fit(&label, label_width, Ellipsis::Trailing);
        let mut spans = vec![
            Span::styled(format!("{spinner} "), theme.accent_bold),
            Span::styled(fitted, theme.text_bold),
        ];
        if show_elapsed {
            spans.push(Span::raw(
                " ".repeat(width - label.width() - elapsed_label.width() - 2),
            ));
            spans.push(Span::styled(elapsed_label, theme.muted));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect {
                height: inner.height.min(1),
                ..inner
            },
        );
    }
}

pub(super) type PushDialog = ConfirmDialog<PushStart>;

pub(super) struct PushReview {
    pub id: PushId,
    pub request: ViewerPushRequest,
    pub preview: ViewerPushPreview,
    pub confirmation: Confirmation,
}

impl PushReview {
    /// What confirming the review starts.
    pub fn start(&self) -> PushStart {
        let preview = &self.preview;
        let name = preview
            .project
            .clone()
            .unwrap_or_else(|| preview.repository.project_name());
        PushStart {
            id: self.id,
            request: self.request,
            commits: preview.count,
            name: printable(name.as_ref()),
            landing: PushLanding {
                repository: preview.repository.clone(),
                commit: preview.commit.clone(),
            },
        }
    }
}

/// A reviewed push, which confirming starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PushStart {
    pub id: PushId,
    pub request: ViewerPushRequest,
    pub commits: u64,
    /// The project's name for status messages.
    pub name: String,
    pub landing: PushLanding,
}

/// What a push puts on the remote: its repository's branch through `commit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PushLanding {
    pub repository: RepositoryRoot,
    pub commit: CommitId,
}

/// Where `tip`, the newest pushed commit, falls among `commits`, newest first: it and every
/// commit after it are pushed.
pub(super) fn pushed_from<'a>(
    commits: impl IntoIterator<Item = &'a CommitId>,
    tip: Option<&CommitId>,
) -> Option<usize> {
    let tip = tip?;
    commits.into_iter().position(|commit| commit == tip)
}

pub(super) fn started_text(commits: u64) -> String {
    format!("Pushing {}…", commits_label(commits))
}

pub(super) fn pushed_text(start: &PushStart) -> String {
    format!(
        "Pushed {} from {}",
        commits_label(start.commits),
        start.name
    )
}

pub(super) fn commits_label(commits: u64) -> String {
    format!(
        "{commits} {}",
        if commits == 1 { "commit" } else { "commits" }
    )
}

pub(super) fn failure_text(
    failure: Failure,
    describe_failure: fn(&anyhow::Error) -> String,
    refresh_hint: &str,
) -> String {
    match failure {
        Failure::Push(PushFailure::NothingToPush) => "Already up to date".into(),
        Failure::Push(PushFailure::CommitRemoved { commit }) => format!(
            "The branch no longer contains {}; {refresh_hint}",
            commit.abbreviated(CommitIdAbbreviation::TenCharacters)
        ),
        Failure::Push(PushFailure::CheckoutChanged { current }) => {
            format!("Checked out {current}; {refresh_hint}")
        }
        failure => describe_failure(&anyhow::Error::new(gtl_client::ViewerClientError::Failed(
            failure,
        ))),
    }
}
