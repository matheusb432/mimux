//! Requests one machine's server relays through `mimux forward` to another host's server, which
//! answers them for its own files and sessions, and the replies that command prints.

use prost::Message as _;
use thiserror::Error;

use crate::pb::{HostForwardReply, HostForwardStatus, host_forward_reply};

/// The requests a host's Mimux answers for another machine, named as `mimux forward` takes them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostForwardMethod {
    ResolveTerminalPath,
    ReadFile,
    ListDirectory,
    ResumeAgentThread,
    ListTerminalPanes,
    CaptureTerminalSession,
    SendTerminalInput,
    RunTerminalCommand,
    EnsureTerminalToolSession,
}

impl HostForwardMethod {
    const ALL: [Self; 9] = [
        Self::ResolveTerminalPath,
        Self::ReadFile,
        Self::ListDirectory,
        Self::ResumeAgentThread,
        Self::ListTerminalPanes,
        Self::CaptureTerminalSession,
        Self::SendTerminalInput,
        Self::RunTerminalCommand,
        Self::EnsureTerminalToolSession,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ResolveTerminalPath => "resolve-terminal-path",
            Self::ReadFile => "read-file",
            Self::ListDirectory => "list-directory",
            Self::ResumeAgentThread => "resume-agent-thread",
            Self::ListTerminalPanes => "list-terminal-panes",
            Self::CaptureTerminalSession => "capture-terminal-session",
            Self::SendTerminalInput => "send-terminal-input",
            Self::RunTerminalCommand => "run-terminal-command",
            Self::EnsureTerminalToolSession => "ensure-terminal-tool-session",
        }
    }
}

impl std::str::FromStr for HostForwardMethod {
    type Err = HostForwardMethodError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|method| method.as_str() == name)
            .ok_or(HostForwardMethodError)
    }
}

#[derive(Debug, Error)]
#[error(
    "expected resolve-terminal-path, read-file, list-directory, resume-agent-thread, \
     list-terminal-panes, capture-terminal-session, send-terminal-input, run-terminal-command, or \
     ensure-terminal-tool-session"
)]
pub struct HostForwardMethodError;

/// Encodes what a forwarded request's server answered: its encoded response, or its status with
/// the details clients decode reasons from.
#[must_use]
pub fn encode_host_forward_reply(answer: Result<Vec<u8>, &tonic::Status>) -> Vec<u8> {
    let reply = match answer {
        Ok(response) => host_forward_reply::Reply::Response(response),
        Err(status) => host_forward_reply::Reply::Status(HostForwardStatus {
            code: i32::from(status.code()),
            message: status.message().to_owned(),
            details: status.details().to_vec(),
        }),
    };
    HostForwardReply { reply: Some(reply) }.encode_to_vec()
}

/// Decodes a forwarded request's reply into the response, or the status, its host's server
/// answered.
///
/// # Errors
///
/// Returns an error when `reply` is not a reply carrying a `Response` or a status.
pub fn decode_host_forward_reply<Response: prost::Message + Default>(
    reply: &[u8],
) -> Result<Result<Response, tonic::Status>, HostForwardReplyError> {
    match HostForwardReply::decode(reply)?.reply {
        Some(host_forward_reply::Reply::Response(response)) => {
            Ok(Ok(Response::decode(response.as_slice())?))
        }
        Some(host_forward_reply::Reply::Status(status)) => Ok(Err(tonic::Status::with_details(
            tonic::Code::from_i32(status.code),
            status.message,
            status.details.into(),
        ))),
        None => Err(HostForwardReplyError::Empty),
    }
}

#[derive(Debug, Error)]
pub enum HostForwardReplyError {
    #[error("the reply is not a forwarded reply")]
    Malformed(#[from] prost::DecodeError),
    #[error("the reply carries neither a response nor a status")]
    Empty,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::{ErrorDetail, ErrorReason, ReadFileResponse};

    #[test]
    fn responses_and_statuses_with_their_details_survive_the_round_trip() {
        let response = ReadFileResponse {
            content_type: "text/plain".to_owned(),
            data: b"hello".to_vec(),
            ..ReadFileResponse::default()
        };
        let relayed = decode_host_forward_reply::<ReadFileResponse>(&encode_host_forward_reply(
            Ok(response.encode_to_vec()),
        ))
        .unwrap()
        .unwrap();
        assert_eq!(relayed, response);

        let detail = ErrorDetail {
            reason: ErrorReason::NotFound.into(),
            path: Some("/srv/a.md".to_owned()),
            ..ErrorDetail::default()
        };
        let status = tonic::Status::with_details(
            tonic::Code::NotFound,
            "no such file",
            detail.encode_to_vec().into(),
        );
        let relayed =
            decode_host_forward_reply::<ReadFileResponse>(&encode_host_forward_reply(Err(&status)))
                .unwrap()
                .unwrap_err();
        assert_eq!(relayed.code(), tonic::Code::NotFound);
        assert_eq!(relayed.message(), "no such file");
        assert_eq!(relayed.details(), status.details());
    }

    #[test]
    fn methods_parse_from_their_names() {
        for method in HostForwardMethod::ALL {
            assert_eq!(
                method.as_str().parse::<HostForwardMethod>().unwrap(),
                method
            );
        }
        assert!("upload-file".parse::<HostForwardMethod>().is_err());
    }
}
