//! Answers one request another machine's server relays over SSH, through this machine's server,
//! for this machine's files, sessions, and agent threads.

use std::io::Read as _;

use clap::Args;
use mimux_client::request;
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::{
    host_forward::{HostForwardMethod, encode_host_forward_reply},
    pb::{self, list_directory_request},
};
use prost::Message as _;
use tokio::io::AsyncWriteExt as _;
use tonic::Status;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

/// Bounds a relayed request, which carries a path, a terminal row, a page token, a thread, or
/// terminal input.
const REQUEST_BYTES_MAX: u64 = 1024 * 1024;

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    /// The request's method; standard input holds the request as one encoded protobuf message.
    method: HostForwardMethod,
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let mut encoded = Vec::new();
    std::io::stdin()
        .lock()
        .take(REQUEST_BYTES_MAX + 1)
        .read_to_end(&mut encoded)
        .map_err(|error| Error::Unexpected(format!("reading the request failed: {error}")))?;
    let client = rpc::connect(port).await?;
    let answer = async {
        match arguments.method {
            HostForwardMethod::ResolveTerminalPath => {
                let forwarded = local_request::<pb::ResolveTerminalPathRequest>(&encoded)?;
                let response = client
                    .terminal_sessions()
                    .resolve_terminal_path(request(forwarded))
                    .await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::ReadFile => {
                let forwarded = local_request::<pb::ReadFileRequest>(&encoded)?;
                let response = client.files().read_file(request(forwarded)).await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::ListDirectory => {
                let forwarded = local_request::<pb::ListDirectoryRequest>(&encoded)?;
                let response = client.files().list_directory(request(forwarded)).await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::ResumeAgentThread => {
                let forwarded = local_request::<pb::ResumeAgentThreadRequest>(&encoded)?;
                let response = client
                    .agents()
                    .resume_agent_thread(request(forwarded))
                    .await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::ListTerminalPanes => {
                let forwarded = local_request::<pb::ListTerminalPanesRequest>(&encoded)?;
                let response = client
                    .terminal_sessions()
                    .list_terminal_panes(request(forwarded))
                    .await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::CaptureTerminalSession => {
                let forwarded = local_request::<pb::CaptureTerminalSessionRequest>(&encoded)?;
                let response = client
                    .terminal_sessions()
                    .capture_terminal_session(request(forwarded))
                    .await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::SendTerminalInput => {
                let forwarded = local_request::<pb::SendTerminalInputRequest>(&encoded)?;
                let response = client
                    .terminal_sessions()
                    .send_terminal_input(request(forwarded))
                    .await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::RunTerminalCommand => {
                let forwarded = local_request::<pb::RunTerminalCommandRequest>(&encoded)?;
                let response = client
                    .terminal_sessions()
                    .run_terminal_command(request(forwarded))
                    .await?;
                Ok(response.into_inner().encode_to_vec())
            }
            HostForwardMethod::EnsureTerminalToolSession => {
                let forwarded = local_request::<pb::EnsureTerminalToolSessionRequest>(&encoded)?;
                let response = client
                    .terminal_sessions()
                    .ensure_terminal_tool_session(request(forwarded))
                    .await?;
                Ok(response.into_inner().encode_to_vec())
            }
        }
    }
    .await;
    let reply = match answer {
        Ok(response) => encode_host_forward_reply(Ok(response)),
        Err(status) => encode_host_forward_reply(Err(&status)),
    };
    let mut output = tokio::io::stdout();
    let written = async {
        output.write_all(&reply).await?;
        output.flush().await
    };
    written
        .await
        .map_err(|error| Error::Unexpected(format!("writing the reply failed: {error}")))?;
    Ok(Outcome {
        code: ExitCode::Success,
        stdout: String::new(),
        stderr: String::new(),
    })
}

/// A request a host's Mimux answers for another machine.
trait ForwardedRequest: prost::Message + Default {
    /// Whether the request names a host, which would relay it again.
    fn names_host(&self) -> bool;
}

impl ForwardedRequest for pb::ResolveTerminalPathRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::ReadFileRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::ResumeAgentThreadRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::ListTerminalPanesRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::CaptureTerminalSessionRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::SendTerminalInputRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::RunTerminalCommandRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::EnsureTerminalToolSessionRequest {
    fn names_host(&self) -> bool {
        self.host.is_some()
    }
}

impl ForwardedRequest for pb::ListDirectoryRequest {
    fn names_host(&self) -> bool {
        matches!(
            &self.target,
            Some(list_directory_request::Target::TerminalSession(directory))
                if directory.host.is_some()
        )
    }
}

/// Decodes a relayed request, which must name this machine's files and sessions.
fn local_request<Request: ForwardedRequest>(encoded: &[u8]) -> Result<Request, Status> {
    if u64::try_from(encoded.len()).unwrap_or(u64::MAX) > REQUEST_BYTES_MAX {
        return Err(Status::invalid_argument(format!(
            "a forwarded request has at most {REQUEST_BYTES_MAX} bytes"
        )));
    }
    let request = Request::decode(encoded)
        .map_err(|_| Status::invalid_argument("the forwarded request is malformed"))?;
    if request.names_host() {
        return Err(Status::invalid_argument(
            "a forwarded request cannot name another host",
        ));
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relayed_requests_must_be_small_well_formed_and_for_this_machine() {
        let directory = |host: Option<&str>| pb::ListDirectoryRequest {
            target: Some(list_directory_request::Target::TerminalSession(
                pb::TerminalSessionDirectory {
                    session_name: "work".to_owned(),
                    host: host.map(str::to_owned),
                    path: "/work".to_owned(),
                },
            )),
            ..pb::ListDirectoryRequest::default()
        };
        assert_eq!(
            local_request::<pb::ListDirectoryRequest>(&directory(None).encode_to_vec()).unwrap(),
            directory(None)
        );
        let refusals = [
            directory(Some("notebook")).encode_to_vec(),
            b"\xff".to_vec(),
            vec![0; usize::try_from(REQUEST_BYTES_MAX).unwrap() + 1],
        ];
        for encoded in refusals {
            assert_eq!(
                local_request::<pb::ListDirectoryRequest>(&encoded)
                    .unwrap_err()
                    .code(),
                tonic::Code::InvalidArgument
            );
        }
    }
}
