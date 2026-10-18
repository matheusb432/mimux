use mimux_models::HostSession;

/// Feedback a session's tab shows while its creation or deletion runs and once the server confirms
/// it.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum SessionTabFeedback {
    Creating(HostSession),
    Created(HostSession),
    Deleting(HostSession),
    Deleted(HostSession),
}

impl SessionTabFeedback {
    fn name(&self) -> &HostSession {
        match self {
            Self::Creating(name)
            | Self::Created(name)
            | Self::Deleting(name)
            | Self::Deleted(name) => name,
        }
    }

    pub(super) fn tab_state(&self, name: &HostSession) -> Option<&'static str> {
        (self.name() == name).then_some(match self {
            Self::Creating(_) => "creating",
            Self::Created(_) => "created",
            Self::Deleting(_) => "deleting",
            Self::Deleted(_) => "deleted",
        })
    }

    /// Reports whether this is a confirmation, which clears once its tab animation ends.
    pub(super) fn is_confirmation_for(&self, name: &HostSession) -> bool {
        matches!(self, Self::Created(_) | Self::Deleted(_)) && self.name() == name
    }
}
