//! `mimux ask context`: the `UserPromptSubmit` hook of the Ask window's conversations, which hands
//! Claude Code what the user viewed when they last summoned the conversation, once per change and
//! once per conversation.

use std::{
    ffi::OsString,
    fs::File,
    io::{self, IsTerminal as _, Read as _, Write as _},
    path::{Path, PathBuf},
};

use clap::{Args, Subcommand};
use mimux_models::{agents::AgentConversationId, ask::ASK_CONTEXT_FILE_VARIABLE};
use mimux_wire::{
    agents::claude_hook::{
        ClaudePromptContext, ClaudePromptHook, ClaudePromptOrigin, decode_prompt_hook,
    },
    ask::{ASK_CONTEXT_POINTER_BYTES_MAX, AskContextPointer},
};

use crate::output::{ExitCode, Outcome};

/// Names the record of the conversation last handed the pointer and the pointer as it was then,
/// beside the pointer.
const SENT_SUFFIX: &str = ".sent";

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: AskCommand,
}

#[derive(Debug, Subcommand)]
enum AskCommand {
    /// Print the context the Ask window points its conversation at, the file
    /// `MIMUX_ASK_CONTEXT_FILE` names, as Claude Code's `UserPromptSubmit` hook output when it
    /// changed since the last prompt or the prompt belongs to another conversation, which the
    /// `session_id` of the hook input on standard input names; without a readable input it prints
    /// the context on every prompt. Prints nothing for the code output Claude Code's Code Mode
    /// hands Claude through the same hook, or without the variable or the file, and names an
    /// unreadable or invalid file on standard error; it exits successfully in each case, so the
    /// prompt goes ahead.
    Context,
}

#[derive(Debug, thiserror::Error)]
enum AskContextError {
    #[error("reading `{}` failed: {error}", path.display())]
    Unreadable { path: PathBuf, error: io::Error },
    #[error("`{}` is not an Ask context pointer: {error}", path.display())]
    Invalid {
        path: PathBuf,
        error: serde_json::Error,
    },
    #[error("encoding the hook output failed: {0}")]
    Unencodable(serde_json::Error),
}

pub(crate) fn run(arguments: &Arguments) -> Outcome {
    match arguments.command {
        AskCommand::Context => context(std::env::var_os(ASK_CONTEXT_FILE_VARIABLE)),
    }
}

/// The prompt the hook input on standard input names, `None` when standard input is a terminal or
/// holds no hook input.
fn prompt_hook() -> Option<ClaudePromptHook> {
    let input = io::stdin();
    if input.is_terminal() {
        return None;
    }
    decode_prompt_hook(input.lock()).ok()
}

fn context(pointer: Option<OsString>) -> Outcome {
    let Some(pointer) = pointer.filter(|path| !path.is_empty()).map(PathBuf::from) else {
        return Outcome::silent();
    };
    let hook = prompt_hook();
    if hook
        .as_ref()
        .is_some_and(|hook| hook.origin == ClaudePromptOrigin::CodeOutput)
    {
        return Outcome::silent();
    }
    let conversation = hook.map(|hook| hook.conversation);
    let mut sent = pointer.clone().into_os_string();
    sent.push(SENT_SUFFIX);
    let sent = PathBuf::from(sent);
    match changed_context(&pointer, &sent, conversation.as_ref()) {
        Ok(None) => Outcome::silent(),
        Ok(Some(Handoff { output, record })) => {
            let recorded = record.map_or(Ok(()), |record| write_replacing(&sent, &record));
            let stderr = match recorded {
                Ok(()) => String::new(),
                Err(error) => format!(
                    "mimux ask context: recording `{}` failed: {error}; the next prompt hands the \
                     context again\n",
                    sent.display()
                ),
            };
            Outcome {
                code: ExitCode::Success,
                stdout: format!("{output}\n"),
                stderr,
            }
        }
        Err(error) => Outcome {
            code: ExitCode::Success,
            stdout: String::new(),
            stderr: format!("mimux ask context: {error}\n"),
        },
    }
}

/// The context to hand Claude Code.
struct Handoff {
    /// The hook output.
    output: String,
    /// What `.sent` records once the output is handed, absent for an unknown conversation.
    record: Option<Vec<u8>>,
}

/// The handoff of the pointer at `pointer` to `conversation`; none when the pointer is missing or
/// `sent` records handing these bytes to `conversation`. An unknown conversation is handed the
/// context on every prompt.
fn changed_context(
    pointer: &Path,
    sent: &Path,
    conversation: Option<&AgentConversationId>,
) -> Result<Option<Handoff>, AskContextError> {
    let Some(bytes) = read_bounded(pointer)? else {
        return Ok(None);
    };
    let record = conversation.map(|conversation| sent_record(conversation, &bytes));
    if let Some(record) = &record
        && records(sent, record)?
    {
        return Ok(None);
    }
    let decoded: AskContextPointer =
        serde_json::from_slice(&bytes).map_err(|error| AskContextError::Invalid {
            path: pointer.to_owned(),
            error,
        })?;
    let output = serde_json::to_string(&ClaudePromptContext::new(&context_text(&decoded)))
        .map_err(AskContextError::Unencodable)?;
    Ok(Some(Handoff { output, record }))
}

/// The conversation handed `pointer` on its own line, then the pointer's bytes.
fn sent_record(conversation: &AgentConversationId, pointer: &[u8]) -> Vec<u8> {
    let mut record = format!("{conversation}\n").into_bytes();
    record.extend_from_slice(pointer);
    record
}

fn context_text(pointer: &AskContextPointer) -> String {
    let project = match &pointer.project {
        Some(project) => format!(
            "The project in view is {} ({}) at {}.",
            project.name, project.id, project.path
        ),
        None => "No project is in view.".to_owned(),
    };
    let session = match (&pointer.viewed_session, &pointer.host) {
        (Some(session), Some(host)) => {
            format!("The user summoned you while viewing session {session} on host {host}.")
        }
        (Some(session), None) => {
            format!("The user summoned you while viewing session {session} on this machine.")
        }
        (None, _) => "The user summoned you without a mimux session in view.".to_owned(),
    };
    format!("{project} {session}")
}

/// Whether the file at `sent` holds `record`, reading no more than one byte past it, since
/// `.sent` outgrows the pointer by the conversation's line.
fn records(sent: &Path, record: &[u8]) -> Result<bool, AskContextError> {
    let file = match File::open(sent) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(AskContextError::Unreadable {
                path: sent.to_owned(),
                error,
            });
        }
    };
    let mut bytes = Vec::with_capacity(record.len() + 1);
    file.take(
        u64::try_from(record.len())
            .unwrap_or(u64::MAX)
            .saturating_add(1),
    )
    .read_to_end(&mut bytes)
    .map_err(|error| AskContextError::Unreadable {
        path: sent.to_owned(),
        error,
    })?;
    Ok(bytes == record)
}

/// The file's bytes, or `None` when it is missing.
fn read_bounded(path: &Path) -> Result<Option<Vec<u8>>, AskContextError> {
    let unreadable = |error| AskContextError::Unreadable {
        path: path.to_owned(),
        error,
    };
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unreadable(error)),
    };
    let mut bytes = Vec::new();
    file.take(ASK_CONTEXT_POINTER_BYTES_MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > ASK_CONTEXT_POINTER_BYTES_MAX {
        return Err(unreadable(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("larger than {ASK_CONTEXT_POINTER_BYTES_MAX} bytes"),
        )));
    }
    Ok(Some(bytes))
}

/// Replaces the file at `path` whole, through a staging file beside it.
fn write_replacing(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut staging = tempfile::NamedTempFile::new_in(directory)?;
    staging.write_all(bytes)?;
    staging.persist(path).map_err(|error| error.error)?;
    Ok(())
}
