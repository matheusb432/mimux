//! Short `hc connect` sessions on herdr-core's API, for what `hc` commands leave out: full
//! terminal records, terminals started with variables of their own, and literal text typed
//! without Enter.
//!
//! Text goes through the API's framed mode: the session attaches to the terminal as a viewer
//! back from a dropped line, which sets no size until it is active, and writes the text as
//! automatic input, which hc neither counts as a person's typing nor lets lead the terminal's
//! size.

use std::time::Duration;

use anyhow::Context as _;
use serde_json::{Value, json};
use tokio::{
    io::{
        AsyncBufRead, AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWrite,
        AsyncWriteExt as _, BufReader,
    },
    process::{Child, ChildStdin},
};

use super::{
    HerdrCore,
    frame::{FRAME_HEADER_BYTES, FrameChannel, FrameHeader, FrameKind, encode_frame},
};
use crate::{
    child_process_log::{ChildProcessVerbosity, run_logged_output_with_input_within},
    multiplexer::{
        driver::MultiplexerDriver as _, output_failure, server_start::MultiplexerServerStart,
    },
};

/// Bounds the whole session, from starting `hc connect` to its exit.
const CONNECTION_DURATION_MAX: Duration = Duration::from_secs(5);
/// Bounds one reply line, such as a listing of every terminal of this core and of the machines
/// it added.
const REPLY_LINE_BYTES_MAX: u64 = 16 * 1024 * 1024;
/// The one call of a session that makes a single call.
const SINGLE_CALL_ID: u64 = 1;
const HELLO_ID: u64 = 1;
const SIZE_ID: u64 = 2;
const ATTACH_ID: u64 = 3;
const CONFIRM_ID: u64 = 4;

impl HerdrCore {
    fn connect(&self) -> anyhow::Result<Child> {
        let mut command = tokio::process::Command::from(self.command(None));
        command
            .arg("connect")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        command.spawn().context("starting hc connect")
    }

    /// Calls the API's `method` and returns its result.
    pub(super) async fn call_api(&self, method: &str, params: &Value) -> anyhow::Result<Value> {
        let mut child = self.connect()?;
        let answered = tokio::time::timeout(
            CONNECTION_DURATION_MAX,
            call_once(&mut child, method, params),
        )
        .await
        .map_err(|_| anyhow::anyhow!("hc connect did not answer in time"))
        .and_then(|answered| answered);
        if answered.is_err() {
            let _ = child.start_kill();
        }
        answered.with_context(|| format!("calling herdr-core's {method}"))
    }

    /// Calls the API's `method` as [`call_api`](Self::call_api) does, blocking the calling
    /// thread, through an `hc connect` that `server_start` runs when given.
    pub(super) fn call_api_blocking(
        &self,
        server_start: Option<MultiplexerServerStart>,
        method: &str,
        params: &Value,
    ) -> anyhow::Result<Value> {
        let mut command = self.command(server_start);
        command.arg("connect");
        let output = run_logged_output_with_input_within(
            &mut command,
            [request(SINGLE_CALL_ID, method, params).as_slice(), b"\n"].concat(),
            ChildProcessVerbosity::Info,
            CONNECTION_DURATION_MAX,
        )
        .with_context(|| format!("calling herdr-core's {method}"))?;
        let reply = output
            .stdout
            .split(|byte| *byte == b'\n')
            .next()
            .unwrap_or_default();
        anyhow::ensure!(
            !reply.is_empty(),
            "{}",
            output_failure(Self::LABEL, &format!("answer {method}"), &output)
        );
        result(&serde_json::from_slice(reply)?, SINGLE_CALL_ID)
            .cloned()
            .with_context(|| format!("calling herdr-core's {method}"))
    }

    /// Types `text` into `terminal`, a name or an address such as `t7`, as its program reads
    /// keyboard input, without pressing Enter; returns once the core has taken it.
    pub(super) async fn type_text(&self, terminal: &str, text: &str) -> anyhow::Result<()> {
        let mut child = self.connect()?;
        let typed = tokio::time::timeout(
            CONNECTION_DURATION_MAX,
            type_through(&mut child, terminal, text),
        )
        .await
        .map_err(|_| anyhow::anyhow!("hc connect did not finish typing in time"))
        .and_then(|typed| typed);
        if typed.is_err() {
            let _ = child.start_kill();
        }
        typed.with_context(|| format!("typing text into herdr-core terminal {terminal}"))
    }
}

/// Calls `method` in the API's line mode, where each request and reply is one JSON line.
async fn call_once(child: &mut Child, method: &str, params: &Value) -> anyhow::Result<Value> {
    let mut input = child.stdin.take().context("hc connect has no input")?;
    let mut output = BufReader::new(child.stdout.take().context("hc connect has no output")?);
    let answer = line_call(&mut input, &mut output, SINGLE_CALL_ID, method, params).await?;
    drop(input);
    child.wait().await?;
    Ok(answer)
}

/// Calls `method` on a connection in the API's line mode, as `hc connect` and the core's socket
/// speak it, and returns its result.
pub(super) async fn line_call(
    input: &mut (impl AsyncWrite + Unpin),
    output: &mut (impl AsyncBufRead + Unpin),
    id: u64,
    method: &str,
    params: &Value,
) -> anyhow::Result<Value> {
    input
        .write_all(&[request(id, method, params).as_slice(), b"\n"].concat())
        .await?;
    let mut line = Vec::new();
    output
        .take(REPLY_LINE_BYTES_MAX)
        .read_until(b'\n', &mut line)
        .await?;
    anyhow::ensure!(
        line.ends_with(b"\n"),
        "herdr-core ended or overran its reply line"
    );
    result(&serde_json::from_slice(&line)?, id).cloned()
}

async fn type_through(child: &mut Child, terminal: &str, text: &str) -> anyhow::Result<()> {
    let mut input = child.stdin.take().context("hc connect has no input")?;
    let mut output = BufReader::new(child.stdout.take().context("hc connect has no output")?);

    let hello = line_call(
        &mut input,
        &mut output,
        HELLO_ID,
        "hello",
        &json!({ "framed": true }),
    )
    .await?;
    anyhow::ensure!(
        hello["framed"] == true,
        "herdr-core did not switch the connection to frames"
    );

    call(
        &mut input,
        SIZE_ID,
        "terminal.get",
        &json!({ "terminal": terminal }),
    )
    .await?;
    let record = reply(&mut output, SIZE_ID).await?;
    // The size the terminal has now, so the attachment changes nothing should it lead.
    let (columns, rows) = (record["cols"].clone(), record["rows"].clone());
    call(
        &mut input,
        ATTACH_ID,
        "terminal.attach",
        &json!({ "terminal": terminal, "cols": columns, "rows": rows, "resumed": true }),
    )
    .await?;
    let attachment = reply(&mut output, ATTACH_ID).await?;
    anyhow::ensure!(
        attachment["automatic_input"] == true,
        "this herdr-core takes no automatic input"
    );
    let channel = FrameChannel::from_reply(&attachment)
        .context("herdr-core attached without naming a channel")?;
    write_frame(
        &mut input,
        channel,
        FrameKind::AutomaticInput,
        text.as_bytes(),
    )
    .await?;
    write_frame(&mut input, channel, FrameKind::Close, &[]).await?;
    // The core reads frames in order, so its answer to a later call means it took the text.
    call(
        &mut input,
        CONFIRM_ID,
        "terminal.get",
        &json!({ "terminal": terminal }),
    )
    .await?;
    reply(&mut output, CONFIRM_ID).await?;
    drop(input);
    child.wait().await?;
    Ok(())
}

/// One JSON-RPC request.
pub(super) fn request(id: u64, method: &str, params: &Value) -> Vec<u8> {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
        .to_string()
        .into_bytes()
}

async fn call(input: &mut ChildStdin, id: u64, method: &str, params: &Value) -> anyhow::Result<()> {
    write_frame(
        input,
        FrameChannel::CONTROL,
        FrameKind::Data,
        &request(id, method, params),
    )
    .await
}

async fn write_frame(
    input: &mut ChildStdin,
    channel: FrameChannel,
    kind: FrameKind,
    payload: &[u8],
) -> anyhow::Result<()> {
    input
        .write_all(&encode_frame(channel, kind, payload)?)
        .await?;
    input.flush().await?;
    Ok(())
}

/// Reads frames until the reply to call `id`, skipping the attachment's screen and other
/// replies, and returns its result.
async fn reply(output: &mut (impl AsyncRead + Unpin), id: u64) -> anyhow::Result<Value> {
    loop {
        let mut header = [0_u8; FRAME_HEADER_BYTES];
        output
            .read_exact(&mut header)
            .await
            .context("herdr-core ended the connection before replying")?;
        let header = FrameHeader::decode(header)?;
        let mut payload = vec![0; header.payload_bytes];
        output.read_exact(&mut payload).await?;
        if header.channel != FrameChannel::CONTROL || header.kind != FrameKind::Data {
            continue;
        }
        let message: Value = serde_json::from_slice(&payload)?;
        if message["id"] == id {
            return result(&message, id).cloned();
        }
    }
}

/// The result of reply `id`, or the failure herdr-core reported instead.
pub(super) fn result(message: &Value, id: u64) -> anyhow::Result<&Value> {
    anyhow::ensure!(message["id"] == id, "herdr-core answered another call");
    if let Some(error) = message.get("error") {
        let detail = error["message"]
            .as_str()
            .unwrap_or("an unexplained failure");
        anyhow::bail!("herdr-core refused: {detail}");
    }
    message
        .get("result")
        .context("herdr-core replied without a result")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn replies_skip_other_channels_and_calls_and_carry_refusals() {
        let stream_channel = FrameChannel::from_reply(&json!({ "channel": 1 })).unwrap();
        let frame = |channel: FrameChannel, payload: &[u8]| {
            encode_frame(channel, FrameKind::Data, payload).unwrap()
        };
        let control = FrameChannel::CONTROL;
        let stream = [
            frame(stream_channel, b"\x1b[2Jscreen"),
            frame(control, br#"{"id":2,"result":{"cols":80}}"#),
            frame(control, br#"{"id":3,"result":{"channel":1}}"#),
            frame(
                control,
                br#"{"id":4,"error":{"code":-32000,"message":"t9 has finished"}}"#,
            ),
        ]
        .concat();
        let mut output = stream.as_slice();

        assert_eq!(reply(&mut output, 3).await.unwrap()["channel"], 1);
        let refusal = reply(&mut output, 4).await.unwrap_err().to_string();
        assert!(refusal.contains("t9 has finished"), "{refusal}");
        assert!(reply(&mut output, 5).await.is_err());
    }
}
