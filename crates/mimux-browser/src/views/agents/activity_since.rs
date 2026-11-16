//! How long a row's agent or app item has worked, waited, or been done, as a pill tinted with its
//! state, so a done row and a long-running one differ at a glance without motion.

use leptos::prelude::*;
use mimux_models::{
    agents::{AgentActivity, AgentTurnEnding},
    apps::items::AppItemState,
};

use crate::shared::ui::lucide_icon::LucideIcon;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ActivitySinceTone {
    Working,
    Waiting,
    Errored,
    Done,
    Stopped,
    Closed,
}

impl ActivitySinceTone {
    pub(crate) const fn from_agent(activity: &AgentActivity, closed: bool) -> Self {
        if closed {
            return Self::Closed;
        }
        match activity {
            AgentActivity::Working => Self::Working,
            AgentActivity::Waiting(_) => Self::Waiting,
            AgentActivity::Errored(_) => Self::Errored,
            AgentActivity::Done(Some(AgentTurnEnding::Aborted)) => Self::Stopped,
            AgentActivity::Done(_) => Self::Done,
        }
    }

    pub(crate) const fn from_item(state: AppItemState) -> Self {
        match state {
            AppItemState::NeedsYou => Self::Waiting,
            AppItemState::Working => Self::Working,
            AppItemState::Done => Self::Done,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Errored => "errored",
            Self::Done => "done",
            Self::Stopped => "stopped",
            Self::Closed => "closed",
        }
    }

    const fn icon(self) -> Option<icondata::Icon> {
        match self {
            Self::Working => Some(icondata::LuPlay),
            Self::Done => Some(icondata::LuCheck),
            Self::Waiting | Self::Errored | Self::Stopped | Self::Closed => None,
        }
    }
}

/// The pill, such as `▶ 1h 09m` while working or `✓ 4m ago` once done.
#[component]
pub(crate) fn ActivitySince(
    tone: ActivitySinceTone,
    #[prop(into)] text: Signal<String>,
) -> impl IntoView {
    view! {
        <span class="activity-since" data-tone=tone.name()>
            {tone
                .icon()
                .map(|icon| {
                    view! {
                        <span class="activity-since-icon" aria-hidden="true">
                            <LucideIcon icon size=11 />
                        </span>
                    }
                })}
            {move || text.get()}
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_or_closed_agent_shows_no_done_tone() {
        let aborted = AgentActivity::Done(Some(AgentTurnEnding::Aborted));
        assert_eq!(
            ActivitySinceTone::from_agent(&aborted, false),
            ActivitySinceTone::Stopped
        );
        assert_eq!(
            ActivitySinceTone::from_agent(&AgentActivity::Done(None), true),
            ActivitySinceTone::Closed
        );
        assert_eq!(
            ActivitySinceTone::from_agent(&AgentActivity::Done(None), false),
            ActivitySinceTone::Done
        );
    }
}
