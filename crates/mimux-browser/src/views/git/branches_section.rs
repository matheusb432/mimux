//! Home's Branches section as it draws its rows.

use gtl_models::projects::catalogue::ProjectId;
use leptos::prelude::*;
use leptos_i18n::{t_string, td, td_string};
use mimux_i18n::{Locale, use_i18n};

use super::branch_rows::{
    BranchHead, BranchMark, BranchRow, BranchRows, RemoteLabel, WorktreeLine, divergence_label,
};
use crate::shared::{
    browser_storage::BrowserStorageKey,
    ui::{
        icon_button::{IconButton, IconButtonBusyIndicator},
        list_row::ListRow,
        lucide_icon::LucideIcon,
    },
};

const BRANCHES_FOLDED: BrowserStorageKey<bool> =
    BrowserStorageKey::new("mimux.git.branches-folded");

#[component]
pub(crate) fn BranchesSection(
    rows: Signal<BranchRows>,
    push_all_busy: Signal<bool>,
    on_push: Callback<ProjectId>,
    on_push_all: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let (folded, set_folded) = BRANCHES_FOLDED.use_value();
    let shown = move || rows.with(|rows| !rows.rows.is_empty() || rows.up_to_date > 0);
    let pushable = Memo::new(move |_| rows.with(BranchRows::pushable_count));
    view! {
        <Show when=shown>
            <section class="home-branches">
                <div class="home-branches-heading">
                    <ListRow
                        on_click=Callback::new(move |()| {
                            set_folded.update(|folded| *folded = !*folded);
                        })
                        attr:aria-expanded=move || (!folded.get()).to_string()
                    >
                        <LucideIcon icon=icondata::LuGitBranch size=18 />
                        <strong>{move || t_string!(i18n, git.branches)}</strong>
                        <span class="home-branches-summary">
                            {move || rows.with(|rows| rows.rows.len())}
                            <Show when=move || {
                                pushable.get() > 0
                            }>
                                " · "
                                <span class="home-branches-to-push">
                                    {move || t_string!(i18n, git.to_push, count = pushable.get())}
                                </span>
                            </Show>
                        </span>
                        <span
                            class="home-branches-chevron"
                            data-open=move || (!folded.get()).to_string()
                        >
                            <LucideIcon icon=icondata::LuChevronDown size=18 />
                        </span>
                    </ListRow>
                    <Show when=move || { pushable.get() > 0 || push_all_busy.get() }>
                        <span class="home-branches-action">
                            <PushButton
                                label=Signal::derive(move || t_string!(i18n, git.push_all))
                                busy=push_all_busy
                                on_click=on_push_all
                                test_id="push-all-branches"
                            />
                        </span>
                    </Show>
                </div>
                <Show when=move || !folded.get()>
                    <div class="home-branches-list">
                        <For each=move || rows.get().rows key=|row| format!("{row:?}") let:row>
                            <BranchRowView row on_push />
                        </For>
                        <Show when=move || rows.with(|rows| rows.up_to_date > 0)>
                            <p class="home-branches-up-to-date">
                                {move || {
                                    t_string!(
                                        i18n, git.up_to_date, count = rows.with(|rows| rows.up_to_date)
                                    )
                                }}
                            </p>
                        </Show>
                    </div>
                </Show>
            </section>
        </Show>
    }
}

/// The glass push icon at the end of the heading or of a row, turning while its push runs.
#[component]
fn PushButton(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] busy: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional, into)] test_id: MaybeProp<String>,
) -> impl IntoView {
    view! {
        <IconButton
            aria_label_signal=label
            aria_busy=busy
            busy_indicator=IconButtonBusyIndicator::Spinner
            compact=true
            on_click
            test_id
        >
            <LucideIcon icon=icondata::LuArrowUpToLine size=17 />
        </IconButton>
    }
}

#[component]
fn BranchRowView(row: BranchRow, on_push: Callback<ProjectId>) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let push = (row.pushable || row.pushing).then(|| {
        let project = row.project.clone();
        let name = row.name.clone();
        view! {
            <PushButton
                label=Signal::derive(move || {
                    t_string!(i18n, git.push_project, project = name.clone())
                })
                busy=row.pushing
                on_click=Callback::new(move |()| on_push.run(project.clone()))
            />
        }
    });
    let worktrees = (!row.worktrees.is_empty()).then(|| {
        view! {
            <div class="home-branch-worktrees">
                {row
                    .worktrees
                    .iter()
                    .map(|worktree| view! { <WorktreeLineView worktree=worktree.clone() /> })
                    .collect_view()}
            </div>
        }
    });
    view! {
        <div class="home-branch-row">
            <div class="home-branch-line">
                <strong class="home-branch-project">{row.name.clone()}</strong>
                {head_name(locale, &row.head)}
                <span class="home-branch-marks">
                    {row
                        .marks
                        .iter()
                        .map(|mark| view! { <MarkChip mark=mark.clone() /> })
                        .collect_view()}
                </span>
                <span class="home-branches-action">{push}</span>
            </div>
            {worktrees}
        </div>
    }
}

/// A linked worktree under its row, its marks aligned with the rows' marks.
#[component]
fn WorktreeLineView(worktree: WorktreeLine) -> impl IntoView {
    let locale = use_i18n().get_locale_untracked();
    let divergence = match worktree.divergence {
        Some((0, 0)) => None,
        Some((ahead, behind)) => Some(divergence_label(ahead, behind)),
        None => Some("?".to_owned()),
    };
    view! {
        <div class="home-branch-worktree">
            {head_name(locale, &worktree.head)}
            <span class="home-branch-marks">
                {worktree.changes.map(|mark| view! { <MarkChip mark /> })}
                {divergence
                    .map(|counts| {
                        view! {
                            <span class="home-branch-divergence">
                                {counts} " "
                                <span class="home-branch-comparison">{worktree.base}</span>
                            </span>
                        }
                    })}
                {worktree
                    .upstream
                    .into_iter()
                    .map(|mark| view! { <MarkChip mark /> })
                    .collect_view()}
            </span> <span class="home-branches-action"></span>
        </div>
    }
}

/// One mark as a chip, such as `●3`, `↑2 ↓1` and GitHub's icon, or `not on gus`.
#[component]
fn MarkChip(mark: BranchMark) -> impl IntoView {
    let locale = use_i18n().get_locale_untracked();
    let title = mark_title(locale, &mark);
    let content = match mark {
        BranchMark::Changes(files) => view! {
            <span class="home-branch-dot" aria-hidden="true"></span>
            {files}
        }
        .into_any(),
        BranchMark::ChangesUnknown => view! {
            <span class="home-branch-dot" aria-hidden="true"></span>
            "?"
        }
        .into_any(),
        BranchMark::Diverged {
            remote,
            ahead,
            behind,
        } => view! {
            {divergence_label(ahead, behind)}
            " "
            <RemoteTag remote />
        }
        .into_any(),
        BranchMark::NotOnRemote(remote) => td!(
            locale,
            git.not_on,
            remote = move || view! { <RemoteTag remote=remote.clone() /> }
        )
        .into_any(),
        BranchMark::RemoteUnknown(remote) => view! {
            "? "
            <RemoteTag remote />
        }
        .into_any(),
        BranchMark::LocalOnly(commits) => view! {
            {divergence_label(commits, 0)}
            " "
            {td_string!(locale, git.local)}
        }
        .into_any(),
        BranchMark::UpstreamUnknown => view! {
            "? "
            {td_string!(locale, git.upstream)}
        }
        .into_any(),
    };
    view! {
        <span class="home-branch-mark" title=title>
            {content}
        </span>
    }
}

/// GitHub as its icon, named for assistive technology, and another box by its name.
#[component]
fn RemoteTag(remote: RemoteLabel) -> impl IntoView {
    let locale = use_i18n().get_locale_untracked();
    match remote {
        RemoteLabel::GitHub => view! {
            <span class="home-branch-remote" data-remote="github">
                <LucideIcon icon=icondata::LuGithub size=11 />
                <span class="ui-accessible-label">{td_string!(locale, git.github)}</span>
            </span>
        }
        .into_any(),
        RemoteLabel::OtherBox(name) => {
            view! { <span class="home-branch-remote">{name}</span> }.into_any()
        }
    }
}

fn head_name(locale: Locale, head: &BranchHead) -> impl IntoView + use<> {
    let state = match head {
        BranchHead::Branch(_) => "branch",
        BranchHead::Detached => "detached",
        BranchHead::Unreadable => "unreadable",
    };
    view! {
        <code class="home-branch-name" data-head=state>
            {head_text(locale, head)}
        </code>
    }
}

fn head_text(locale: Locale, head: &BranchHead) -> String {
    match head {
        BranchHead::Branch(name) => name.clone(),
        BranchHead::Detached => td_string!(locale, git.detached).to_owned(),
        BranchHead::Unreadable => td_string!(locale, git.unreadable).to_owned(),
    }
}

fn remote_text(locale: Locale, remote: &RemoteLabel) -> String {
    match remote {
        RemoteLabel::GitHub => td_string!(locale, git.github).to_owned(),
        RemoteLabel::OtherBox(name) => name.clone(),
    }
}

fn mark_title(locale: Locale, mark: &BranchMark) -> String {
    match mark {
        BranchMark::Changes(files) => {
            td_string!(locale, git.uncommitted, count = *files).to_owned()
        }
        BranchMark::ChangesUnknown => td_string!(locale, git.uncommitted_unknown).to_owned(),
        BranchMark::Diverged {
            remote,
            ahead,
            behind,
        } => td_string!(
            locale,
            git.diverged,
            ahead = *ahead,
            behind = *behind,
            remote = remote_text(locale, remote)
        )
        .to_owned(),
        BranchMark::NotOnRemote(remote) => td_string!(
            locale,
            git.not_on_title,
            remote = remote_text(locale, remote)
        )
        .to_owned(),
        BranchMark::RemoteUnknown(remote) => td_string!(
            locale,
            git.remote_unknown,
            remote = remote_text(locale, remote)
        )
        .to_owned(),
        BranchMark::LocalOnly(commits) => {
            td_string!(locale, git.local_only, count = *commits).to_owned()
        }
        BranchMark::UpstreamUnknown => td_string!(locale, git.upstream_unknown).to_owned(),
    }
}
