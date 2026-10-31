//! The maker's mark beside an agent or a usage account, which tells Claude Code from Codex.

use leptos::prelude::*;
use mimux_models::agents::AgentHarness;

#[component]
pub(super) fn HarnessMark(harness: AgentHarness) -> impl IntoView {
    let mark = harness.mark();
    let name = match harness {
        AgentHarness::ClaudeCode => "Claude Code",
        AgentHarness::Codex => "Codex",
    };
    let rule = mark.even_odd.then_some("evenodd");
    view! {
        <svg
            class="harness-mark"
            viewBox=mark.view_box
            preserveAspectRatio="xMidYMid"
            role="img"
            aria-label=name
        >
            <title>{name}</title>
            <path
                d=mark.path
                fill=mark.color.unwrap_or("currentColor")
                fill-rule=rule
                clip-rule=rule
            />
        </svg>
    }
}
