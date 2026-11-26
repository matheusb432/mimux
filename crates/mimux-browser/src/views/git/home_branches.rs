//! Home's Branches section: the branch state of the git module's projects, live, with Push on
//! each branch GitHub lacks and Push all after its confirmation.

use std::collections::BTreeSet;

use gtl_models::projects::{branches::ProjectBranches, catalogue::ProjectId};
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, use_i18n};

use super::{
    branch_rows::{BranchRows, PushedBranches},
    branches_feed::{BranchesFeed, use_branches_feed},
    branches_section::BranchesSection,
    push::{PushAllResults, PushOutcome, PushResult, push_all, push_branch},
};
use crate::shared::{
    grpc::module_status_message,
    toast::toast_context::ToastContext,
    ui::{
        dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
        icon_button::{IconButton, IconButtonVariant},
        lucide_icon::LucideIcon,
    },
};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum PushAllStage {
    #[default]
    Idle,
    /// The dry run is in flight.
    Planning,
    /// The owner reads what the dry run found, before pushing.
    Confirming(PushAllResults),
    Pushing,
}

/// The section's pushes under way and what they report.
#[derive(Clone, Copy)]
struct BranchPushes {
    feed: ReadSignal<BranchesFeed>,
    pushing: RwSignal<BTreeSet<ProjectId>>,
    /// Pushes that succeeded since the watch last reported their projects, so their rows show
    /// GitHub caught up at once.
    pushed: RwSignal<PushedBranches>,
    stage: RwSignal<PushAllStage>,
    confirm_open: RwSignal<bool>,
    toasts: ToastContext,
}

impl BranchPushes {
    fn new(feed: ReadSignal<BranchesFeed>) -> Self {
        Self {
            feed,
            pushing: RwSignal::new(BTreeSet::new()),
            pushed: RwSignal::new(PushedBranches::default()),
            stage: RwSignal::new(PushAllStage::Idle),
            confirm_open: RwSignal::new(false),
            toasts: expect_context::<ToastContext>(),
        }
    }

    /// Pushes `project`'s branch, unless it or Push all is pushing.
    fn push(self, client: MimuxClient, locale: Locale, project: ProjectId) {
        if self
            .pushing
            .with_untracked(|pushing| pushing.contains(&project))
            || self
                .stage
                .with_untracked(|stage| *stage == PushAllStage::Pushing)
        {
            return;
        }
        self.pushing.update(|pushing| {
            pushing.insert(project.clone());
        });
        spawn_local(async move {
            let pushed = push_branch(&client, &project).await;
            if let Ok(result) = &pushed
                && result.outcome.left_github_matching()
            {
                self.record_pushed(|state| state.id == project);
            }
            self.pushing.try_update(|pushing| pushing.remove(&project));
            self.report_push(locale, pushed);
        });
    }

    /// Records the pushes that succeeded, for the projects `pushed` selects in the watch's
    /// latest state. A push outlives a visit to Home, so this does nothing once the section is
    /// gone.
    fn record_pushed(self, pushed: impl Fn(&ProjectBranches) -> bool) {
        let Some(states) = self.feed.try_with_untracked(|feed| match feed {
            BranchesFeed::Known(snapshot) => snapshot
                .projects()
                .iter()
                .filter(|state| pushed(state))
                .cloned()
                .collect(),
            BranchesFeed::Loading | BranchesFeed::Absent => Vec::new(),
        }) else {
            return;
        };
        self.pushed.try_update(|recorded| recorded.record(states));
    }

    /// Forgets each recorded push once the watch reports its project again.
    fn follow_feed(self) {
        Effect::new(move |_| {
            self.feed.with(|feed| match feed {
                BranchesFeed::Known(snapshot) => self
                    .pushed
                    .maybe_update(|pushed| pushed.forget_superseded(snapshot)),
                BranchesFeed::Loading | BranchesFeed::Absent => (),
            });
        });
    }

    fn report_push(self, locale: Locale, pushed: Result<PushResult, tonic::Status>) {
        let result = match pushed {
            Ok(result) => result,
            Err(status) => {
                let reason = module_status_message(locale, &status);
                self.toasts.error(push_failed_message(locale, &reason));
                return;
            }
        };
        match result.outcome {
            PushOutcome::Pushed => self.toasts.success(pushed_message(locale, &result)),
            PushOutcome::UpToDate => {
                self.toasts.success(td_string!(locale, git.already_pushed));
            }
            _ => self
                .toasts
                .error(push_failed_message(locale, &result.detail)),
        }
    }

    /// Asks what Push all would push, then for the owner's confirmation.
    fn plan(self, client: MimuxClient, locale: Locale) {
        if self
            .stage
            .with_untracked(|stage| *stage != PushAllStage::Idle)
        {
            return;
        }
        self.stage.set(PushAllStage::Planning);
        spawn_local(async move {
            let planned = push_all(&client, true).await;
            self.stage.try_set(PushAllStage::Idle);
            match planned {
                Ok(plan) if plan.planned().is_empty() => {
                    self.toasts.success(td_string!(locale, git.nothing_to_push));
                }
                Ok(plan) => {
                    self.stage.try_set(PushAllStage::Confirming(plan));
                    self.confirm_open.try_set(true);
                }
                Err(status) => self.toasts.error(push_all_failed_message(locale, &status)),
            }
        });
    }

    /// Pushes what the confirmation listed.
    fn confirm(self, client: MimuxClient, locale: Locale) {
        if !self
            .stage
            .with_untracked(|stage| matches!(stage, PushAllStage::Confirming(_)))
        {
            return;
        }
        self.stage.set(PushAllStage::Pushing);
        self.confirm_open.set(false);
        spawn_local(async move {
            let pushed = push_all(&client, false).await;
            if let Ok(results) = &pushed {
                let matching = results.left_github_matching();
                self.record_pushed(|state| matching.contains(state.name.as_str()));
            }
            self.stage.try_set(PushAllStage::Idle);
            match pushed {
                Ok(results) if results.failures().is_empty() => {
                    self.toasts.success(push_all_summary(locale, &results));
                }
                Ok(results) => self.toasts.error(push_all_summary(locale, &results)),
                Err(status) => self.toasts.error(push_all_failed_message(locale, &status)),
            }
        });
    }

    /// Drops the plan once its confirmation closed without pushing.
    fn follow_confirmation(self) {
        Effect::new(move |_| {
            if !self.confirm_open.get()
                && self
                    .stage
                    .with_untracked(|stage| matches!(stage, PushAllStage::Confirming(_)))
            {
                self.stage.set(PushAllStage::Idle);
            }
        });
    }
}

#[component]
pub(crate) fn HomeBranches() -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let feed = use_branches_feed();
    let pushes = BranchPushes::new(feed);
    pushes.follow_confirmation();
    pushes.follow_feed();
    let rows = Memo::new(move |_| {
        feed.with(|feed| match feed {
            BranchesFeed::Known(snapshot) => pushes.pushing.with(|pushing| {
                pushes
                    .pushed
                    .with(|pushed| BranchRows::new(snapshot, pushing, pushed))
            }),
            BranchesFeed::Loading | BranchesFeed::Absent => BranchRows::default(),
        })
    });
    let push_client = client.clone();
    let on_push = Callback::new(move |project: ProjectId| {
        pushes.push(push_client.clone(), i18n.get_locale_untracked(), project);
    });
    let plan_client = client.clone();
    let on_push_all = Callback::new(move |()| {
        pushes.plan(plan_client.clone(), i18n.get_locale_untracked());
    });
    let on_confirm = Callback::new(move |()| {
        pushes.confirm(client.clone(), i18n.get_locale_untracked());
    });
    let plan = Memo::new(move |_| {
        pushes.stage.with(|stage| match stage {
            PushAllStage::Confirming(plan) => plan.clone(),
            _ => PushAllResults::default(),
        })
    });
    let push_all_busy = Signal::derive(move || {
        matches!(
            pushes.stage.get(),
            PushAllStage::Planning | PushAllStage::Pushing
        )
    });
    view! {
        <BranchesSection rows=rows.into() push_all_busy on_push on_push_all />
        <PushAllDialog open=pushes.confirm_open plan on_confirm />
    }
}

#[component]
fn PushAllDialog(
    open: RwSignal<bool>,
    plan: Memo<PushAllResults>,
    on_confirm: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <ConfirmationDialog open trigger_test_id="push-all-branches">
            <ConfirmationDialogContent
                title=t_string!(i18n, git.push_all_title)
                description=t_string!(i18n, git.push_all_description)
                close_label=t_string!(i18n, common.close)
            >
                <ul class="home-branches-plan">
                    {move || {
                        plan.with(PushAllResults::planned)
                            .into_iter()
                            .map(|subject| view! { <li>{subject}</li> })
                            .collect_view()
                    }}
                </ul>
                <Show when=move || plan.with(|plan| !plan.excluded.is_empty())>
                    <p class="home-branches-excluded">
                        {move || {
                            let projects = plan.with(|plan| plan.excluded.join(", "));
                            t_string!(i18n, git.push_all_excluded, projects = projects)
                        }}
                    </p>
                </Show>
                <DialogActions slot:actions>
                    <IconButton
                        variant=IconButtonVariant::Primary
                        aria_label_signal=Signal::derive(move || t_string!(i18n, git.push_all))
                        on_click=on_confirm
                    >
                        <LucideIcon icon=icondata::LuArrowUpToLine size=24 />
                    </IconButton>
                </DialogActions>
            </ConfirmationDialogContent>
        </ConfirmationDialog>
    }
}

fn pushed_message(locale: Locale, result: &PushResult) -> String {
    td_string!(locale, git.pushed, subject = result.subject()).to_owned()
}

fn push_failed_message(locale: Locale, reason: &str) -> String {
    td_string!(locale, git.push_failed, reason = reason).to_owned()
}

fn push_all_failed_message(locale: Locale, status: &tonic::Status) -> String {
    td_string!(
        locale,
        git.push_all_failed,
        reason = module_status_message(locale, status)
    )
    .to_owned()
}

/// What Push all did, in one line.
fn push_all_summary(locale: Locale, results: &PushAllResults) -> String {
    let pushed = match results.pushed() {
        0 => td_string!(locale, git.pushed_nothing).to_owned(),
        count => td_string!(locale, git.pushed_count, count = count).to_owned(),
    };
    let failures = results.failures();
    if failures.is_empty() {
        pushed
    } else {
        format!("{pushed}; {}", failures.join("; "))
    }
}
