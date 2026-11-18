use std::io::Write as _;

use clap::Args;
use pwf_client::{
    change::TaskChangeOrigin,
    task::{ChangeSeq, TaskChange, TaskChangeEvent, TaskClient},
};

#[derive(Args, Debug)]
pub struct Arguments {
    /// Replay retained changes after this sequence first; omit to start at the newest change.
    #[arg(long, value_name = "SEQ")]
    after: Option<u64>,
    /// Print one JSON object per change.
    #[arg(long)]
    json: bool,
}

/// Prints changes as they arrive until the stream fails or stdout closes.
pub(super) async fn run(arguments: &Arguments, client: &TaskClient) -> anyhow::Result<String> {
    let mut stream = client
        .watch_task_changes(arguments.after.map(ChangeSeq::new))
        .await
        .map_err(crate::rpc_error)?;
    loop {
        match stream.next().await.map_err(crate::rpc_error)? {
            Some(TaskChangeEvent::Changes(changes)) => {
                let mut stdout = std::io::stdout().lock();
                let written = changes
                    .iter()
                    .try_for_each(|change| writeln!(stdout, "{}", render(change, arguments.json)))
                    .and_then(|()| stdout.flush());
                match written {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {
                        return Ok(String::new());
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Some(TaskChangeEvent::Heartbeat { .. }) => {}
            None => {
                return Err(anyhow::Error::new(crate::error::ServerUnreachable::new(
                    "pwf-server ended the change stream",
                )));
            }
        }
    }
}

fn render(change: &TaskChange, json: bool) -> String {
    let (origin, box_name, request_id) = match &change.origin {
        TaskChangeOrigin::Request {
            box_name,
            request_id,
        } => (
            "request",
            box_name.as_ref().map(AsRef::as_ref),
            request_id.as_ref().map(AsRef::as_ref),
        ),
        TaskChangeOrigin::File => ("file", None, None),
    };
    let status = change.status.map(pwf_models::task::TaskStatus::as_str);
    if json {
        return serde_json::json!({
            "seq": change.seq.get(),
            "task_id": change.task_id.as_ref(),
            "kind": change.kind.as_str(),
            "status": status,
            "revision": change.revision.as_ref().map(AsRef::<str>::as_ref),
            "origin": origin,
            "box_name": box_name,
            "request_id": request_id,
            "recorded_at": change.recorded_at.as_ref(),
        })
        .to_string();
    }
    let mut line = format!(
        "{} {} {} {} {origin}",
        change.seq,
        change.kind.as_str(),
        change.task_id,
        status.unwrap_or("-"),
    );
    if let Some(box_name) = box_name {
        line.push(' ');
        line.push_str(box_name);
    }
    line
}
