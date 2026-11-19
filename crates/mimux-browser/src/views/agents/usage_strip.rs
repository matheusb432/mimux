//! Claude and Codex usage of the accounts the shared account choice shows, pinned to the foot of
//! the Agents screen, after the MUX-0325 One strip of chips pick: a chip per account with its
//! fuller window tagged with its kind, on one line that scrolls sideways, which unfold upward into
//! a row per account with both windows.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    agents::{AgentElapsed, AgentTime},
    claude_usage::{
        ClaudeAccountUsage, ClaudeUsage, UsageUnavailableReason, UsageWindow, UsageWindowKind,
    },
};

use super::{
    agent_labels::elapsed_text,
    harness_mark::HarnessMark,
    usage_feed::{UsageFeed, use_usage_feed},
};
use crate::shared::ui::{
    lucide_icon::LucideIcon,
    skeleton::{Skeleton, SkeletonShape},
};

#[component]
pub(crate) fn UsageStrip(now: ReadSignal<AgentTime>) -> impl IntoView {
    let i18n = use_i18n();
    let usage = use_usage_feed();
    let unfolded = RwSignal::new(false);
    let toggle = move || unfolded.update(bool::toggle);
    let accounts = Memo::new(move |_| {
        usage.with(|usage| {
            usage
                .known()
                .map_or_default(|usage| usage.shown_accounts().cloned().collect::<Vec<_>>())
        })
    });
    // Names tell accounts apart whenever the server knows several, as on native surfaces.
    let named = Memo::new(move |_| {
        usage.with(|usage| {
            usage
                .known()
                .is_some_and(|usage| usage.usage.accounts.len() > 1)
        })
    });
    let loading = move || usage.with(|usage| *usage == UsageFeed::Loading);
    view! {
        <Show when=loading>
            <UsageStripPlaceholder />
        </Show>
        <Show when=move || accounts.with(|accounts| !accounts.is_empty())>
            <section class="usage-strip">
                <Show when=move || unfolded.get()>
                    <UsageRows accounts named now />
                </Show>
                <div class="usage-bar">
                    // The toggle button is the accessible control; tapping the chips, which scroll
                    // sideways to stay on one line, toggles too.
                    <div class="usage-chips" on:click=move |_| toggle()>
                        {move || {
                            let named = named.get();
                            accounts
                                .get()
                                .into_iter()
                                .map(|account| view! { <UsageChip account named /> })
                                .collect_view()
                        }}
                    </div>
                    <button
                        type="button"
                        class="usage-toggle"
                        aria-expanded=move || unfolded.get().to_string()
                        aria-label=move || {
                            if unfolded.get() {
                                t_string!(i18n, agents.usage_hide)
                            } else {
                                t_string!(i18n, agents.usage_show)
                            }
                        }
                        on:click=move |_| toggle()
                    >
                        <LucideIcon icon=icondata::LuChevronUp size=16 />
                    </button>
                </div>
            </section>
        </Show>
    }
}

/// Holds the strip's height while the first usage loads.
#[component]
fn UsageStripPlaceholder() -> impl IntoView {
    view! {
        <section class="usage-strip" aria-busy="true">
            <div class="usage-bar">
                <div class="usage-chips">
                    {["5.5rem", "7rem", "5rem"]
                        .into_iter()
                        .map(|width| {
                            view! {
                                <span class="usage-chip">
                                    <Skeleton shape=SkeletonShape::Round width="1rem" />
                                    <Skeleton width />
                                </span>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        </section>
    }
}

#[component]
fn UsageChip(account: ClaudeAccountUsage, named: bool) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let name = named.then(|| account.account.name.to_string());
    let harness = account.account.harness;
    match account.usage {
        ClaudeUsage::Unavailable(_) => view! {
            <span class="usage-chip">
                <HarnessMark harness />
                <span class="usage-problem"></span>
                {name.unwrap_or_else(|| td_string!(locale, agents.usage_title).to_owned())}
            </span>
        }
        .into_any(),
        ClaudeUsage::Pending => view! {
            <span class="usage-chip">
                <HarnessMark harness />
                {name.unwrap_or_else(|| td_string!(locale, agents.usage_title).to_owned())}
                <span class="usage-faint">"…"</span>
            </span>
        }
        .into_any(),
        ClaudeUsage::Sampled { windows, .. } => {
            let label = name.unwrap_or_else(|| td_string!(locale, agents.usage_title).to_owned());
            view! {
                <span class="usage-chip">
                    <HarnessMark harness />
                    {label}
                    {windows
                        .fuller()
                        .and_then(|(kind, window)| Some((kind, window.used?)))
                        .map(|(kind, used)| {
                            view! {
                                <UsageMeter percent=used.whole() high=used.is_high() />
                                <span class="usage-faint">{short_kind_text(locale, kind)}</span>
                                <span class="usage-percent" data-high=used.is_high().to_string()>
                                    {format!("{}%", used.whole())}
                                </span>
                            }
                        })}
                </span>
            }
            .into_any()
        }
    }
}

/// A row per account under a 5 hours and a Week column: each window's meter, share, and the time
/// before it resets.
#[component]
fn UsageRows(
    accounts: Memo<Vec<ClaudeAccountUsage>>,
    named: Memo<bool>,
    now: ReadSignal<AgentTime>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="usage-rows">
            <span></span>
            <span class="usage-heading">{t_string!(i18n, agents.usage_five_hour)}</span>
            <span class="usage-heading">{t_string!(i18n, agents.usage_week)}</span>
            {move || {
                let accounts = accounts.get();
                let named = named.get();
                let locale = i18n.get_locale();
                accounts
                    .into_iter()
                    .map(|account| {
                        let name = named.then(|| account.account.name.to_string());
                        let harness = account.account.harness;
                        let usage = match account.usage {
                            ClaudeUsage::Sampled { windows, .. } => {
                                view! {
                                    <UsageCell window=windows.five_hour now />
                                    <UsageCell window=windows.seven_day now />
                                }
                                    .into_any()
                            }
                            ClaudeUsage::Pending => {
                                view! {
                                    <span class="usage-reason">
                                        {td_string!(locale, agents.usage_pending)}
                                    </span>
                                }
                                    .into_any()
                            }
                            ClaudeUsage::Unavailable(reason) => {
                                view! {
                                    <span class="usage-reason">
                                        <span class="usage-problem"></span>
                                        {reason_text(locale, reason)}
                                    </span>
                                }
                                    .into_any()
                            }
                        };
                        view! {
                            <span class="usage-name">
                                <HarnessMark harness />
                                {name}
                            </span>
                            {usage}
                        }
                    })
                    .collect_view()
            }}
        </div>
    }
}

#[component]
fn UsageCell(window: Option<UsageWindow>, now: ReadSignal<AgentTime>) -> impl IntoView {
    let i18n = use_i18n();
    let Some((used, resets_at)) = window.and_then(|window| Some((window.used?, window.resets_at)))
    else {
        return view! { <span class="usage-cell usage-faint">"—"</span> }.into_any();
    };
    view! {
        <span class="usage-cell">
            <span class="usage-cell-top">
                <UsageMeter percent=used.whole() high=used.is_high() />
                <span class="usage-percent" data-high=used.is_high().to_string()>
                    {format!("{}%", used.whole())}
                </span>
            </span>
            {resets_at
                .map(|resets_at| {
                    view! {
                        <span class="usage-faint">
                            {move || {
                                let locale = i18n.get_locale();
                                let elapsed = elapsed_text(
                                    locale,
                                    AgentElapsed::between(now.get(), resets_at),
                                );
                                td_string!(locale, agents.usage_resets_in, elapsed = elapsed)
                            }}
                        </span>
                    }
                })}
        </span>
    }
    .into_any()
}

#[component]
fn UsageMeter(percent: u8, high: bool) -> impl IntoView {
    view! {
        <span
            class="usage-meter"
            aria-hidden="true"
            data-high=high.to_string()
            data-full=(percent >= 100).to_string()
        >
            <span style:width=format!("{percent}%")></span>
        </span>
    }
}

fn short_kind_text(locale: Locale, kind: UsageWindowKind) -> &'static str {
    match kind {
        UsageWindowKind::FiveHour => td_string!(locale, agents.usage_five_hour_short),
        UsageWindowKind::SevenDay => td_string!(locale, agents.usage_week_short),
    }
}

fn reason_text(locale: Locale, reason: UsageUnavailableReason) -> &'static str {
    match reason {
        UsageUnavailableReason::SignIn => td_string!(locale, agents.usage_sign_in),
        UsageUnavailableReason::LoginExpired => td_string!(locale, agents.usage_login_expired),
        UsageUnavailableReason::Credentials => td_string!(locale, agents.usage_credentials),
        UsageUnavailableReason::RateLimited => td_string!(locale, agents.usage_rate_limited),
        UsageUnavailableReason::Offline => td_string!(locale, agents.usage_offline),
        UsageUnavailableReason::Failed => td_string!(locale, agents.usage_failed),
        UsageUnavailableReason::OutOfDate => td_string!(locale, agents.usage_out_of_date),
    }
}
