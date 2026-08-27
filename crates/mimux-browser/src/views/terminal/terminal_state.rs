use std::{collections::HashMap, rc::Rc};

use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::{Locale, terminal_rejection_message};
use mimux_models::SessionName;
use mimux_transport::{
    client::ConnState,
    limits::{RECONNECT_ATTEMPTS_MAX, ReconnectAttempt},
};
use mimux_wire::terminal::TerminalRejection;

use super::terminal_model::{
    terminal_input::TerminalModifier, terminal_selection::TerminalGridCell,
};
pub(in crate::views::terminal) const MAX_OPEN_TERMINALS: usize = 8;

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct MissingSessionDialogState {
    open: RwSignal<bool>,
    session_name: RwSignal<Option<SessionName>>,
}

impl MissingSessionDialogState {
    fn new() -> Self {
        Self {
            open: RwSignal::new(false),
            session_name: RwSignal::new(None),
        }
    }

    pub fn show(self, session_name: SessionName) {
        self.session_name.set(Some(session_name));
        self.open.set(true);
    }

    pub fn dismiss(self) {
        self.open.set(false);
        self.session_name.set(None);
    }

    pub fn open_signal(self) -> RwSignal<bool> {
        self.open
    }

    pub fn session_name(self) -> Option<SessionName> {
        self.open.get().then(|| self.session_name.get()).flatten()
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::terminal) struct SessionGeneration(u64);

type TerminalSendFunction = Rc<dyn Fn(&[u8])>;
pub(in crate::views::terminal) type TerminalWheelGesture = Rc<dyn Fn(i32)>;
type BeginTerminalWheelGesture = Rc<dyn Fn() -> TerminalWheelGesture>;

/// Browser-local operations published atomically for one mounted renderer.
pub(in crate::views::terminal) struct MountedTerminalCapabilities {
    pub send: TerminalSendFunction,
    pub focus: Rc<dyn Fn()>,
    pub blur: Rc<dyn Fn()>,
    pub paste: Rc<dyn Fn(&str)>,
    pub begin_wheel_gesture: BeginTerminalWheelGesture,
    pub dimensions: Rc<dyn Fn() -> (u16, u16)>,
    pub select: Rc<dyn Fn(TerminalGridCell, TerminalGridCell)>,
    pub selection_text: Rc<dyn Fn() -> String>,
    pub clear_selection: Rc<dyn Fn()>,
    pub refit: Rc<dyn Fn()>,
    pub retry: Rc<dyn Fn()>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalFailure {
    RetryExhausted,
    Rejected(TerminalRejection),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalStatusKind {
    Connecting,
    Connected,
    Degraded,
    Reconnecting,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalStatus {
    Connecting,
    Connected,
    Degraded,
    Reconnecting { attempt: ReconnectAttempt },
    Failed,
}

impl TerminalStatus {
    #[must_use]
    pub const fn kind(self) -> TerminalStatusKind {
        match self {
            Self::Connecting => TerminalStatusKind::Connecting,
            Self::Connected => TerminalStatusKind::Connected,
            Self::Degraded => TerminalStatusKind::Degraded,
            Self::Reconnecting { .. } => TerminalStatusKind::Reconnecting,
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
        TerminalStatus::Degraded => td_string!(locale, terminal_status.degraded).to_owned(),
        TerminalStatus::Reconnecting { attempt } => td_string!(
            locale,
            terminal_status.reconnecting,
            attempt = attempt.number(),
            attempts_max = RECONNECT_ATTEMPTS_MAX
        ),
        TerminalStatus::Failed => td_string!(locale, terminal_status.failed).to_owned(),
    }
}

#[must_use]
pub(in crate::views::terminal) fn terminal_failure_message(
    locale: Locale,
    failure: &TerminalFailure,
) -> String {
    match failure {
        TerminalFailure::RetryExhausted => td_string!(
            locale,
            terminal_errors.retry_exhausted,
            attempts_max = RECONNECT_ATTEMPTS_MAX
        ),
        TerminalFailure::Rejected(error) => terminal_rejection_message(locale, error),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalSession {
    pub name: SessionName,
    pub generation: SessionGeneration,
    pub connection: ConnState,
    pub failure: Option<TerminalFailure>,
}

impl TerminalSession {
    #[must_use]
    pub fn status(&self) -> TerminalStatus {
        match self.connection {
            ConnState::New | ConnState::Connecting => TerminalStatus::Connecting,
            ConnState::Connected => TerminalStatus::Connected,
            ConnState::Degraded => TerminalStatus::Degraded,
            ConnState::Reconnecting { attempt } => TerminalStatus::Reconnecting { attempt },
            ConnState::Failed => TerminalStatus::Failed,
        }
    }

    #[must_use]
    pub fn is_interactive(&self) -> bool {
        matches!(self.connection, ConnState::Connected | ConnState::Degraded)
    }

    #[must_use]
    pub fn failure(&self) -> Option<&TerminalFailure> {
        self.failure.as_ref()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OpenTerminalError {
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
    pub fn open(&mut self, name: SessionName) -> Result<(), OpenTerminalError> {
        self.can_open(&name)?;
        if self.find(&name).is_some() {
            return Ok(());
        }

        self.next_generation = self.next_generation.saturating_add(1);
        let generation = SessionGeneration(self.next_generation);
        self.sessions.push(TerminalSession {
            name,
            generation,
            connection: ConnState::Connecting,
            failure: None,
        });
        Ok(())
    }

    fn can_open(&self, name: &SessionName) -> Result<(), OpenTerminalError> {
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
    pub fn names(&self) -> Vec<SessionName> {
        self.sessions
            .iter()
            .map(|session| session.name.clone())
            .collect()
    }

    #[must_use]
    pub fn find(&self, name: &SessionName) -> Option<&TerminalSession> {
        self.sessions.iter().find(|session| &session.name == name)
    }

    pub fn close_sessions(&mut self, names: &[SessionName]) -> Option<SessionName> {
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
        name: &SessionName,
        generation: SessionGeneration,
        connection: ConnState,
    ) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        session.connection = connection;
        if connection != ConnState::Failed {
            session.failure = None;
        }
        true
    }

    pub fn set_failure(
        &mut self,
        name: &SessionName,
        generation: SessionGeneration,
        failure: TerminalFailure,
    ) -> bool {
        let Some(session) = self.find_matching_mut(name, generation) else {
            return false;
        };
        session.connection = ConnState::Failed;
        session.failure = Some(failure);
        true
    }

    fn find_matching_mut(
        &mut self,
        name: &SessionName,
        generation: SessionGeneration,
    ) -> Option<&mut TerminalSession> {
        self.sessions
            .iter_mut()
            .find(|session| &session.name == name && session.generation == generation)
    }
}

/// Application-lifetime session registry, interaction state, and active capability router.
#[derive(Clone, Copy)]
pub(crate) struct TerminalSessionsContext {
    pub(in crate::views::terminal) sessions: RwSignal<TerminalSessions>,
    pub(in crate::views::terminal) active_terminal: RwSignal<Option<SessionName>>,
    pub(in crate::views::terminal) armed_modifier: RwSignal<Option<TerminalModifier>>,
    pub(in crate::views::terminal) input_focused: RwSignal<bool>,
    pub(in crate::views::terminal) missing_session_dialog: MissingSessionDialogState,
    active_generation: RwSignal<Option<SessionGeneration>>,
    mounted_capabilities:
        RwSignal<HashMap<SessionGeneration, MountedTerminalCapabilities>, LocalStorage>,
}

impl TerminalSessionsContext {
    pub(crate) fn show_missing_session_dialog(self, session_name: SessionName) {
        self.missing_session_dialog.show(session_name);
    }

    pub(crate) fn can_activate_terminal(
        self,
        name: &SessionName,
    ) -> Option<Result<(), OpenTerminalError>> {
        self.sessions
            .try_with_untracked(|sessions| sessions.can_open(name))
    }

    pub(crate) fn try_activate_terminal(
        self,
        name: SessionName,
    ) -> Option<Result<(), OpenTerminalError>> {
        let active_terminal = name.clone();
        let result = self.sessions.try_update(|sessions| sessions.open(name));
        if matches!(result, Some(Ok(()))) {
            self.active_terminal.set(Some(active_terminal));
        }
        result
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
        let active_terminal = self.active_terminal.get();
        self.sessions.with(|sessions| {
            active_terminal
                .as_ref()
                .and_then(|name| sessions.find(name))
                .is_some_and(TerminalSession::is_interactive)
        })
    }

    pub(in crate::views::terminal) fn active_terminal_is_interactive_untracked(self) -> bool {
        let active_terminal = self.active_terminal.get_untracked();
        self.sessions.with_untracked(|sessions| {
            active_terminal
                .as_ref()
                .and_then(|name| sessions.find(name))
                .is_some_and(TerminalSession::is_interactive)
        })
    }

    pub(in crate::views::terminal) fn active_terminal_can_retry(self) -> bool {
        let active_terminal = self.active_terminal.get();
        self.sessions.with(|sessions| {
            active_terminal
                .as_ref()
                .and_then(|name| sessions.find(name))
                .and_then(TerminalSession::failure)
                .is_some()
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
            let Some(capabilities) = mounted.get(&active_generation) else {
                return;
            };
            use_capabilities(capabilities);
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
        self.with_active_capabilities_untracked(|capabilities| (capabilities.refit)());
        self.restore_keyboard_focus();
    }

    pub(in crate::views::terminal) fn restore_keyboard_focus(self) {
        self.with_active_capabilities_untracked(|capabilities| (capabilities.focus)());
    }

    pub(in crate::views::terminal) fn retry_terminal(self, name: &SessionName) {
        let generation = self
            .sessions
            .with_untracked(|sessions| sessions.find(name).map(|session| session.generation));
        let Some(generation) = generation else {
            return;
        };
        self.mounted_capabilities.with_untracked(|mounted| {
            if let Some(capabilities) = mounted.get(&generation) {
                (capabilities.retry)();
            }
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
    provide_context(terminal_sessions_context());
}

fn terminal_sessions_context() -> TerminalSessionsContext {
    TerminalSessionsContext {
        sessions: RwSignal::new(TerminalSessions::default()),
        active_terminal: RwSignal::new(None),
        armed_modifier: RwSignal::new(None),
        input_focused: RwSignal::new(false),
        missing_session_dialog: MissingSessionDialogState::new(),
        active_generation: RwSignal::new(None),
        mounted_capabilities: RwSignal::new_local(HashMap::new()),
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use mimux_transport::client::ConnState;

    use super::*;
    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).expect("valid session name")
    }

    fn target(value: &str) -> SessionName {
        name(value)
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
            focus: recorded_action(events, focus_event),
            blur: recorded_action(events, blur_event),
            paste: Rc::new(|_: &str| {}),
            begin_wheel_gesture: Rc::new(inert_wheel_gesture),
            dimensions: Rc::new(|| (80_u16, 24_u16)),
            select: Rc::new(|_, _| {}),
            selection_text: Rc::new(String::new),
            clear_selection: inert_action(),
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
                    "second refit",
                    "second focus",
                    "second refit",
                ]
            );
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

        sessions.open(target("a")).expect("open a");
        sessions.open(target("b")).expect("open b");
        sessions.open(target("a")).expect("select a");

        assert_eq!(sessions.names(), vec![name("a"), name("b")]);
    }

    #[test]
    fn ninth_runtime_is_rejected() {
        let mut sessions = TerminalSessions::default();
        for index in 0..MAX_OPEN_TERMINALS {
            sessions
                .open(target(&format!("tab-{index}")))
                .expect("open within capacity");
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
            sessions.open(target(value)).expect("open session");
        }

        assert_eq!(sessions.close_sessions(&[name("b")]), Some(name("c")));
        assert_eq!(sessions.close_sessions(&[name("c")]), Some(name("a")));
        assert_eq!(sessions.close_sessions(&[name("a")]), None);
    }

    #[test]
    fn close_sessions_removes_a_group_and_keeps_other_app_sessions_open() {
        let mut sessions = TerminalSessions::default();
        for value in ["mux", "loom", "mux-1", "mux-2"] {
            sessions.open(target(value)).expect("open session");
        }

        assert_eq!(
            sessions.close_sessions(&[name("mux"), name("mux-1"), name("mux-2")]),
            Some(name("loom"))
        );
        assert_eq!(sessions.names(), [name("loom")]);
    }

    #[test]
    fn stale_runtime_updates_cannot_mutate_a_reopened_session() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("a")).expect("first open");
        let first = sessions.find(&name("a")).expect("first session").generation;
        sessions.close_sessions(&[name("a")]);
        sessions.open(target("a")).expect("second open");
        let second = sessions
            .find(&name("a"))
            .expect("second session")
            .generation;

        assert_ne!(first, second);
        assert!(!sessions.set_connection(&name("a"), first, ConnState::Failed,));
        assert!(sessions.set_connection(&name("a"), second, ConnState::Connected,));
        assert_eq!(
            sessions.find(&name("a")).map(|session| session.connection),
            Some(ConnState::Connected)
        );
    }

    #[test]
    fn failure_is_owned_by_the_matching_runtime() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("work")).expect("open session");
        let generation = sessions
            .find(&name("work"))
            .expect("open terminal")
            .generation;

        assert!(!sessions.set_failure(
            &name("work"),
            SessionGeneration(0),
            TerminalFailure::RetryExhausted,
        ));
        assert!(sessions.set_failure(&name("work"), generation, TerminalFailure::RetryExhausted,));

        let session = sessions.find(&name("work")).expect("session remains");
        assert_eq!(session.connection, ConnState::Failed);
        assert_eq!(session.failure, Some(TerminalFailure::RetryExhausted));
    }

    #[test]
    fn status_presentation_reports_connection_progress() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("a")).expect("open session");
        let generation = sessions.find(&name("a")).expect("open terminal").generation;

        assert_eq!(
            sessions.find(&name("a")).expect("session").status(),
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
            sessions.find(&name("a")).expect("session").status(),
            TerminalStatus::Reconnecting {
                attempt: ReconnectAttempt::Third,
            }
        );
    }

    #[test]
    fn rejected_failure_is_retained_for_presentation() {
        let mut sessions = TerminalSessions::default();
        sessions.open(target("a")).expect("open session");
        let generation = sessions.find(&name("a")).expect("open terminal").generation;

        sessions.set_failure(
            &name("a"),
            generation,
            TerminalFailure::Rejected(TerminalRejection::SessionInspectionFailed),
        );
        let session = sessions.find(&name("a")).expect("session");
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

        assert_eq!(
            terminal_failure_message(Locale::en, &TerminalFailure::RetryExhausted),
            "Connection failed after 5 retries",
        );
        assert_eq!(
            terminal_failure_message(Locale::pt_BR, &TerminalFailure::RetryExhausted),
            "A conexão falhou após 5 tentativas",
        );
        assert_eq!(
            terminal_open_error_message(
                Locale::en,
                OpenTerminalError::LimitReached {
                    maximum: MAX_OPEN_TERMINALS,
                },
            ),
            "Close a terminal before opening another (maximum 8)",
        );
    }
}
