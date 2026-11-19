//! Home's Branches section as it draws its rows, which the gallery renders without a server.

use gtl_models::projects::catalogue::ProjectId;
use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};

use super::branch_rows::{
    BranchHead, BranchMark, BranchRow, BranchRows, RemoteLabel, divergence_label,
};
use crate::shared::{
    browser_storage::BrowserStorageKey,
    ui::{
        button::{Button, ButtonSize, ButtonVariant},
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
                        <span class="home-branches-count">
                            {move || rows.with(|rows| rows.rows.len())}
                        </span>
                        <span
                            class="home-branches-chevron"
                            data-open=move || (!folded.get()).to_string()
                        >
                            <LucideIcon icon=icondata::LuChevronDown size=18 />
                        </span>
                    </ListRow>
                    <Show when=move || rows.with(BranchRows::any_pushable) || push_all_busy.get()>
                        <Button
                            size=ButtonSize::Compact
                            variant=ButtonVariant::Secondary
                            loading=push_all_busy
                            disabled=push_all_busy
                            on_click=on_push_all
                        >
                            {move || t_string!(i18n, git.push_all)}
                        </Button>
                    </Show>
                </div>
                <Show when=move || !folded.get()>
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
                </Show>
            </section>
        </Show>
    }
}

#[component]
fn BranchRowView(row: BranchRow, on_push: Callback<ProjectId>) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let project = row.project.clone();
    let push = (row.pushable || row.pushing).then(|| {
        view! {
            <Button
                size=ButtonSize::Compact
                variant=ButtonVariant::Secondary
                loading=row.pushing
                disabled=row.pushing
                on_click=Callback::new(move |()| on_push.run(project.clone()))
            >
                {move || t_string!(i18n, git.push)}
            </Button>
        }
    });
    view! {
        <div class="home-branch-row">
            <div class="home-branch-head">
                <strong class="home-branch-project">{row.name.clone()}</strong>
                <code class="home-branch-name">{head_text(locale, &row.head)}</code>
                <span class="home-branch-marks">
                    {row
                        .marks
                        .iter()
                        .map(|mark| {
                            view! {
                                <span class="home-branch-mark" title=mark_title(locale, mark)>
                                    {mark_label(locale, mark)}
                                </span>
                            }
                        })
                        .collect_view()}
                </span>
                {push}
            </div>
            {row
                .worktrees
                .iter()
                .map(|worktree| {
                    let divergence = match worktree.divergence {
                        Some((0, 0)) => String::new(),
                        Some((ahead, behind)) => {
                            format!("{} {}", divergence_label(ahead, behind), worktree.comparison)
                        }
                        None => format!("? {}", worktree.comparison),
                    };
                    view! {
                        <div class="home-branch-worktree">
                            <LucideIcon icon=icondata::LuCornerDownRight size=14 />
                            <code>{head_text(locale, &worktree.head)}</code>
                            <span class="home-branch-mark">{divergence}</span>
                            {worktree
                                .changes
                                .as_ref()
                                .map(|mark| {
                                    view! {
                                        <span
                                            class="home-branch-mark"
                                            title=mark_title(locale, mark)
                                        >
                                            {mark_label(locale, mark)}
                                        </span>
                                    }
                                })}
                        </div>
                    }
                })
                .collect_view()}
        </div>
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

/// Such as `●3`, `↑2 ↓1 GitHub` or `not on gus`.
fn mark_label(locale: Locale, mark: &BranchMark) -> String {
    match mark {
        BranchMark::Changes(files) => format!("●{files}"),
        BranchMark::ChangesUnknown => "●?".to_owned(),
        BranchMark::Diverged {
            remote,
            ahead,
            behind,
        } => format!(
            "{} {}",
            divergence_label(*ahead, *behind),
            remote_text(locale, remote)
        ),
        BranchMark::NotOnRemote(remote) => {
            td_string!(locale, git.not_on, remote = remote_text(locale, remote)).to_owned()
        }
        BranchMark::RemoteUnknown(remote) => format!("? {}", remote_text(locale, remote)),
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
    }
}
