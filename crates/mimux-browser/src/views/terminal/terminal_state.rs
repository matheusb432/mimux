use std::{collections::HashMap, rc::Rc, time::Duration};

use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::{
    DeviceTime, Locale, project_checkout_missing_message, terminal_rejection_message,
};
use mimux_models::{
    HostSession, PROFILE_TERMINAL_TABS_MAX, ProfileId, ProfileTerminalTabs, ProjectName,
    RecentFiles, RemoteHost, RemoteHostTime, RemoteHostUnavailable,
    terminal::{AttachedTerminal, SessionCompanion},
};
use mimux_transport::{
    Millis,
    client::{ConnFailure, ConnState},
    held_input::HeldInputNotice,
    limits::{RECONNECT_ATTEMPTS_MAX, ReconnectAttempt},
};
use mimux_wire::terminal::{
    TerminalDimensions, TerminalRecentFilesUpdate, TerminalRejection, input::TerminalModifier,
};
use thiserror::Error;

use super::{
    terminal_grid::{TERMINAL_GRID_STORAGE_KEY, TerminalGrid},
    terminal_model::{
        terminal_path::TerminalScreenRow,
        terminal_selection::{
            TerminalGridLayout, TerminalSelectionEndpoints, TerminalSelectionRange,
        },
    },
    terminal_settings::terminal_settings_model::TerminalFontSize,
};
use crate::shared::{browser_storage::local_storage, streaming::SessionReach};

pub(in crate::views::terminal) const MAX_OPEN_TERMINALS: usize = PROFILE_TERMINAL_TABS_MAX;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::terminal) struct SessionGeneration(u64);

type TerminalSendFunction = Rc<dyn Fn(&[u8])>;
pub(in crate::views::terminal) type TerminalWheelGesture = Rc<dyn Fn(i32)>;
type BeginTerminalWheelGesture = Rc<dyn Fn() -> TerminalWheelGesture>;

/// Browser-local operations published atomically for one mounted renderer.
pub(in crate::views::terminal) struct MountedTerminalCapabilities {
    pub send: TerminalSendFunction,
    /// Asks the stream to show one of its session's terminals.
    pub show: Rc<dyn Fn(AttachedTerminal)>,
    pub focus: Rc<dyn Fn()>,
    pub blur: Rc<dyn Fn()>,
    pub paste: Rc<dyn Fn(&str)>,
    pub begin_wheel_gesture: BeginTerminalWheelGesture,
    pub grid_layout: Rc<dyn Fn() -> Option<TerminalGridLayout>>,
    pub screen_row: Rc<dyn Fn(u32) -> Option<TerminalScreenRow>>,
    pub select: Rc<dyn Fn(TerminalSelectionEndpoints)>,
    pub selection_range: Rc<dyn Fn() -> Option<TerminalSelectionRange>>,
    pub selection_text: Rc<dyn Fn() -> String>,
    pub clear_selection: Rc<dyn Fn()>,
    pub resume: Rc<dyn Fn()>,
    pub refit: Rc<dyn Fn()>,
    pub retry: Rc<dyn Fn()>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalFailure {
    /// The stream ended and, with no automatic reconnect, was not tried again.
    ConnectionLost,
    /// Every automatic reconnect attempt failed.
    RetryExhausted,
    /// Every attempt failed, and the box answers requests while no stream to it ever opened.
    TerminalsUnreachable,
    /// The browser lacks the transport terminal streams need.
    WebTransportMissing,
    /// The terminal's output ended, as when its session ends or its client detaches, and its tab
    /// stays.
    TerminalClosed,
    Rejected(TerminalRejection),
    /// The server did not create the tab's missing project session, for a reason other than its
    /// host not answering, which reads as the host's refusal.
    CreationFailed(TerminalCreationFailure),
}

/// Why the server did not create a tab's missing project session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalCreationFailure {
    /// `host`, the box that would run the session, has no checkout of `project`.
    CheckoutMissing {
        project: ProjectName,
        host: RemoteHost,
    },
    /// A reason the app does not word.
    Unexplained,
}

/// How loudly a failure shows: a host that does not answer is a fault the user may fix or wait
/// out, while a connection that gave up or a session the host could not open failed for real.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalFailureTone {
    Warning,
    Danger,
}

impl TerminalFailureTone {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Danger => "danger",
        }
    }
}

impl TerminalFailure {
    /// The failure a tab shows for a connection that failed for `failure`, where `reach` says
    /// whether the page's streams get to the box at all.
    #[must_use]
    pub const fn from_connection_failure(failure: ConnFailure, reach: SessionReach) -> Self {
        match (failure, reach) {
            (_, SessionReach::Unsupported) => Self::WebTransportMissing,
            (ConnFailure::AttemptsSpent, SessionReach::Blocked) => Self::TerminalsUnreachable,
            (ConnFailure::AttemptsSpent, SessionReach::Unanswered | SessionReach::Opened) => {
                Self::RetryExhausted
            }
            (ConnFailure::Final, _) => Self::ConnectionLost,
        }
    }

    /// The connection failure the tab reads as: only spent tries let the connection open again
    /// by itself.
    #[must_use]
    const fn connection_failure(&self) -> ConnFailure {
        match self {
            Self::RetryExhausted | Self::TerminalsUnreachable => ConnFailure::AttemptsSpent,
            Self::ConnectionLost
            | Self::WebTransportMissing
            | Self::TerminalClosed
            | Self::Rejected(_)
            | Self::CreationFailed(_) => ConnFailure::Final,
        }
    }

    #[must_use]
    pub const fn tone(&self) -> TerminalFailureTone {
        match self {
            Self::Rejected(TerminalRejection::HostUnavailable(_)) => TerminalFailureTone::Warning,
            Self::ConnectionLost
            | Self::RetryExhausted
            | Self::TerminalsUnreachable
            | Self::WebTransportMissing
            | Self::TerminalClosed
            | Self::CreationFailed(_)
            | Self::Rejected(
                TerminalRejection::SessionNotFound { .. }
                | TerminalRejection::SessionInspectionFailed
                | TerminalRejection::OpenFailed,
            ) => TerminalFailureTone::Danger,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalStatusKind {
    Connecting,
    Connected,
    Reconnecting,
    Paused,
    HostUnavailable,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalStatus {
    Connecting,
    Connected,
    Reconnecting {
        attempt: ReconnectAttempt,
    },
    /// Detached while out of view; showing the session reattaches it.
    Paused,
    /// Refused because the session's host does not answer.
    HostUnavailable,
    Failed,
}

impl TerminalStatus {
    #[must_use]
    pub const fn kind(self) -> TerminalStatusKind {
        match self {
            Self::Connecting => TerminalStatusKind::Connecting,
            Self::Connected => TerminalStatusKind::Connected,
            Self::Reconnecting { .. } => TerminalStatusKind::Reconnecting,
            Self::Paused => TerminalStatusKind::Paused,
            Self::HostUnavailable => TerminalStatusKind::HostUnavailable,
            Self::Failed => TerminalStatusKind::Failed,
        }
    }
}

#[must_use]
pub(in crate::views::terminal) fn terminal_status_label(
    locale: Locale,
    status: TerminalStatus,
) -> String {
    match status {
        TerminalStatus::Connecting => td_string!(locale, terminal_status.connecting).to_owned(),
        TerminalStatus::Connected => td_string!(locale, terminal_status.connected).to_owned(),
        TerminalStatus::Reconnecting { attempt } => td_string!(
            locale,
            terminal_status.reconnecting,
            attempt = attempt.number(),
            attempts_max = RECONNECT_ATTEMPTS_MAX
        ),
        TerminalStatus::Paused => td_string!(locale, terminal_status.ready).to_owned(),
        TerminalStatus::HostUnavailable => {
            td_string!(locale, terminal_status.host_unavailable).to_owned()
        }
        TerminalStatus::Failed => td_string!(locale, terminal_status.failed).to_owned(),
    }
}

/// Presents `failure` in `locale`: a lost connection names `gateway`, the box the app talks
/// through, and the times a rejection names are as `device_time` shows them.
#[must_use]
pub(in crate::views::terminal) fn terminal_failure_message(
    locale: Locale,
    failure: &TerminalFailure,
    gateway: &str,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    match failure {
        TerminalFailure::ConnectionLost => {
            td_string!(locale, terminal_errors.connection_lost, gateway = gateway)
        }
        TerminalFailure::TerminalClosed => {
            td_string!(locale, terminal_errors.terminal_closed).to_owned()
        }
        TerminalFailure::RetryExhausted => td_string!(
            locale,
            terminal_errors.retry_exhausted,
            gateway = gateway,
            attempts_max = RECONNECT_ATTEMPTS_MAX
        ),
        TerminalFailure::TerminalsUnreachable => td_string!(
            locale,
            terminal_errors.terminals_unreachable,
            gateway = gateway
        ),
        TerminalFailure::WebTransportMissing => {
            td_string!(locale, terminal_errors.webtransport_missing).to_owned()
        }
        TerminalFailure::Rejected(error) => terminal_rejection_message(locale, error, device_time),
        TerminalFailure::CreationFailed(TerminalCreationFailure::CheckoutMissing {
            project,
            host,
        }) => project_checkout_missing_message(locale, project.as_ref(), host.as_ref()),
        TerminalFailure::CreationFailed(TerminalCreationFailure::Unexplained) => {
            td_string!(locale, terminal_errors.create_session_failed).to_owned()
        }
    }
}

/// Tells why input typed while the terminal could not take it stopped being kept.
#[must_use]
pub(in crate::views::terminal) fn held_input_notice_message(
    locale: Locale,
    notice: HeldInputNotice,
) -> String {
    match notice {
        HeldInputNotice::Paused => td_string!(locale, terminal_status.input_paused),
        HeldInputNotice::Dropped => td_string!(locale, terminal_status.input_dropped),
    }
    .to_owned()
}

/// How a creation of a tab's missing project session settled.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalCreationOutcome {
    /// The session was created or already runs, so the tab attaches.
    Attach,
    Failed(TerminalFailure),
}

/// Whether the app may create a tab's project session that its stream finds missing, which it
/// does once for each attachment, retry, or showing of the tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TerminalSessionCreation {
    Allowed,
    Creating,
    /// The session was created since the tab last attached or the user last asked, so a stream
    /// that still finds it missing shows that instead of creating it again.
    Spent,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalSession {
    pub name: HostSession,
    pub profile_id: Option<ProfileId>,
    pub generation: SessionGeneration,
    pub connection: ConnState,
    pub failure: Option<TerminalFailure>,
    pub recent_files: RecentFiles,
    /// The terminal the session's stream shows; each new stream starts on the session's own.
    pub attached: AttachedTerminal,
    creation: TerminalSessionCreation,
}

impl TerminalSession {
    #[must_use]
    pub fn status(&self) -> TerminalStatus {
        match self.connection {
            ConnState::New | ConnState::Connecting => TerminalStatus::Connecting,
            ConnState::Connected => TerminalStatus::Connected,
            ConnState::Reconnecting { attempt } => TerminalStatus::Reconnecting { attempt },
            ConnState::Paused => TerminalStatus::Paused,
            ConnState::Failed(_) => match self.failure().map(TerminalFailure::tone) {
                Some(TerminalFailureTone::Warning) => TerminalStatus::HostUnavailable,
                Some(TerminalFailureTone::Danger) | None => TerminalStatus::Failed,
            },
        }
    }

    #[must_use]
    pub fn is_interactive(&self) -> bool {
        self.connection == ConnState::Connected
    }

    #[must_use]
    pub fn failure(&self) -> Option<&TerminalFailure> {
        self.failure.as_ref()
    }

    /// Whether the tab's stream found its session missing and the app may create it now.
    #[must_use]
    pub fn awaits_creation(&self) -> bool {
        self.creation == TerminalSessionCreation::Allowed
            && matches!(
                self.failure(),
                Some(TerminalFailure::Rejected(
                    TerminalRejection::SessionNotFound { .. }
                ))
            )
    }

    /// Why and since when the session's host is away, when that refused its terminal.
    #[must_use]
    pub fn away_refusal(&self) -> Option<&RemoteHostUnavailable> {
        match self.failure() {
            Some(TerminalFailure::Rejected(TerminalRejection::HostUnavailable(unavailable)))
                if unavailable.cause().is_away() =>
            {
                Some(unavailable)
            }
            _ => None,
        }
    }
}

/// The user's last input to a terminal: keys, touches, or pastes, on the page's monotonic clock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalInputMoment {
    session: HostSession,
    at_ms: Millis,
}

impl TerminalInputMoment {
    /// How long before `now_ms` the user gave `session` this input, when it went to `session`.
    #[must_use]
    pub fn since(&self, session: &HostSession, now_ms: Millis) -> Option<Duration> {
        (&self.session == session).then(|| Duration::from_millis(now_ms.saturating_sub(self.at_ms)))
    }
}

/// The workspace's last terminal input, which keeps a terminal the user works in shown when its
/// host goes away.
#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalLastInput(StoredValue<Option<TerminalInputMoment>>);

impl TerminalLastInput {
    pub fn provide() -> Self {
        let last_input = Self(StoredValue::new(None));
        provide_context(last_input);
        last_input
    }

    pub fn record(self, session: HostSession, at_ms: Millis) {
        self.0
            .set_value(Some(TerminalInputMoment { session, at_ms }));
    }

    #[must_use]
    pub fn since(self, session: &HostSession, now_ms: Millis) -> Option<Duration> {
        self.0
            .with_value(|moment| moment.as_ref()?.since(session, now_ms))
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub(crate) enum OpenTerminalError {
    #[error("the terminal limit of {maximum} is reached")]
    LimitReached { maximum: usize },
}

#[must_use]
pub(crate) fn terminal_open_error_message(locale: Locale, error: OpenTerminalError) -> String {
    let OpenTerminalError::LimitReached { maximum } = error;
    td_string!(locale, terminal.limit_reached, maximum = maximum)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalSessions {
    sessions: Vec<TerminalSession>,
    next_generation: u64,
}

impl TerminalSessions {
    #[cfg(test)]
    pub fn open(&mut self, name: HostSession) -> Result<(), OpenTerminalError> {
        self.open_with_profile(name, None)
    }

    pub fn open_with_profile(
        &mut self,
        name: HostSession,
        profile_id: Option<ProfileId>,
    ) -> Result<(), OpenTerminalError> {
        self.can_open(&name)?;
        if let Some(session) = self.find_mut(&name) {
            session.profile_id = profile_id.or(session.profile_id);
            return Ok(());
        }

        self.next_generation = self.next_generation.saturating_add(1);
        let generation = SessionGeneration(self.next_generation);
        self.sessions.push(TerminalSession {
            name,
            profile_id,
            generation,
            connection: ConnState::New,
            failure: None,
            recent_files: RecentFiles::default(),
            attached: AttachedTerminal::Session,
            creation: TerminalSessionCreation::Allowed,
        });
        Ok(())
    }

    fn can_open(&self, name: &HostSession) -> Result<(), OpenTerminalError> {
        if self.find(name).is_none() && self.sessions.len() >= MAX_OPEN_TERMINALS {
            return Err(OpenTerminalError::LimitReached {
                maximum: MAX_OPEN_TERMINALS,
            });
        }
        Ok(())
    }

    #[must_use]
    pub fn sessions(&self) -> &[TerminalSession] {
        &self.sessions
    }

    #[must_use]
    pub fn names(&self) -> Vec<HostSession> {
        self.sessions
            .iter()
            .map(|session| session.name.clone())
            .collect()
    }

    #[must_use]
    pub fn find(&self, name: &HostSession) -> Option<&TerminalSession> {
        self.sessions.iter().find(|session| &session.name == name)
    }

    fn find_mut(&mut self, name: &HostSession) -> Option<&mut TerminalSession> {
        self.sessions
            .iter_mut()
            .find(|session| &session.name == name)
    }

    pub fn reconcile_profile_tabs(
        &mut self,
        previous_profile_id: Option<ProfileId>,
        tabs: &ProfileTerminalTabs,
    ) {
        let profile_id = tabs.profile_id();
        let target_names = tabs.sessions().cloned().collect::<Vec<_>>();
        self.retain_workspace_sessions(previous_profile_id, profile_id, &target_names);
        self.assign_workspace_profile(profile_id, &target_names);
        self.make_room_for_workspace(&target_names);

        for name in target_names {
            let result = self.open_with_profile(name, Some(profile_id));
            debug_assert!(
                result.is_ok(),
                "validated profile tabs must fit terminal capacity"
            );
        }
    }

    pub fn reconcile_without_profile(&mut self, previous_profile_id: Option<ProfileId>) {
        if previous_profile_id.is_some() {
            self.sessions.clear();
        }
    }

    fn retain_workspace_sessions(
        &mut self,
        previous_profile_id: Option<ProfileId>,
        profile_id: ProfileId,
        target_names: &[HostSession],
    ) {
        let switching_profiles = previous_profile_id.is_some_and(|previous| previous != profile_id);
        if switching_profiles {
            self.sessions
                .retain(|session| target_names.contains(&session.name));
            return;
        }
        if previous_profile_id == Some(profile_id) {
            retain_same_profile_sessions(&mut self.sessions, profile_id, target_names);
        }
    }

    fn assign_workspace_profile(&mut self, profile_id: ProfileId, target_names: &[HostSession]) {
        self.sessions
            .iter_mut()
            .filter(|session| target_names.contains(&session.name))
            .for_each(|session| session.profile_id = Some(profile_id));
    }

    fn make_room_for_workspace(&mut self, target_names: &[HostSession]) {
        let missing_count = target_names
            .iter()
            .filter(|name| self.find(name).is_none())
            .count();
        let overflow = self
            .sessions
            .len()
            .saturating_add(missing_count)
            .saturating_sub(MAX_OPEN_TERMINALS);
        for _ in 0..overflow {
            remove_last_unrepresented_session(&mut self.sessions, target_names);
        }
    }

    pub fn close_sessions(&mut self, names: &[HostSession]) -> Option<HostSession> {
        let closing_index = self
            .sessions
            .iter()
            .position(|session| names.contains(&session.name))?;
        self.sessions
            .retain(|session| !names.contains(&session.name));
        self.sessions
            .get(closing_index)
            .or_else(|| {
                closing_index
                    .checked_sub(1)
                    .and_then(|index| self.sessions.get(index))
            })
            .map(|session| session.name.clone())
    }

    pub fn set_connection(
        &mut self,
        name: &HostSession,
        generation: SessionGeneration,
        connection: ConnState,
    ) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        session.connection = connection;
        if !matches!(connection, ConnState::Failed(_)) {
            session.failure = None;
        }
        if connection == ConnState::Connected && session.creation == TerminalSessionCreation::Spent
        {
            session.creation = TerminalSessionCreation::Allowed;
        }
        // The next stream starts on the session's own terminal.
        if connection != ConnState::Connected {
            session.attached = AttachedTerminal::Session;
        }
        true
    }

    pub fn set_attached(
        &mut self,
        name: &HostSession,
        generation: SessionGeneration,
        attached: AttachedTerminal,
    ) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        session.attached = attached;
        true
    }

    /// The companion of the session that the session's stream shows in its place, if any.
    #[must_use]
    pub fn shown_companion(&self, name: &HostSession) -> Option<SessionCompanion> {
        self.find(name)
            .and_then(|session| session.attached.companion())
    }

    pub fn set_failure(
        &mut self,
        name: &HostSession,
        generation: SessionGeneration,
        failure: TerminalFailure,
    ) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        let missing = matches!(
            failure,
            TerminalFailure::Rejected(TerminalRejection::SessionNotFound { .. })
        );
        if !missing && session.creation == TerminalSessionCreation::Spent {
            session.creation = TerminalSessionCreation::Allowed;
        }
        session.connection = ConnState::Failed(failure.connection_failure());
        session.failure = Some(failure);
        true
    }

    /// Starts creating the session the tab's stream found missing; the tab reads as connecting
    /// until [`Self::finish_creation`]. False unless the tab awaits creation.
    pub fn begin_creation(&mut self, name: &HostSession, generation: SessionGeneration) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        if !session.awaits_creation() {
            return false;
        }
        session.creation = TerminalSessionCreation::Creating;
        session.connection = ConnState::Connecting;
        session.failure = None;
        true
    }

    /// Settles a creation that [`Self::begin_creation`] started: a created session waits for the
    /// tab's stream to attach, and a failure shows on the tab, which may create the session again.
    pub fn finish_creation(
        &mut self,
        name: &HostSession,
        generation: SessionGeneration,
        outcome: TerminalCreationOutcome,
    ) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        if session.creation != TerminalSessionCreation::Creating {
            return false;
        }
        match outcome {
            TerminalCreationOutcome::Attach if session.is_interactive() => {
                session.creation = TerminalSessionCreation::Allowed;
            }
            TerminalCreationOutcome::Attach => session.creation = TerminalSessionCreation::Spent,
            TerminalCreationOutcome::Failed(failure) => {
                session.creation = TerminalSessionCreation::Allowed;
                if !session.is_interactive() {
                    session.connection = ConnState::Failed(failure.connection_failure());
                    session.failure = Some(failure);
                }
            }
        }
        true
    }

    /// Lets the tab create its missing session again, as the user asks by retrying or showing it.
    pub fn allow_creation(&mut self, name: &HostSession) -> bool {
        match self.find_mut(name) {
            Some(session) if session.creation == TerminalSessionCreation::Spent => {
                session.creation = TerminalSessionCreation::Allowed;
                true
            }
            _ => false,
        }
    }

    pub fn update_recent_files(
        &mut self,
        name: &HostSession,
        generation: SessionGeneration,
        update: TerminalRecentFilesUpdate,
    ) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        update.apply(&mut session.recent_files);
        true
    }

    fn find_matching_mut(
        &mut self,
        name: &HostSession,
        generation: SessionGeneration,
    ) -> Option<&mut TerminalSession> {
        self.sessions
            .iter_mut()
            .find(|session| &session.name == name && session.generation == generation)
    }
}

fn retain_same_profile_sessions(
    sessions: &mut Vec<TerminalSession>,
    profile_id: ProfileId,
    target_names: &[HostSession],
) {
    sessions.retain(|session| {
        session.profile_id != Some(profile_id) || target_names.contains(&session.name)
    });
}

fn remove_last_unrepresented_session(
    sessions: &mut Vec<TerminalSession>,
    target_names: &[HostSession],
) {
    let removable = sessions
        .iter()
        .rposition(|session| !target_names.contains(&session.name));
    if let Some(removable) = removable {
        sessions.remove(removable);
    }
}

/// Application-lifetime session registry, interaction state, and active capability router.
#[derive(Clone, Copy)]
pub(crate) struct TerminalSessionsContext {
    pub(in crate::views::terminal) sessions: RwSignal<TerminalSessions>,
    pub(in crate::views::terminal) active_terminal: RwSignal<Option<HostSession>>,
    pub(in crate::views::terminal) armed_modifier: RwSignal<Option<TerminalModifier>>,
    pub(in crate::views::terminal) input_focused: RwSignal<bool>,
    /// Notified when the active renderer's selection, scroll position, or dimensions change.
    pub(in crate::views::terminal) selection_layout_changed: Trigger,
    terminal_grid: RwSignal<Option<TerminalGrid>>,
    active_generation: RwSignal<Option<SessionGeneration>>,
    mounted_capabilities:
        RwSignal<HashMap<SessionGeneration, MountedTerminalCapabilities>, LocalStorage>,
    /// Lets readers such as keybar keys skip session updates that leave the answer unchanged.
    active_interactive: Memo<bool>,
    /// Lets readers of the open tabs' names skip session updates that leave them unchanged.
    open_names: Memo<Vec<HostSession>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TerminalOpenActivation {
    Activated,
    NotOpen,
}

fn use_generation_capabilities(
    mounted: &HashMap<SessionGeneration, MountedTerminalCapabilities>,
    generation: SessionGeneration,
    use_capabilities: impl FnOnce(&MountedTerminalCapabilities),
) {
    if let Some(capabilities) = mounted.get(&generation) {
        use_capabilities(capabilities);
    }
}

fn retry_generation(
    mounted: &HashMap<SessionGeneration, MountedTerminalCapabilities>,
    generation: SessionGeneration,
) {
    if let Some(capabilities) = mounted.get(&generation) {
        (capabilities.retry)();
    }
}

impl TerminalSessionsContext {
    pub(crate) fn can_activate_terminal(
        self,
        name: &HostSession,
    ) -> Option<Result<(), OpenTerminalError>> {
        self.sessions
            .try_with_untracked(|sessions| sessions.can_open(name))
    }

    /// Shows `name` when it is open, which lets it create its missing session again.
    pub(crate) fn activate_open_terminal(self, name: HostSession) -> TerminalOpenActivation {
        let activation = self.open_activation(&name);
        if activation == TerminalOpenActivation::Activated {
            self.sessions
                .maybe_update(|sessions| sessions.allow_creation(&name));
            self.active_terminal.set(Some(name));
        }
        activation
    }

    /// What [`Self::activate_open_terminal`] would do for `name`, without doing it.
    pub(crate) fn open_activation(self, name: &HostSession) -> TerminalOpenActivation {
        self.sessions
            .try_with_untracked(|sessions| match sessions.find(name) {
                Some(_) => TerminalOpenActivation::Activated,
                None => TerminalOpenActivation::NotOpen,
            })
            .unwrap_or(TerminalOpenActivation::NotOpen)
    }

    pub(crate) fn try_activate_profile_terminal(
        self,
        name: HostSession,
        profile_id: Option<ProfileId>,
    ) -> Option<Result<(), OpenTerminalError>> {
        let active_terminal = name.clone();
        let result = self
            .sessions
            .try_update(|sessions| sessions.open_with_profile(name, profile_id));
        if matches!(result, Some(Ok(()))) {
            self.active_terminal.set(Some(active_terminal));
        }
        result
    }

    pub(in crate::views::terminal) fn publish_terminal_grid(self, grid: TerminalGrid) {
        if self.terminal_grid.get_untracked() != Some(grid) {
            self.terminal_grid.set(Some(grid));
        }
    }

    pub(in crate::views::terminal) fn terminal_grid_dimensions_untracked(
        self,
        font_size: TerminalFontSize,
    ) -> Option<TerminalDimensions> {
        self.terminal_grid
            .get_untracked()
            .filter(|grid| grid.font_size == font_size)
            .map(|grid| grid.dimensions)
    }

    pub(in crate::views::terminal) fn is_generation_active(
        self,
        generation: SessionGeneration,
    ) -> bool {
        self.active_generation.get() == Some(generation)
    }

    pub(in crate::views::terminal) fn is_generation_active_untracked(
        self,
        generation: SessionGeneration,
    ) -> bool {
        self.active_generation.get_untracked() == Some(generation)
    }

    pub(in crate::views::terminal) fn register_mounted_capabilities(
        self,
        generation: SessionGeneration,
        capabilities: MountedTerminalCapabilities,
    ) {
        self.mounted_capabilities.update(|mounted| {
            mounted.insert(generation, capabilities);
        });
        self.restore_keyboard_focus_for(generation);
    }

    pub(in crate::views::terminal) fn unregister_mounted_capabilities(
        self,
        generation: SessionGeneration,
    ) {
        self.deactivate(generation);
        self.mounted_capabilities.update(|mounted| {
            mounted.remove(&generation);
        });
    }

    pub(in crate::views::terminal) fn activate(self, generation: SessionGeneration) {
        if self.is_generation_active_untracked(generation) {
            return;
        }
        self.release_keyboard_focus();
        self.active_generation.set(Some(generation));
        self.armed_modifier.set(None);
        self.input_focused.set(false);
    }

    pub(in crate::views::terminal) fn deactivate(self, generation: SessionGeneration) {
        if !self.is_generation_active_untracked(generation) {
            return;
        }
        self.release_keyboard_focus();
        self.active_generation.set(None);
        self.armed_modifier.set(None);
        self.input_focused.set(false);
    }

    pub(in crate::views::terminal) fn set_input_focused_for(
        self,
        generation: SessionGeneration,
        focused: bool,
    ) {
        if self.is_generation_active_untracked(generation) {
            self.input_focused.set(focused);
        }
    }

    pub(in crate::views::terminal) fn has_active_capabilities(self) -> bool {
        let active_generation = self.active_generation.get();
        self.mounted_capabilities.with(|mounted| {
            active_generation.is_some_and(|generation| mounted.contains_key(&generation))
        })
    }

    pub(in crate::views::terminal) fn active_terminal_is_interactive(self) -> bool {
        self.active_interactive.get()
    }

    pub(in crate::views::terminal) fn open_names(self) -> Memo<Vec<HostSession>> {
        self.open_names
    }

    pub(in crate::views::terminal) fn active_terminal_is_interactive_untracked(self) -> bool {
        self.active_terminal.with_untracked(|active| {
            self.sessions
                .with_untracked(|sessions| session_is_interactive(sessions, active.as_ref()))
        })
    }

    pub(in crate::views::terminal) fn active_recent_files(self) -> RecentFiles {
        let active_terminal = self.active_terminal.get();
        self.sessions.with(|sessions| {
            active_terminal
                .as_ref()
                .and_then(|name| sessions.find(name))
                .map_or_else(RecentFiles::default, |session| session.recent_files.clone())
        })
    }

    pub(in crate::views::terminal) fn map_active_capabilities_untracked<T>(
        self,
        map_capabilities: impl FnOnce(&MountedTerminalCapabilities) -> T,
    ) -> Option<T> {
        let active_generation = self.active_generation.get_untracked();
        self.mounted_capabilities.with_untracked(|mounted| {
            active_generation
                .and_then(|generation| mounted.get(&generation))
                .map(map_capabilities)
        })
    }

    pub(in crate::views::terminal) fn has_active_capabilities_untracked(self) -> bool {
        self.map_active_capabilities_untracked(|_| ()).is_some()
    }

    pub(in crate::views::terminal) fn with_active_capabilities_untracked(
        self,
        use_capabilities: impl FnOnce(&MountedTerminalCapabilities),
    ) {
        let Some(active_generation) = self.active_generation.get_untracked() else {
            return;
        };
        self.mounted_capabilities.with_untracked(|mounted| {
            use_generation_capabilities(mounted, active_generation, use_capabilities);
        });
    }

    pub(in crate::views::terminal) fn try_with_active_capabilities_untracked(
        self,
        use_capabilities: impl FnOnce(&MountedTerminalCapabilities),
    ) -> bool {
        let mut used = false;
        self.with_active_capabilities_untracked(|capabilities| {
            use_capabilities(capabilities);
            used = true;
        });
        used
    }

    pub(in crate::views::terminal) fn refit_and_restore_keyboard_focus(
        self,
        generation: SessionGeneration,
    ) {
        if !self.is_generation_active_untracked(generation) {
            return;
        }
        self.with_active_capabilities_untracked(|capabilities| (capabilities.resume)());
        self.with_active_capabilities_untracked(|capabilities| (capabilities.refit)());
        self.restore_keyboard_focus();
    }

    pub(in crate::views::terminal) fn restore_keyboard_focus(self) {
        self.with_active_capabilities_untracked(|capabilities| (capabilities.focus)());
    }

    pub(in crate::views::terminal) fn blur_active_terminal(self) {
        self.release_keyboard_focus();
    }

    pub(crate) fn retry_terminal(self, name: &HostSession) {
        let generation = self
            .sessions
            .with_untracked(|sessions| sessions.find(name).map(|session| session.generation));
        let Some(generation) = generation else {
            return;
        };
        self.mounted_capabilities.with_untracked(|mounted| {
            retry_generation(mounted, generation);
        });
    }

    fn restore_keyboard_focus_for(self, generation: SessionGeneration) {
        if self.is_generation_active_untracked(generation) {
            self.restore_keyboard_focus();
        }
    }

    fn release_keyboard_focus(self) {
        self.with_active_capabilities_untracked(|capabilities| (capabilities.blur)());
        self.input_focused.set(false);
    }
}

pub(crate) fn provide_terminal_state() {
    let context = terminal_sessions_context();
    if let Some(grid) =
        local_storage().and_then(|storage| TERMINAL_GRID_STORAGE_KEY.read(&storage).ok().flatten())
    {
        context.terminal_grid.set(Some(grid));
    }
    Effect::new(move |_| {
        if let Some(grid) = context.terminal_grid.get()
            && let Some(storage) = local_storage()
        {
            let _ = TERMINAL_GRID_STORAGE_KEY.write(&storage, &grid);
        }
    });
    provide_context(context);
}

fn session_is_interactive(sessions: &TerminalSessions, name: Option<&HostSession>) -> bool {
    name.and_then(|name| sessions.find(name))
        .is_some_and(TerminalSession::is_interactive)
}

fn terminal_sessions_context() -> TerminalSessionsContext {
    let sessions = RwSignal::new(TerminalSessions::default());
    let active_terminal = RwSignal::new(None::<HostSession>);
    TerminalSessionsContext {
        sessions,
        active_terminal,
        armed_modifier: RwSignal::new(None),
        input_focused: RwSignal::new(false),
        selection_layout_changed: Trigger::new(),
        terminal_grid: RwSignal::new(None),
        active_generation: RwSignal::new(None),
        mounted_capabilities: RwSignal::new_local(HashMap::new()),
        active_interactive: Memo::new(move |_| {
            active_terminal.with(|active| {
                sessions.with(|sessions| session_is_interactive(sessions, active.as_ref()))
            })
        }),
        open_names: Memo::new(move |_| sessions.with(TerminalSessions::names)),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::RefCell,
        rc::Rc,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use mimux_transport::client::ConnState;

    use super::*;
    fn name(value: &str) -> HostSession {
        HostSession::local(mimux_models::SessionName::try_new(value.to_owned()).unwrap())
    }

    fn target(value: &str) -> HostSession {
        name(value)
    }

    fn names(values: &[&str]) -> Vec<HostSession> {
        values.iter().map(|value| name(value)).collect()
    }

    #[test]
    fn a_host_that_does_not_answer_warns_while_real_failures_stay_dangerous() {
        let refused = |cause| {
            TerminalFailure::Rejected(TerminalRejection::HostUnavailable(
                RemoteHostUnavailable::new(
                    mimux_models::RemoteHost::try_new("tower".to_owned()).unwrap(),
                    "timed out".to_owned(),
                    cause,
                    mimux_models::RemoteHostConnection::default(),
                ),
            ))
        };
        for cause in [
            mimux_models::RemoteHostUnavailableCause::NotAnswering,
            mimux_models::RemoteHostUnavailableCause::NetworkUnreachable,
            mimux_models::RemoteHostUnavailableCause::MimuxNotAnswering,
            mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
        ] {
            assert_eq!(
                refused(cause).tone(),
                TerminalFailureTone::Warning,
                "{cause:?}"
            );
        }
        for failure in [
            TerminalFailure::RetryExhausted,
            TerminalFailure::Rejected(TerminalRejection::OpenFailed),
            TerminalFailure::Rejected(TerminalRejection::SessionInspectionFailed),
            TerminalFailure::CreationFailed(TerminalCreationFailure::Unexplained),
        ] {
            assert_eq!(failure.tone(), TerminalFailureTone::Danger, "{failure:?}");
        }

        let mut sessions = TerminalSessions::default();
        sessions.open(name("work")).unwrap();
        let generation = sessions.find(&name("work")).unwrap().generation;
        sessions.set_failure(
            &name("work"),
            generation,
            refused(mimux_models::RemoteHostUnavailableCause::NetworkUnreachable),
        );
        assert_eq!(
            sessions.find(&name("work")).unwrap().status(),
            TerminalStatus::HostUnavailable
        );
        sessions.set_failure(&name("work"), generation, TerminalFailure::RetryExhausted);
        assert_eq!(
            sessions.find(&name("work")).unwrap().status(),
            TerminalStatus::Failed
        );
    }

    #[test]
    fn input_is_recent_only_for_the_terminal_that_took_it() {
        let moment = TerminalInputMoment {
            session: name("work"),
            at_ms: 5_000,
        };
        assert_eq!(
            moment.since(&name("work"), 65_000),
            Some(Duration::from_mins(1))
        );
        assert_eq!(moment.since(&name("logs"), 65_000), None);
        assert_eq!(
            moment.since(&name("work"), 4_000),
            Some(Duration::ZERO),
            "a clock read before the input counts it as just now"
        );
    }

    fn project_tabs(
        project_id: &str,
        session_names: &[&str],
    ) -> Vec<mimux_models::ProfileTerminalTab> {
        let project_id = mimux_models::ProjectId::try_new(project_id.to_owned()).unwrap();
        session_names
            .iter()
            .map(|session_name| {
                mimux_models::ProfileTerminalTab::new(project_id.clone(), name(session_name))
            })
            .collect()
    }

    fn profile_tabs(profile_id: i64, projects: &[(&str, &[&str])]) -> ProfileTerminalTabs {
        let tabs = projects
            .iter()
            .flat_map(|(project_id, session_names)| project_tabs(project_id, session_names))
            .collect();
        ProfileTerminalTabs::try_new(ProfileId::try_new(profile_id).unwrap(), tabs).unwrap()
    }

    type CapabilityEvents = Rc<RefCell<Vec<&'static str>>>;

    fn recorded_action(events: &CapabilityEvents, event: &'static str) -> Rc<dyn Fn()> {
        let events = Rc::clone(events);
        Rc::new(move || events.borrow_mut().push(event))
    }

    fn inert_action() -> Rc<dyn Fn()> {
        Rc::new(|| {})
    }

    fn inert_wheel_gesture() -> TerminalWheelGesture {
        Rc::new(|_: i32| {})
    }

    fn capabilities(
        events: &CapabilityEvents,
        focus_event: &'static str,
        blur_event: &'static str,
        refit_event: &'static str,
    ) -> MountedTerminalCapabilities {
        MountedTerminalCapabilities {
            send: Rc::new(|_: &[u8]| {}),
            show: Rc::new(|_| {}),
            focus: recorded_action(events, focus_event),
            blur: recorded_action(events, blur_event),
            paste: Rc::new(|_: &str| {}),
            begin_wheel_gesture: Rc::new(inert_wheel_gesture),
            grid_layout: Rc::new(|| None),
            screen_row: Rc::new(|_| None),
            select: Rc::new(|_| {}),
            selection_range: Rc::new(|| None),
            selection_text: Rc::new(String::new),
            clear_selection: inert_action(),
            resume: recorded_action(events, "resume"),
            refit: recorded_action(events, refit_event),
            retry: inert_action(),
        }
    }

    fn with_terminal_sessions_context(test: impl FnOnce(TerminalSessionsContext)) {
        Owner::new().with(|| {
            provide_context(terminal_sessions_context());
            test(expect_context::<TerminalSessionsContext>());
        });
    }

    #[test]
    fn recent_file_updates_only_reach_the_matching_session_generation() {
        let name = self::name("work");
        let mut sessions = TerminalSessions::default();
        sessions.open(name.clone()).unwrap();
        let generation = sessions.find(&name).unwrap().generation;
        let files = |paths: &[&str]| {
            RecentFiles::try_new(
                paths
                    .iter()
                    .map(|path| mimux_models::RecentFilePath::try_new(path.into()).unwrap())
                    .collect(),
            )
            .unwrap()
        };

        assert!(!sessions.update_recent_files(
            &name,
            SessionGeneration(999),
            TerminalRecentFilesUpdate::Replaced(files(&["/srv/stale.md"])),
        ));
        assert!(sessions.update_recent_files(
            &name,
            generation,
            TerminalRecentFilesUpdate::Replaced(files(&["/srv/a.md"])),
        ));
        assert!(sessions.update_recent_files(
            &name,
            generation,
            TerminalRecentFilesUpdate::Prepended(files(&["/srv/b.md"])),
        ));
        assert_eq!(
            sessions.find(&name).unwrap().recent_files,
            files(&["/srv/b.md", "/srv/a.md"])
        );
    }

    #[test]
    fn a_session_shows_its_companion_until_its_stream_says_otherwise_or_is_replaced() {
        let name = self::name("work");
        let mut sessions = TerminalSessions::default();
        sessions.open(name.clone()).unwrap();
        let generation = sessions.find(&name).unwrap().generation;
        sessions.set_connection(&name, generation, ConnState::Connected);
        assert!(sessions.shown_companion(&name).is_none());

        assert!(!sessions.set_attached(&name, SessionGeneration(999), AttachedTerminal::SCRATCH));
        assert!(sessions.shown_companion(&name).is_none());
        assert!(sessions.set_attached(&name, generation, AttachedTerminal::SCRATCH));
        assert!(sessions.shown_companion(&name).is_some());
        sessions.set_connection(&name, generation, ConnState::Connected);
        assert!(
            sessions.shown_companion(&name).is_some(),
            "a resumed stream keeps its scratch"
        );
        let pwf = SessionCompanion::Tool(mimux_models::terminal_activity::TerminalTool::Pwf);
        sessions.set_attached(&name, generation, AttachedTerminal::Companion(pwf));
        assert_eq!(sessions.shown_companion(&name), Some(pwf));
        sessions.set_attached(&name, generation, AttachedTerminal::Session);
        assert!(sessions.shown_companion(&name).is_none());

        sessions.set_attached(&name, generation, AttachedTerminal::SCRATCH);
        sessions.set_connection(
            &name,
            generation,
            ConnState::Reconnecting {
                attempt: ReconnectAttempt::First,
            },
        );
        assert!(
            sessions.shown_companion(&name).is_none(),
            "a replacement stream starts on the session"
        );
    }

    #[test]
    fn active_capabilities_follow_generation_and_ignore_stale_lifecycle_work() {
        with_terminal_sessions_context(|terminal_sessions_ctx| {
            let events = Rc::new(RefCell::new(Vec::new()));
            let first = SessionGeneration(1);
            let second = SessionGeneration(2);
            terminal_sessions_ctx.register_mounted_capabilities(
                first,
                capabilities(&events, "first focus", "first blur", "first refit"),
            );
            terminal_sessions_ctx.register_mounted_capabilities(
                second,
                capabilities(&events, "second focus", "second blur", "second refit"),
            );

            assert!(!terminal_sessions_ctx.is_generation_active(first));
            assert!(!terminal_sessions_ctx.is_generation_active_untracked(second));

            terminal_sessions_ctx.activate(first);
            assert!(terminal_sessions_ctx.is_generation_active(first));
            assert!(terminal_sessions_ctx.is_generation_active_untracked(first));
            assert!(!terminal_sessions_ctx.is_generation_active(second));
            terminal_sessions_ctx.restore_keyboard_focus();
            terminal_sessions_ctx
                .armed_modifier
                .set(Some(TerminalModifier::Ctrl));
            terminal_sessions_ctx.input_focused.set(true);
            terminal_sessions_ctx.activate(second);
            assert!(!terminal_sessions_ctx.is_generation_active_untracked(first));
            assert!(terminal_sessions_ctx.is_generation_active(second));
            assert_eq!(terminal_sessions_ctx.armed_modifier.get_untracked(), None);
            assert!(!terminal_sessions_ctx.input_focused.get_untracked());
            terminal_sessions_ctx.refit_and_restore_keyboard_focus(second);
            terminal_sessions_ctx.refit_and_restore_keyboard_focus(first);
            terminal_sessions_ctx.unregister_mounted_capabilities(first);
            terminal_sessions_ctx
                .with_active_capabilities_untracked(|capabilities| (capabilities.refit)());

            assert!(terminal_sessions_ctx.has_active_capabilities());
            assert_eq!(
                *events.borrow(),
                [
                    "first focus",
                    "first blur",
                    "resume",
                    "second refit",
                    "second focus",
                    "second refit",
                ]
            );
        });
    }

    #[test]
    fn active_interactivity_follows_the_active_session_and_its_connection() {
        with_terminal_sessions_context(|terminal_sessions_ctx| {
            terminal_sessions_ctx.sessions.update(|sessions| {
                sessions.open(target("a")).unwrap();
                sessions.open(target("b")).unwrap();
            });
            let generation_of = |value: &str| {
                terminal_sessions_ctx
                    .sessions
                    .with_untracked(|sessions| sessions.find(&name(value)).unwrap().generation)
            };
            let (first, second) = (generation_of("a"), generation_of("b"));
            let interactive = || {
                let tracked = terminal_sessions_ctx.active_terminal_is_interactive();
                assert_eq!(
                    tracked,
                    terminal_sessions_ctx.active_terminal_is_interactive_untracked()
                );
                tracked
            };
            assert!(!interactive());

            terminal_sessions_ctx.active_terminal.set(Some(name("a")));
            terminal_sessions_ctx.sessions.update(|sessions| {
                sessions.set_connection(&name("a"), first, ConnState::Connected);
            });
            assert!(interactive());

            terminal_sessions_ctx.active_terminal.set(Some(name("b")));
            assert!(!interactive());
            terminal_sessions_ctx.sessions.update(|sessions| {
                sessions.set_connection(&name("b"), second, ConnState::Connected);
            });
            assert!(interactive());
            terminal_sessions_ctx.sessions.update(|sessions| {
                sessions.set_connection(&name("b"), second, ConnState::Paused);
            });
            assert!(!interactive());
        });
    }

    fn counted_reader(
        open_names: Memo<Vec<HostSession>>,
    ) -> (Memo<Vec<HostSession>>, Arc<AtomicUsize>) {
        let runs = Arc::new(AtomicUsize::new(0));
        let reader_runs = Arc::clone(&runs);
        let reader = Memo::new(move |_| {
            reader_runs.fetch_add(1, Ordering::Relaxed);
            open_names.get()
        });
        (reader, runs)
    }

    #[test]
    fn open_names_rerun_their_readers_only_when_a_tab_opens_or_closes() {
        with_terminal_sessions_context(|terminal_sessions_ctx| {
            let work = name("work");
            terminal_sessions_ctx
                .sessions
                .update(|sessions| sessions.open(work.clone()).unwrap());
            let generation = terminal_sessions_ctx
                .sessions
                .with_untracked(|sessions| sessions.find(&work).unwrap().generation);
            let (reader, reader_runs) = counted_reader(terminal_sessions_ctx.open_names());
            assert_eq!(reader.get(), names(&["work"]));
            assert_eq!(reader_runs.load(Ordering::Relaxed), 1);

            let recent_files = RecentFiles::try_new(vec![
                mimux_models::RecentFilePath::try_new("/srv/a.md".into()).unwrap(),
            ])
            .unwrap();
            let updates: [&dyn Fn(&mut TerminalSessions) -> bool; 4] = [
                &|sessions| {
                    sessions.update_recent_files(
                        &work,
                        generation,
                        TerminalRecentFilesUpdate::Replaced(recent_files.clone()),
                    )
                },
                &|sessions| sessions.set_connection(&work, generation, ConnState::Connected),
                &|sessions| sessions.set_attached(&work, generation, AttachedTerminal::SCRATCH),
                &|sessions| {
                    sessions.set_failure(&work, generation, TerminalFailure::ConnectionLost)
                },
            ];
            for update in updates {
                assert_eq!(
                    terminal_sessions_ctx.sessions.try_update(update),
                    Some(true)
                );
                assert_eq!(reader.get(), names(&["work"]));
            }
            assert_eq!(
                reader_runs.load(Ordering::Relaxed),
                1,
                "updates within open tabs leave their names unchanged"
            );

            terminal_sessions_ctx
                .sessions
                .update(|sessions| sessions.open(name("logs")).unwrap());
            assert_eq!(reader.get(), names(&["work", "logs"]));
            assert_eq!(reader_runs.load(Ordering::Relaxed), 2);
        });
    }

    #[test]
    fn registering_active_capabilities_restores_keyboard_focus() {
        with_terminal_sessions_context(|terminal_sessions_ctx| {
            let events = Rc::new(RefCell::new(Vec::new()));
            let generation = SessionGeneration(1);
            terminal_sessions_ctx.activate(generation);
            terminal_sessions_ctx.register_mounted_capabilities(
                generation,
                capabilities(&events, "focus", "blur", "refit"),
            );

            assert_eq!(*events.borrow(), ["focus"]);
        });
    }

    #[test]
    fn opening_sessions_preserves_unique_order() {
        let mut sessions = TerminalSessions::default();

        sessions.open(target("a")).unwrap();
        sessions.open(target("b")).unwrap();
        sessions.open(target("a")).unwrap();

        assert_eq!(sessions.names(), vec![name("a"), name("b")]);
    }

    #[test]
    fn open_terminal_activation_switches_locally_while_a_session_is_connecting() {
        with_terminal_sessions_context(|terminal_sessions_ctx| {
            terminal_sessions_ctx
                .try_activate_profile_terminal(name("ready"), None)
                .unwrap()
                .unwrap();
            terminal_sessions_ctx
                .try_activate_profile_terminal(name("loading"), None)
                .unwrap()
                .unwrap();

            assert_eq!(
                terminal_sessions_ctx.activate_open_terminal(name("ready")),
                TerminalOpenActivation::Activated
            );
            assert_eq!(
                terminal_sessions_ctx.active_terminal.get_untracked(),
                Some(name("ready"))
            );
            assert_eq!(
                terminal_sessions_ctx.activate_open_terminal(name("missing")),
                TerminalOpenActivation::NotOpen
            );
            assert_eq!(
                terminal_sessions_ctx.active_terminal.get_untracked(),
                Some(name("ready"))
            );
            let missing_name = name("loading");
            let missing_generation = terminal_sessions_ctx
                .sessions
                .with_untracked(|sessions| sessions.find(&missing_name).unwrap().generation);
            terminal_sessions_ctx.sessions.update(|sessions| {
                sessions.set_failure(
                    &missing_name,
                    missing_generation,
                    TerminalFailure::Rejected(TerminalRejection::SessionNotFound {
                        session_name: missing_name.name().clone(),
                    }),
                );
            });
            assert_eq!(
                terminal_sessions_ctx.activate_open_terminal(missing_name.clone()),
                TerminalOpenActivation::Activated,
                "a tab whose session is missing shows, so it can create its session"
            );
            assert_eq!(
                terminal_sessions_ctx.active_terminal.get_untracked(),
                Some(missing_name)
            );
        });
    }

    fn missing(session_name: &HostSession) -> TerminalFailure {
        TerminalFailure::Rejected(TerminalRejection::SessionNotFound {
            session_name: session_name.name().clone(),
        })
    }

    #[test]
    fn a_tab_creates_its_missing_session_once_until_it_attaches_or_the_user_asks_again() {
        let mut sessions = TerminalSessions::default();
        let work = name("work");
        sessions.open(work.clone()).unwrap();
        let generation = sessions.find(&work).unwrap().generation;
        let awaits = |sessions: &TerminalSessions| sessions.find(&work).unwrap().awaits_creation();

        assert!(
            !awaits(&sessions),
            "a tab creates nothing before its stream finds the session missing"
        );
        sessions.set_failure(&work, generation, missing(&work));
        assert!(awaits(&sessions));
        assert!(sessions.begin_creation(&work, generation));
        assert_eq!(
            sessions.find(&work).unwrap().status(),
            TerminalStatus::Connecting,
            "the tab reads as connecting while its session is created"
        );
        assert!(
            !sessions.begin_creation(&work, generation),
            "one creation at a time"
        );
        assert!(sessions.finish_creation(&work, generation, TerminalCreationOutcome::Attach));

        sessions.set_failure(&work, generation, missing(&work));
        assert!(
            !awaits(&sessions),
            "a session still missing after its creation shows that instead of being created again"
        );
        assert!(sessions.allow_creation(&work));
        assert!(
            awaits(&sessions),
            "Retry or showing the tab creates it once more"
        );

        assert!(sessions.begin_creation(&work, generation));
        assert!(sessions.finish_creation(&work, generation, TerminalCreationOutcome::Attach));
        sessions.set_connection(&work, generation, ConnState::Connected);
        sessions.set_failure(&work, generation, missing(&work));
        assert!(
            awaits(&sessions),
            "a session that ended after attaching is created again"
        );
    }

    #[test]
    fn a_failed_creation_shows_on_the_tab_and_lets_the_next_missing_report_create_again() {
        let mut sessions = TerminalSessions::default();
        let work = name("work");
        sessions.open(work.clone()).unwrap();
        let generation = sessions.find(&work).unwrap().generation;
        sessions.set_failure(&work, generation, missing(&work));
        assert!(sessions.begin_creation(&work, generation));

        assert!(
            !sessions.finish_creation(
                &work,
                SessionGeneration(generation.0 + 1),
                TerminalCreationOutcome::Failed(TerminalFailure::CreationFailed(
                    TerminalCreationFailure::Unexplained
                ))
            ),
            "a creation settles only the tab that started it"
        );
        assert!(sessions.finish_creation(
            &work,
            generation,
            TerminalCreationOutcome::Failed(TerminalFailure::CreationFailed(
                TerminalCreationFailure::Unexplained
            ))
        ));
        let session = sessions.find(&work).unwrap();
        assert_eq!(
            session.failure(),
            Some(&TerminalFailure::CreationFailed(
                TerminalCreationFailure::Unexplained
            ))
        );
        assert_eq!(session.status(), TerminalStatus::Failed);
        assert!(!session.awaits_creation(), "the failure waits for Retry");

        sessions.set_failure(&work, generation, missing(&work));
        assert!(sessions.find(&work).unwrap().awaits_creation());
    }

    #[test]
    fn runtime_beyond_capacity_is_rejected() {
        let mut sessions = TerminalSessions::default();
        for index in 0..MAX_OPEN_TERMINALS {
            sessions.open(target(&format!("tab-{index}"))).unwrap();
        }

        assert_eq!(
            sessions.open(target("overflow")),
            Err(OpenTerminalError::LimitReached {
                maximum: MAX_OPEN_TERMINALS,
            })
        );
        assert_eq!(sessions.sessions().len(), MAX_OPEN_TERMINALS);
    }

    #[test]
    fn close_prefers_the_right_neighbor_then_the_left() {
        let mut sessions = TerminalSessions::default();
        for value in ["a", "b", "c"] {
            sessions.open(target(value)).unwrap();
        }

        assert_eq!(sessions.close_sessions(&[name("b")]), Some(name("c")));
        assert_eq!(sessions.close_sessions(&[name("c")]), Some(name("a")));
        assert_eq!(sessions.close_sessions(&[name("a")]), None);
    }

    #[test]
    fn close_sessions_removes_a_group_and_keeps_other_app_sessions_open() {
        let mut sessions = TerminalSessions::default();
        for value in ["mux", "loom", "mux-1", "mux-2"] {
            sessions.open(target(value)).unwrap();
        }

        assert_eq!(
            sessions.close_sessions(&[name("mux"), name("mux-1"), name("mux-2")]),
            Some(name("loom"))
        );
        assert_eq!(sessions.names(), [name("loom")]);
    }

    #[test]
    fn profile_tab_reconciliation_restores_tabs_and_keeps_runtime_only_tabs_for_same_profile() {
        let profile_id = ProfileId::try_new(1).unwrap();
        let mut sessions = TerminalSessions::default();
        sessions.open(name("scratch")).unwrap();
        let initial = profile_tabs(1, &[("MUX", &["mux", "mux-1"])]);

        sessions.reconcile_profile_tabs(None, &initial);

        assert_eq!(sessions.names(), names(&["scratch", "mux", "mux-1"]));
        assert_eq!(sessions.find(&name("scratch")).unwrap().profile_id, None);
        assert_eq!(
            sessions.find(&name("mux-1")).unwrap().profile_id,
            Some(profile_id)
        );

        let closed = profile_tabs(1, &[("MUX", &["mux"])]);
        sessions.reconcile_profile_tabs(Some(profile_id), &closed);
        assert_eq!(sessions.names(), names(&["scratch", "mux"]));
    }

    #[test]
    fn profile_switch_preserves_exact_overlap_and_closes_everything_else() {
        let first_profile_id = ProfileId::try_new(1).unwrap();
        let second_profile_id = ProfileId::try_new(2).unwrap();
        let mut sessions = TerminalSessions::default();
        sessions
            .open_with_profile(name("shared"), Some(first_profile_id))
            .unwrap();
        sessions
            .open_with_profile(name("old"), Some(first_profile_id))
            .unwrap();
        sessions.open(name("scratch")).unwrap();
        let next = profile_tabs(2, &[("NEW", &["shared", "new"])]);

        sessions.reconcile_profile_tabs(Some(first_profile_id), &next);

        assert_eq!(sessions.names(), names(&["shared", "new"]));
        assert_eq!(
            sessions.find(&name("shared")).unwrap().profile_id,
            Some(second_profile_id)
        );
    }

    #[test]
    fn stale_runtime_updates_cannot_mutate_a_reopened_session() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("a")).unwrap();
        let first = sessions.find(&name("a")).unwrap().generation;
        sessions.close_sessions(&[name("a")]);
        sessions.open(target("a")).unwrap();
        let second = sessions.find(&name("a")).unwrap().generation;

        assert_ne!(first, second);
        assert!(
            !sessions.set_connection(&name("a"), first, ConnState::Failed(ConnFailure::Final),)
        );
        assert!(sessions.set_connection(&name("a"), second, ConnState::Connected,));
        assert_eq!(
            sessions.find(&name("a")).map(|session| session.connection),
            Some(ConnState::Connected)
        );
    }

    #[test]
    fn failure_is_owned_by_the_matching_runtime() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("work")).unwrap();
        let generation = sessions.find(&name("work")).unwrap().generation;

        assert!(!sessions.set_failure(
            &name("work"),
            SessionGeneration(0),
            TerminalFailure::RetryExhausted,
        ));
        assert!(sessions.set_failure(&name("work"), generation, TerminalFailure::RetryExhausted,));

        let session = sessions.find(&name("work")).unwrap();
        assert_eq!(
            session.connection,
            ConnState::Failed(ConnFailure::AttemptsSpent)
        );
        assert_eq!(session.failure, Some(TerminalFailure::RetryExhausted));
    }

    #[test]
    fn status_presentation_reports_connection_progress() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("a")).unwrap();
        let generation = sessions.find(&name("a")).unwrap().generation;

        assert_eq!(
            sessions.find(&name("a")).unwrap().status(),
            TerminalStatus::Connecting
        );

        sessions.set_connection(
            &name("a"),
            generation,
            ConnState::Reconnecting {
                attempt: ReconnectAttempt::Third,
            },
        );
        assert_eq!(
            sessions.find(&name("a")).unwrap().status(),
            TerminalStatus::Reconnecting {
                attempt: ReconnectAttempt::Third,
            }
        );
    }

    #[test]
    fn rejected_failure_is_retained_for_presentation() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("a")).unwrap();
        let generation = sessions.find(&name("a")).unwrap().generation;

        sessions.set_failure(
            &name("a"),
            generation,
            TerminalFailure::Rejected(TerminalRejection::SessionInspectionFailed),
        );
        let session = sessions.find(&name("a")).unwrap();
        assert_eq!(
            session.failure(),
            Some(&TerminalFailure::Rejected(
                TerminalRejection::SessionInspectionFailed
            ))
        );
    }

    #[test]
    fn terminal_status_and_failures_are_presented_in_both_locales() {
        let reconnecting = TerminalStatus::Reconnecting {
            attempt: ReconnectAttempt::Third,
        };
        assert_eq!(
            terminal_status_label(Locale::en, reconnecting),
            "Reconnecting 3/5",
        );
        assert_eq!(
            terminal_status_label(Locale::pt_BR, reconnecting),
            "Reconectando 3/5",
        );

        let device_time = |_| DeviceTime {
            date: None,
            time: "20:22".to_owned(),
        };
        assert_eq!(
            terminal_failure_message(
                Locale::en,
                &TerminalFailure::RetryExhausted,
                "gus",
                device_time
            ),
            "Lost the connection to gus after 5 tries",
        );
        assert_eq!(
            terminal_failure_message(
                Locale::pt_BR,
                &TerminalFailure::RetryExhausted,
                "gus",
                device_time
            ),
            "A conexão com gus caiu após 5 tentativas",
        );
        for (failure, english, portuguese) in [
            (
                TerminalFailure::ConnectionLost,
                "Lost the connection to gus",
                "A conexão com gus caiu",
            ),
            (
                TerminalFailure::TerminalClosed,
                "The terminal closed",
                "O terminal fechou",
            ),
            (
                TerminalFailure::TerminalsUnreachable,
                "gus answers, but its terminals can't be reached. Run mimux doctor there to check \
                 the firewall.",
                "gus responde, mas não dá para alcançar os terminais dele. Execute mimux doctor \
                 nele para verificar o firewall.",
            ),
            (
                TerminalFailure::WebTransportMissing,
                "This browser can't show terminals because it lacks WebTransport. Update it or use \
                 another browser.",
                "Este navegador não mostra terminais porque não tem WebTransport. Atualize-o ou \
                 use outro navegador.",
            ),
        ] {
            let message = |locale| terminal_failure_message(locale, &failure, "gus", device_time);
            assert_eq!(message(Locale::en), english);
            assert_eq!(message(Locale::pt_BR), portuguese);
        }
        assert_eq!(
            terminal_open_error_message(
                Locale::en,
                OpenTerminalError::LimitReached {
                    maximum: MAX_OPEN_TERMINALS,
                },
            ),
            "Close a terminal before opening another (maximum 32)",
        );
    }
}
