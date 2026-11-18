//! Collects confirmation answers through Dialoguer.

use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use dialoguer::{Confirm, console::Term};
use pwf_client::confirmation::{Confirmation, ConfirmationPrompt, ConfirmedRequestError};

use crate::{
    console::Console,
    render::{self, ConfirmationDialog, ConfirmationTheme},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmationAnswer {
    Accepted,
    Declined,
}

impl From<Option<bool>> for ConfirmationAnswer {
    fn from(answer: Option<bool>) -> Self {
        match answer {
            Some(true) => Self::Accepted,
            Some(false) | None => Self::Declined,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmationMode {
    AssumeYes,
    Prompt,
}

pub(crate) struct CliConfirmationClient {
    console: Console,
    mode: ConfirmationMode,
}

impl CliConfirmationClient {
    pub(crate) fn new(console: Console, mode: ConfirmationMode) -> Self {
        Self { console, mode }
    }
}

impl ConfirmationPrompt for CliConfirmationClient {
    type Error = dialoguer::Error;

    fn confirm(
        &self,
        confirmation: &Confirmation,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        let console = self.console;
        let dialog = (self.mode == ConfirmationMode::Prompt)
            .then(|| render::confirmation_dialog(confirmation));
        async move {
            match dialog {
                Some(dialog) => ask_abandonable(console, dialog)
                    .await
                    .map(|answer| answer == ConfirmationAnswer::Accepted),
                None => Ok(true),
            }
        }
    }
}

/// How long an abandoned prompt thread gets to reach the terminal after its last check.
const ABANDONED_PROMPT_SETTLE: Duration = Duration::from_millis(50);

/// Asks on its own thread because Dialoguer blocks on the terminal and cannot be cancelled, while
/// the confirmation stream must stay able to end the wait. Dropping this future abandons the
/// question: the thread stops at its next check, the terminal is restored, and a thread already
/// inside Dialoguer dies with the process.
pub(crate) async fn ask_abandonable(
    console: Console,
    dialog: ConfirmationDialog,
) -> dialoguer::Result<ConfirmationAnswer> {
    let abandoned = Arc::new(AtomicBool::new(false));
    let abandonment = PromptAbandonment::capture(Arc::clone(&abandoned));
    let (reply, answer) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("confirmation-prompt".to_string())
        .spawn(move || {
            let _ = reply.send(console.confirm_unless_abandoned(&dialog, &abandoned));
        })?;
    let answer = answer
        .await
        .map_err(|_| std::io::Error::other("the confirmation prompt stopped without an answer"))?;
    abandonment.disarm();
    answer
}

/// Undoes what an unfinished Dialoguer prompt left on the terminal: raw input and a hidden cursor.
struct PromptAbandonment {
    is_armed: bool,
    abandoned: Arc<AtomicBool>,
    #[cfg(unix)]
    terminal_attributes: Option<libc::termios>,
}

impl PromptAbandonment {
    fn capture(abandoned: Arc<AtomicBool>) -> Self {
        Self {
            is_armed: true,
            abandoned,
            #[cfg(unix)]
            terminal_attributes: stdin_terminal_attributes(),
        }
    }

    /// Leaves the terminal alone: the prompt finished and restored it.
    fn disarm(mut self) {
        self.is_armed = false;
    }

    fn restore_terminal(&self) {
        #[cfg(unix)]
        if let Some(attributes) = &self.terminal_attributes {
            // SAFETY: `attributes` is a valid termios value that `tcgetattr` filled in.
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, attributes) };
        }
        let _ = Term::stderr().show_cursor();
    }
}

impl Drop for PromptAbandonment {
    /// The thread cannot be stopped and may be past its last check, about to hide the cursor and
    /// take raw input, so the terminal is restored again once it has had time to do that. A thread
    /// held off the CPU for longer can still undo this; closing that needs a cancellable prompt.
    fn drop(&mut self) {
        if !self.is_armed {
            return;
        }
        self.abandoned.store(true, Ordering::Release);
        self.restore_terminal();
        std::thread::sleep(ABANDONED_PROMPT_SETTLE);
        self.restore_terminal();
        let _ = Term::stderr().write_line("");
    }
}

#[cfg(unix)]
fn stdin_terminal_attributes() -> Option<libc::termios> {
    let mut attributes = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `tcgetattr` only writes through the pointer, and only a zero return reads it back.
    unsafe {
        (libc::tcgetattr(libc::STDIN_FILENO, attributes.as_mut_ptr()) == 0)
            .then(|| attributes.assume_init())
    }
}

/// Answers `Declined` without touching the terminal once `abandoned`; nobody reads that answer.
pub(crate) fn interact(
    dialog: &ConfirmationDialog,
    color: bool,
    abandoned: &AtomicBool,
) -> dialoguer::Result<ConfirmationAnswer> {
    if abandoned.load(Ordering::Acquire) {
        return Ok(ConfirmationAnswer::Declined);
    }
    let terminal = Term::stderr();
    terminal.write_line(&dialog.render(color, Some(usize::from(terminal.size().1))))?;
    terminal.write_line("")?;
    if abandoned.load(Ordering::Acquire) {
        return Ok(ConfirmationAnswer::Declined);
    }
    #[cfg(unix)]
    let _interrupt_shows_cursor = InterruptShowsCursor::install();
    let theme = ConfirmationTheme::default();
    Confirm::with_theme(&theme)
        .with_prompt(dialog.question)
        .default(dialog.default.accepted())
        .interact_on_opt(&terminal)
        .map(ConfirmationAnswer::from)
}

/// Dialoguer hides the cursor while it asks, and on Ctrl-C raises SIGINT with its default action,
/// which ends this process before anything could show the cursor again.
#[cfg(unix)]
struct InterruptShowsCursor {
    previous: Option<libc::sigaction>,
}

#[cfg(unix)]
impl InterruptShowsCursor {
    /// Leaves an ignored SIGINT ignored, as Dialoguer would then keep running.
    fn install() -> Self {
        let mut previous = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: `sigaction` only reads the action it is given and writes the previous one. The
        // zeroed action is valid: an empty mask and flags, with the handler set just below.
        let previous = unsafe {
            if libc::sigaction(libc::SIGINT, std::ptr::null(), previous.as_mut_ptr()) != 0 {
                return Self { previous: None };
            }
            let previous = previous.assume_init();
            if previous.sa_sigaction == libc::SIG_IGN {
                return Self { previous: None };
            }
            let mut action = std::mem::zeroed::<libc::sigaction>();
            action.sa_sigaction =
                show_cursor_and_reraise as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::sigaction(libc::SIGINT, &raw const action, std::ptr::null_mut());
            previous
        };
        Self {
            previous: Some(previous),
        }
    }
}

#[cfg(unix)]
impl Drop for InterruptShowsCursor {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            // SAFETY: `previous` is the action `sigaction` returned.
            unsafe { libc::sigaction(libc::SIGINT, previous, std::ptr::null_mut()) };
        }
    }
}

/// Ends the process by the same signal, so that callers still see an interrupted exit status.
#[cfg(unix)]
extern "C" fn show_cursor_and_reraise(signal: libc::c_int) {
    const SHOW_CURSOR: &[u8] = b"\x1b[?25h";

    // SAFETY: `write`, `signal`, and `raise` are async-signal-safe, and the buffer is static.
    unsafe {
        libc::write(
            libc::STDERR_FILENO,
            SHOW_CURSOR.as_ptr().cast(),
            SHOW_CURSOR.len(),
        );
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

pub(crate) fn prompt_error(context: &str, source: dialoguer::Error) -> anyhow::Error {
    let detail = source.to_string();
    anyhow::Error::new(source).context(format!("{context} confirmation failed: {detail}"))
}

pub(crate) fn confirmed_request_error(
    error: ConfirmedRequestError<dialoguer::Error>,
    operation_context: &str,
) -> anyhow::Error {
    match error {
        ConfirmedRequestError::Operation(status) => {
            crate::rpc_error(pwf_client::ClientError::Rpc(status))
        }
        ConfirmedRequestError::Unanswered(status) => {
            crate::rpc_error(pwf_client::ClientError::Unanswered(status))
        }
        ConfirmedRequestError::OutcomeUnknown(status) => {
            crate::rpc_error(pwf_client::ClientError::OutcomeUnknown {
                status,
                request_id: None,
            })
        }
        protocol @ ConfirmedRequestError::Protocol(_) => anyhow::anyhow!(protocol.to_string()),
        ConfirmedRequestError::Prompt(source) => prompt_error(operation_context, source),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_is_a_declined_answer() {
        assert_eq!(ConfirmationAnswer::from(None), ConfirmationAnswer::Declined);
    }

    #[test]
    fn an_abandoned_prompt_declines_without_needing_a_terminal() {
        let dialog = render::confirmation_dialog(&Confirmation::DeleteTask(
            pwf_client::pb::DeleteTaskConfirmation::default(),
        ));

        let answer = interact(&dialog, false, &AtomicBool::new(true)).unwrap();

        assert_eq!(answer, ConfirmationAnswer::Declined);
    }
}
