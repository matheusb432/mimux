use std::time::Duration;

use gtl_wire::{
    proto::terminal_diff::{
        SnapshotDecoder, encode_read_terminal_diff,
        overview::{decode_overview, encode_read_terminal_overview},
    },
    terminal_diff::{
        MESSAGE_BYTES_MAX, ReadTerminalDiff, SnapshotError, TerminalDiff,
        overview::{OVERVIEW_BYTES_MAX, ReadTerminalOverview, TerminalOverview},
    },
    v1,
};

use crate::{ClientError, GtlClient};

pub mod pages;

#[derive(Debug, thiserror::Error)]
pub enum TerminalDiffError {
    #[error("Selection is too large to copy (64 KiB maximum); select a smaller range")]
    SelectionTooLarge,
    #[error("{0}")]
    Request(#[from] ClientError),
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
}

impl GtlClient {
    /// Reads one comparison's commits and changed files with line counts, without diff text.
    pub async fn read_terminal_overview(
        &self,
        request: &ReadTerminalOverview,
    ) -> Result<TerminalOverview, TerminalDiffError> {
        let mut client =
            v1::terminal_diff_service_client::TerminalDiffServiceClient::new(self.channel.clone())
                .max_encoding_message_size(super::MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(OVERVIEW_BYTES_MAX);
        let mut request = tonic::Request::new(encode_read_terminal_overview(request));
        request.set_timeout(Duration::from_secs(120));
        let operation = client.read_terminal_overview(request);
        let response = tokio::time::timeout(Duration::from_secs(120), operation)
            .await
            .map_err(|_| {
                ClientError::from(tonic::Status::deadline_exceeded(
                    "terminal overview timed out",
                ))
            })?
            .map_err(ClientError::from)?;
        Ok(decode_overview(response.into_inner())?)
    }

    pub async fn read_terminal_diff(
        &self,
        request: &ReadTerminalDiff,
    ) -> Result<TerminalDiff, TerminalDiffError> {
        let mut client =
            v1::terminal_diff_service_client::TerminalDiffServiceClient::new(self.channel.clone())
                .max_encoding_message_size(super::MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MESSAGE_BYTES_MAX);
        let mut request = tonic::Request::new(encode_read_terminal_diff(request));
        request.set_timeout(Duration::from_secs(120));
        let operation = async {
            let mut stream = client
                .read_terminal_diff(request)
                .await
                .map_err(ClientError::from)?
                .into_inner();
            let mut decoder = SnapshotDecoder::default();
            while let Some(message) = stream.message().await.map_err(ClientError::from)? {
                decoder.accept(message)?;
            }
            Ok(decoder.finish()?)
        };
        tokio::time::timeout(Duration::from_secs(120), operation)
            .await
            .map_err(|_| {
                ClientError::from(tonic::Status::deadline_exceeded("terminal diff timed out"))
            })?
    }
}
