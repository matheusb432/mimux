use mimux_models::connections::client_start::{
    ClientStart, PageNavigation, PageRestartReason, PreviousPageEnd,
};

use super::DecodeModelError;
use crate::pb;

impl From<ClientStart> for pb::ReportClientStartRequest {
    fn from(start: ClientStart) -> Self {
        Self {
            navigation: i32::from(match start.navigation {
                PageNavigation::Navigate => pb::ClientPageNavigation::Navigate,
                PageNavigation::Reload => pb::ClientPageNavigation::Reload,
                PageNavigation::BackForward => pb::ClientPageNavigation::BackForward,
            }),
            previous_page_end: i32::from(match start.previous_page_end {
                PreviousPageEnd::None => pb::ClientPreviousPageEnd::None,
                PreviousPageEnd::Unloaded => pb::ClientPreviousPageEnd::Unloaded,
                PreviousPageEnd::Vanished => pb::ClientPreviousPageEnd::Vanished,
            }),
            restart_reason: start.restart_reason.map(|reason| {
                i32::from(match reason {
                    PageRestartReason::ServerContractChanged => {
                        pb::ClientPageRestartReason::ServerContractChanged
                    }
                    PageRestartReason::ConnectionRestored => {
                        pb::ClientPageRestartReason::ConnectionRestored
                    }
                    PageRestartReason::Paired => pb::ClientPageRestartReason::Paired,
                })
            }),
        }
    }
}

impl TryFrom<pb::ReportClientStartRequest> for ClientStart {
    type Error = DecodeModelError;

    fn try_from(request: pb::ReportClientStartRequest) -> Result<Self, Self::Error> {
        let navigation = match pb::ClientPageNavigation::try_from(request.navigation)
            .map_err(|_| DecodeModelError::UnknownEnum("navigation"))?
        {
            pb::ClientPageNavigation::Navigate => PageNavigation::Navigate,
            pb::ClientPageNavigation::Reload => PageNavigation::Reload,
            pb::ClientPageNavigation::BackForward => PageNavigation::BackForward,
            pb::ClientPageNavigation::Unspecified => {
                return Err(DecodeModelError::InvalidField("navigation"));
            }
        };
        let previous_page_end = match pb::ClientPreviousPageEnd::try_from(request.previous_page_end)
            .map_err(|_| DecodeModelError::UnknownEnum("previous_page_end"))?
        {
            pb::ClientPreviousPageEnd::None => PreviousPageEnd::None,
            pb::ClientPreviousPageEnd::Unloaded => PreviousPageEnd::Unloaded,
            pb::ClientPreviousPageEnd::Vanished => PreviousPageEnd::Vanished,
            pb::ClientPreviousPageEnd::Unspecified => {
                return Err(DecodeModelError::InvalidField("previous_page_end"));
            }
        };
        let restart_reason = request
            .restart_reason
            .map(decode_restart_reason)
            .transpose()?;
        Ok(Self {
            navigation,
            previous_page_end,
            restart_reason,
        })
    }
}

/// A page start as a client event carries it, with the fields of its own report.
impl From<ClientStart> for pb::ClientPageStarted {
    fn from(start: ClientStart) -> Self {
        let request = pb::ReportClientStartRequest::from(start);
        Self {
            navigation: request.navigation,
            previous_page_end: request.previous_page_end,
            restart_reason: request.restart_reason,
        }
    }
}

impl TryFrom<pb::ClientPageStarted> for ClientStart {
    type Error = DecodeModelError;

    fn try_from(started: pb::ClientPageStarted) -> Result<Self, Self::Error> {
        Self::try_from(pb::ReportClientStartRequest {
            navigation: started.navigation,
            previous_page_end: started.previous_page_end,
            restart_reason: started.restart_reason,
        })
    }
}

fn decode_restart_reason(reason: i32) -> Result<PageRestartReason, DecodeModelError> {
    match pb::ClientPageRestartReason::try_from(reason)
        .map_err(|_| DecodeModelError::UnknownEnum("restart_reason"))?
    {
        pb::ClientPageRestartReason::ServerContractChanged => {
            Ok(PageRestartReason::ServerContractChanged)
        }
        pb::ClientPageRestartReason::ConnectionRestored => {
            Ok(PageRestartReason::ConnectionRestored)
        }
        pb::ClientPageRestartReason::Paired => Ok(PageRestartReason::Paired),
        pb::ClientPageRestartReason::Unspecified => {
            Err(DecodeModelError::InvalidField("restart_reason"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_start_survives_the_wire() {
        for start in [
            ClientStart {
                navigation: PageNavigation::Reload,
                previous_page_end: PreviousPageEnd::Vanished,
                restart_reason: None,
            },
            ClientStart {
                navigation: PageNavigation::Navigate,
                previous_page_end: PreviousPageEnd::Unloaded,
                restart_reason: Some(PageRestartReason::Paired),
            },
        ] {
            assert_eq!(
                ClientStart::try_from(pb::ReportClientStartRequest::from(start)),
                Ok(start)
            );
        }
    }

    #[test]
    fn a_client_start_needs_known_values() {
        let valid = pb::ReportClientStartRequest::from(ClientStart {
            navigation: PageNavigation::BackForward,
            previous_page_end: PreviousPageEnd::None,
            restart_reason: None,
        });
        for (request, field) in [
            (
                pb::ReportClientStartRequest {
                    navigation: 0,
                    ..valid
                },
                "navigation",
            ),
            (
                pb::ReportClientStartRequest {
                    previous_page_end: 99,
                    ..valid
                },
                "previous_page_end",
            ),
            (
                pb::ReportClientStartRequest {
                    restart_reason: Some(0),
                    ..valid
                },
                "restart_reason",
            ),
        ] {
            assert_eq!(
                ClientStart::try_from(request).map_err(DecodeModelError::field),
                Err(field)
            );
        }
    }
}
