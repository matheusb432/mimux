//! The spool `mimux agents report` appends reports to while its server is down, which the server
//! replays when it starts: each record is a big-endian `u32` length and an encoded
//! `ReportAgentEventRequest`.

use prost::Message as _;
use thiserror::Error;

use crate::{grpc::agents::AgentReportRequest, pb};

/// The spool's file name, beside the server's database and host credential.
pub const AGENT_REPORT_SPOOL_FILE_NAME: &str = "agent-reports.spool";
/// Bounds the spool; reports past it are refused until a server replays it.
pub const AGENT_REPORT_SPOOL_BYTES_MAX: u64 = 4 * 1024 * 1024;
/// Bounds one record, far above a report's encoding, so a damaged length cannot claim the spool.
pub const AGENT_REPORT_SPOOL_RECORD_BYTES_MAX: usize = 256 * 1024;
const RECORD_LENGTH_BYTES: usize = 4;

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the report's encoding exceeds the spool's record bound")]
pub struct SpooledReportTooLarge;

/// One report as a spool record.
pub fn encode_spooled_report(
    request: &AgentReportRequest,
) -> Result<Vec<u8>, SpooledReportTooLarge> {
    let encoded = pb::ReportAgentEventRequest::from(request).encode_to_vec();
    if encoded.len() > AGENT_REPORT_SPOOL_RECORD_BYTES_MAX {
        return Err(SpooledReportTooLarge);
    }
    let length = u32::try_from(encoded.len()).map_err(|_| SpooledReportTooLarge)?;
    let mut record = Vec::with_capacity(RECORD_LENGTH_BYTES + encoded.len());
    record.extend_from_slice(&length.to_be_bytes());
    record.extend(encoded);
    Ok(record)
}

/// The reports a spool holds, in the order they were appended.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct SpooledReports {
    pub reports: Vec<AgentReportRequest>,
    /// Whole records that hold no report this version reads.
    pub undecodable: usize,
    /// The bytes after the last whole record: an append cut short, or a damaged length.
    pub torn_bytes: usize,
}

#[must_use]
pub fn decode_spooled_reports(mut spool: &[u8]) -> SpooledReports {
    let mut decoded = SpooledReports::default();
    while !spool.is_empty() {
        let Some((length, rest)) = spool.split_first_chunk::<RECORD_LENGTH_BYTES>() else {
            break;
        };
        let length = usize::try_from(u32::from_be_bytes(*length)).unwrap_or(usize::MAX);
        if length > AGENT_REPORT_SPOOL_RECORD_BYTES_MAX || length > rest.len() {
            break;
        }
        let (record, rest) = rest.split_at(length);
        match pb::ReportAgentEventRequest::decode(record)
            .ok()
            .and_then(|request| AgentReportRequest::try_from(request).ok())
        {
            Some(report) => decoded.reports.push(report),
            None => decoded.undecodable += 1,
        }
        spool = rest;
    }
    decoded.torn_bytes = spool.len();
    decoded
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{
            AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentSubagentId,
            AgentTaskIds, AgentThreadKey, AgentTime,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;
    use crate::agents::session_environment::AgentReportPanes;

    fn request(at: i64, event: AgentEvent) -> AgentReportRequest {
        AgentReport {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("main".to_owned()).unwrap(),
            },
            pane: AgentReportPanes::tmux(
                "/tmp/tmux-1000/default".to_owned(),
                TerminalPaneId::new(3),
            ),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        }
    }

    #[test]
    fn appended_records_replay_in_order_and_a_torn_or_unreadable_one_is_set_aside() {
        let first = request(1, AgentEvent::PromptSubmitted);
        let second = request(
            2,
            AgentEvent::SubagentStopped(AgentSubagentId::try_new("a".to_owned()).unwrap()),
        );
        let mut spool = encode_spooled_report(&first).unwrap();
        spool.extend([0, 0, 0, 2, 0xff, 0xff]);
        spool.extend(encode_spooled_report(&second).unwrap());
        let torn = encode_spooled_report(&first).unwrap();
        spool.extend(&torn[..torn.len() - 1]);

        let decoded = decode_spooled_reports(&spool);
        assert_eq!(decoded.reports, [first, second]);
        assert_eq!(decoded.undecodable, 1);
        assert_eq!(decoded.torn_bytes, torn.len() - 1);
        assert_eq!(decode_spooled_reports(&[0, 0]).torn_bytes, 2);
    }

    #[test]
    fn a_length_past_the_record_bound_ends_the_spool_rather_than_claim_it() {
        let mut spool = (u32::MAX).to_be_bytes().to_vec();
        spool.extend(encode_spooled_report(&request(1, AgentEvent::Idle)).unwrap());
        let decoded = decode_spooled_reports(&spool);
        assert_eq!(decoded.reports, []);
        assert_eq!(decoded.torn_bytes, spool.len());
    }
}
