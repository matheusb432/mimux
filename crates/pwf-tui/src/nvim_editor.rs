//! Embeds the user's Neovim in a pane through `nvim --embed` and the line-grid UI protocol.
//!
//! One resident instance serves every inline edit, so the user's configuration loads once.

mod screen;

use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use rmpv::Value;
pub(super) use screen::{CursorShape, CursorStyle, NvimScreen};
use tokio::{
    io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _},
    process::{Child, ChildStdin, ChildStdout},
    sync::mpsc,
    task::JoinHandle,
};

const NVIM_PROGRAM: &str = "nvim";
const DONE_NOTIFICATION: &str = "inline_edit_done";
/// Opens the record and maps normal-mode Ctrl-q to save it, report the edit done, and release its
/// buffers and language servers while the instance waits for the next record.
const OPEN_RECORD_LUA: &str = r#"
local path, done_method = ...
vim.cmd.edit(vim.fn.fnameescape(path))
vim.keymap.set("n", "<C-q>", function()
  local saved, message = pcall(vim.cmd, "silent update")
  if not saved then
    vim.api.nvim_echo({ { message, "ErrorMsg" } }, true, {})
    return
  end
  for _, channel in ipairs(vim.api.nvim_list_chans()) do
    if channel.stream == "stdio" and channel.mode == "rpc" then
      vim.rpcnotify(channel.id, done_method)
    end
  end
  vim.cmd("silent! %bwipeout")
  for _, client in ipairs(vim.lsp.get_clients()) do
    client:stop(1000)
  end
end, { buffer = 0, desc = "Save and return to the record list" })
"#;
const REQUEST: u64 = 0;
const RESPONSE: u64 = 1;
const NOTIFICATION: u64 = 2;
const MESSAGE_BYTES_MAX: usize = 16 * 1024 * 1024;
const READ_CHUNK_BYTES: usize = 64 * 1024;
const INPUT_MESSAGES_MAX: usize = 256;
const EVENTS_MAX: usize = 4;
const EXIT_WAIT: Duration = Duration::from_secs(5);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(1);

pub(super) enum NvimEvent {
    Redraw,
    Error(String),
    /// The user saved the record and left it; the instance stays running.
    Done,
    Exited {
        error: Option<String>,
    },
}

pub(super) enum NvimInput {
    Key(KeyEvent),
    Paste(String),
    /// Grid-relative pointer position.
    Mouse {
        kind: MouseEventKind,
        modifiers: KeyModifiers,
        row: u16,
        column: u16,
    },
}

pub(super) struct NvimEditor {
    screen: Arc<Mutex<NvimScreen>>,
    input: mpsc::Sender<Vec<u8>>,
    events: mpsc::Receiver<NvimEvent>,
    attached_size: Option<(u16, u16)>,
    /// A record to open once the UI attaches, so that the user's configuration applies to it.
    pending_open: Option<PathBuf>,
    /// Whether the instance has drawn a frame, which shows that it started successfully.
    pub drawn: bool,
    pub cursor_style_applied: Option<CursorStyle>,
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
}

impl Drop for NvimEditor {
    fn drop(&mut self) {
        // The reader owns the child, which is killed when the reader is dropped.
        self.reader.abort();
        self.writer.abort();
    }
}

impl NvimEditor {
    /// Starts Neovim; it loads the user's configuration once the first resize attaches.
    pub fn spawn() -> Result<Self> {
        let mut child = tokio::process::Command::new(NVIM_PROGRAM)
            .arg("--embed")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("Cannot start nvim for inline editing")?;
        let stdin = child.stdin.take().context("nvim has no input pipe.")?;
        let stdout = child.stdout.take().context("nvim has no output pipe.")?;
        let screen = Arc::new(Mutex::new(NvimScreen::new()));
        let (input, input_messages) = mpsc::channel(INPUT_MESSAGES_MAX);
        let (events_sender, events) = mpsc::channel(EVENTS_MAX);
        Ok(Self {
            screen: screen.clone(),
            input: input.clone(),
            events,
            attached_size: None,
            pending_open: None,
            drawn: false,
            cursor_style_applied: None,
            reader: tokio::spawn(follow(child, stdout, screen, input, events_sender)),
            writer: tokio::spawn(write_messages(stdin, input_messages)),
        })
    }

    pub fn screen(&self) -> Arc<Mutex<NvimScreen>> {
        self.screen.clone()
    }

    pub async fn next_event(&mut self) -> NvimEvent {
        let event = self.events.recv().await.unwrap_or(NvimEvent::Exited {
            error: Some("nvim stopped without reporting its exit.".into()),
        });
        self.drawn |= matches!(event, NvimEvent::Redraw);
        event
    }

    pub fn open(&mut self, path: &Path) -> Result<()> {
        if self.attached_size.is_none() {
            self.pending_open = Some(path.to_path_buf());
            return Ok(());
        }
        let path = path
            .to_str()
            .context("nvim cannot open a record path that is not UTF-8.")?;
        self.notify(
            "nvim_exec_lua",
            vec![
                Value::from(OPEN_RECORD_LUA),
                Value::Array(vec![Value::from(path), Value::from(DONE_NOTIFICATION)]),
            ],
        )
    }

    /// Asks Neovim to quit, killing it if it has not exited within a second.
    pub async fn shutdown(mut self) {
        if self
            .notify("nvim_command", vec![Value::from("qall!")])
            .is_ok()
        {
            let _ = tokio::time::timeout(SHUTDOWN_WAIT, self.exited()).await;
        }
    }

    async fn exited(&mut self) {
        while !matches!(self.next_event().await, NvimEvent::Exited { .. }) {}
    }

    /// Attaches the UI at the first nonempty size and resizes it afterwards.
    pub fn resize(&mut self, width: u16, height: u16) -> Result<()> {
        if width == 0 || height == 0 || self.attached_size == Some((width, height)) {
            return Ok(());
        }
        let mut params = vec![Value::from(width), Value::from(height)];
        let method = if self.attached_size.is_some() {
            "nvim_ui_try_resize"
        } else {
            params.push(Value::Map(vec![
                (Value::from("ext_linegrid"), Value::from(true)),
                (Value::from("rgb"), Value::from(true)),
            ]));
            "nvim_ui_attach"
        };
        self.notify(method, params)?;
        self.attached_size = Some((width, height));
        match self.pending_open.take() {
            Some(path) => self.open(&path),
            None => Ok(()),
        }
    }

    pub fn send(&self, input: NvimInput) -> Result<()> {
        match input {
            NvimInput::Key(key) => key_notation(key).map_or(Ok(()), |keys| {
                self.notify("nvim_input", vec![Value::from(keys)])
            }),
            NvimInput::Paste(text) => self.notify(
                "nvim_paste",
                vec![Value::from(text), Value::from(true), Value::from(-1)],
            ),
            NvimInput::Mouse {
                kind,
                modifiers,
                row,
                column,
            } => mouse_notation(kind).map_or(Ok(()), |(button, action)| {
                self.notify(
                    "nvim_input_mouse",
                    vec![
                        Value::from(button),
                        Value::from(action),
                        Value::from(mouse_modifiers(modifiers)),
                        Value::from(0),
                        Value::from(row),
                        Value::from(column),
                    ],
                )
            }),
        }
    }

    fn notify(&self, method: &str, params: Vec<Value>) -> Result<()> {
        let message = encode(&Value::Array(vec![
            Value::from(NOTIFICATION),
            Value::from(method),
            Value::Array(params),
        ]))?;
        self.input.try_send(message).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => {
                anyhow!("nvim is not reading input; the last input was dropped.")
            }
            mpsc::error::TrySendError::Closed(_) => anyhow!("nvim has stopped."),
        })
    }
}

fn encode(message: &Value) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    rmpv::encode::write_value(&mut bytes, message)?;
    Ok(bytes)
}

async fn write_messages(mut stdin: ChildStdin, mut messages: mpsc::Receiver<Vec<u8>>) {
    while let Some(message) = messages.recv().await {
        if stdin.write_all(&message).await.is_err() {
            return;
        }
    }
}

async fn follow(
    mut child: Child,
    stdout: ChildStdout,
    screen: Arc<Mutex<NvimScreen>>,
    input: mpsc::Sender<Vec<u8>>,
    events: mpsc::Sender<NvimEvent>,
) {
    let read_error = follow_redraws(stdout, &screen, &input, &events).await.err();
    if read_error.is_some() {
        let _ = child.start_kill();
    }
    let error = match (
        read_error,
        tokio::time::timeout(EXIT_WAIT, child.wait()).await,
    ) {
        (Some(error), _) => Some(format!("{error:#}")),
        (None, Ok(Ok(status))) if status.success() => None,
        (None, Ok(Ok(status))) => Some(format!("nvim exited with {status}.")),
        (None, Ok(Err(error))) => Some(format!("Cannot wait for nvim: {error}.")),
        (None, Err(_)) => Some("nvim closed its UI channel without exiting; stopped it.".into()),
    };
    let _ = events.send(NvimEvent::Exited { error }).await;
}

async fn follow_redraws(
    mut stdout: impl AsyncRead + Unpin,
    screen: &Mutex<NvimScreen>,
    input: &mpsc::Sender<Vec<u8>>,
    events: &mpsc::Sender<NvimEvent>,
) -> Result<()> {
    let mut buffer = Vec::new();
    while let Some(message) = read_message(&mut stdout, &mut buffer).await? {
        let Some(fields) = message.as_array() else {
            continue;
        };
        match (fields.first().and_then(Value::as_u64), fields.get(1)) {
            (Some(NOTIFICATION), Some(method)) if method.as_str() == Some(DONE_NOTIFICATION) => {
                let _ = events.send(NvimEvent::Done).await;
            }
            (Some(NOTIFICATION), Some(method)) => apply_notification(
                method.as_str(),
                fields.get(2).and_then(Value::as_array),
                screen,
                events,
            ),
            // A blocking `rpcrequest` to this UI would otherwise hang the editor.
            (Some(REQUEST), Some(id)) => {
                let response = encode(&Value::Array(vec![
                    Value::from(RESPONSE),
                    id.clone(),
                    Value::from("this terminal UI answers no requests"),
                    Value::Nil,
                ]))?;
                let _ = input.send(response).await;
            }
            _ => {}
        }
    }
    Ok(())
}

fn apply_notification(
    method: Option<&str>,
    params: Option<&Vec<Value>>,
    screen: &Mutex<NvimScreen>,
    events: &mpsc::Sender<NvimEvent>,
) {
    match (method, params) {
        (Some("redraw"), Some(batches)) => {
            let flushed = screen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .apply_redraw(batches);
            if flushed {
                // A full queue already holds a pending redraw.
                let _ = events.try_send(NvimEvent::Redraw);
            }
        }
        (Some("nvim_error_event"), Some(params)) => {
            let message = params.get(1).and_then(Value::as_str).unwrap_or("unknown");
            let _ = events.try_send(NvimEvent::Error(format!("nvim: {message}")));
        }
        _ => {}
    }
}

/// Returns the next complete message, or `None` when the output ends between messages.
async fn read_message(
    output: &mut (impl AsyncRead + Unpin),
    buffer: &mut Vec<u8>,
) -> Result<Option<Value>> {
    loop {
        if !buffer.is_empty() {
            let mut cursor = io::Cursor::new(buffer.as_slice());
            match rmpv::decode::read_value(&mut cursor) {
                Ok(message) => {
                    let consumed = usize::try_from(cursor.position()).unwrap_or(buffer.len());
                    anyhow::ensure!(
                        consumed <= MESSAGE_BYTES_MAX,
                        "nvim sent a message larger than {MESSAGE_BYTES_MAX} bytes"
                    );
                    buffer.drain(..consumed);
                    return Ok(Some(message));
                }
                Err(
                    rmpv::decode::Error::InvalidMarkerRead(error)
                    | rmpv::decode::Error::InvalidDataRead(error),
                ) if error.kind() == io::ErrorKind::UnexpectedEof => {}
                Err(error) => return Err(error).context("nvim sent malformed MessagePack"),
            }
        }
        anyhow::ensure!(
            buffer.len() < MESSAGE_BYTES_MAX,
            "nvim sent a message larger than {MESSAGE_BYTES_MAX} bytes"
        );
        buffer.reserve(READ_CHUNK_BYTES);
        let read_bytes_max = MESSAGE_BYTES_MAX + 1 - buffer.len();
        if (&mut *output)
            .take(read_bytes_max as u64)
            .read_buf(buffer)
            .await
            .context("Cannot read from nvim")?
            == 0
        {
            anyhow::ensure!(
                buffer.is_empty(),
                "nvim closed its UI channel inside a message"
            );
            return Ok(None);
        }
    }
}

/// Translates a key into Neovim's `<C-x>` notation for `nvim_input`.
fn key_notation(key: KeyEvent) -> Option<String> {
    let modifiers = key.modifiers;
    let mut shift = modifiers.contains(KeyModifiers::SHIFT);
    let name: Cow<'static, str> = match key.code {
        KeyCode::Char(character) => {
            if !modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            {
                return Some(match character {
                    '<' => "<lt>".into(),
                    _ => character.to_string(),
                });
            }
            // Ctrl chords ignore letter case, so a shifted letter keeps Shift explicit.
            shift = (shift && character.is_alphabetic()) || character.is_uppercase();
            match character {
                '<' => "lt".into(),
                ' ' => "Space".into(),
                _ if shift => character.to_lowercase().collect::<String>().into(),
                _ => character.to_string().into(),
            }
        }
        KeyCode::Enter => "CR".into(),
        KeyCode::Esc => "Esc".into(),
        KeyCode::Backspace => "BS".into(),
        KeyCode::Tab => "Tab".into(),
        KeyCode::BackTab => {
            shift = true;
            "Tab".into()
        }
        KeyCode::Delete => "Del".into(),
        KeyCode::Insert => "Insert".into(),
        KeyCode::Home => "Home".into(),
        KeyCode::End => "End".into(),
        KeyCode::PageUp => "PageUp".into(),
        KeyCode::PageDown => "PageDown".into(),
        KeyCode::Up => "Up".into(),
        KeyCode::Down => "Down".into(),
        KeyCode::Left => "Left".into(),
        KeyCode::Right => "Right".into(),
        KeyCode::F(number) => format!("F{number}").into(),
        _ => return None,
    };
    let mut notation = String::from("<");
    for (enabled, prefix) in [
        (modifiers.contains(KeyModifiers::CONTROL), "C-"),
        (shift, "S-"),
        (modifiers.contains(KeyModifiers::ALT), "M-"),
        (modifiers.contains(KeyModifiers::SUPER), "D-"),
    ] {
        if enabled {
            notation.push_str(prefix);
        }
    }
    notation.push_str(&name);
    notation.push('>');
    Some(notation)
}

fn mouse_notation(kind: MouseEventKind) -> Option<(&'static str, &'static str)> {
    let button = |button| match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
    };
    Some(match kind {
        MouseEventKind::Down(pressed) => (button(pressed), "press"),
        MouseEventKind::Up(released) => (button(released), "release"),
        MouseEventKind::Drag(dragged) => (button(dragged), "drag"),
        MouseEventKind::ScrollUp => ("wheel", "up"),
        MouseEventKind::ScrollDown => ("wheel", "down"),
        MouseEventKind::ScrollLeft => ("wheel", "left"),
        MouseEventKind::ScrollRight => ("wheel", "right"),
        MouseEventKind::Moved => return None,
    })
}

fn mouse_modifiers(modifiers: KeyModifiers) -> String {
    [
        (KeyModifiers::CONTROL, 'C'),
        (KeyModifiers::SHIFT, 'S'),
        (KeyModifiers::ALT, 'A'),
    ]
    .into_iter()
    .filter(|(modifier, _)| modifiers.contains(*modifier))
    .map(|(_, name)| name)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Option<String> {
        key_notation(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn keys_use_neovim_notation_with_explicit_chords() {
        for (code, modifiers, expected) in [
            (KeyCode::Char('a'), KeyModifiers::NONE, "a"),
            (KeyCode::Char('A'), KeyModifiers::SHIFT, "A"),
            (KeyCode::Char('<'), KeyModifiers::SHIFT, "<lt>"),
            (KeyCode::Char(' '), KeyModifiers::NONE, " "),
            (KeyCode::Char('c'), KeyModifiers::CONTROL, "<C-c>"),
            (KeyCode::Char('q'), KeyModifiers::CONTROL, "<C-q>"),
            (
                KeyCode::Char('a'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                "<C-S-a>",
            ),
            (KeyCode::Char('/'), KeyModifiers::CONTROL, "<C-/>"),
            (KeyCode::Char(' '), KeyModifiers::CONTROL, "<C-Space>"),
            (KeyCode::Char('A'), KeyModifiers::ALT, "<S-M-a>"),
            (KeyCode::Char('m'), KeyModifiers::CONTROL, "<C-m>"),
            (KeyCode::Enter, KeyModifiers::NONE, "<CR>"),
            (KeyCode::Esc, KeyModifiers::NONE, "<Esc>"),
            (KeyCode::Backspace, KeyModifiers::CONTROL, "<C-BS>"),
            (KeyCode::BackTab, KeyModifiers::SHIFT, "<S-Tab>"),
            (KeyCode::Up, KeyModifiers::SHIFT, "<S-Up>"),
            (KeyCode::F(5), KeyModifiers::NONE, "<F5>"),
        ] {
            assert_eq!(key(code, modifiers).as_deref(), Some(expected));
        }
        assert_eq!(key(KeyCode::CapsLock, KeyModifiers::NONE), None);
    }

    #[test]
    fn mouse_input_names_buttons_actions_and_modifiers() {
        assert_eq!(
            mouse_notation(MouseEventKind::Drag(MouseButton::Left)),
            Some(("left", "drag"))
        );
        assert_eq!(
            mouse_notation(MouseEventKind::ScrollDown),
            Some(("wheel", "down"))
        );
        assert_eq!(mouse_notation(MouseEventKind::Moved), None);
        assert_eq!(
            mouse_modifiers(KeyModifiers::CONTROL | KeyModifiers::ALT),
            "CA"
        );
    }

    #[tokio::test]
    async fn oversized_complete_messages_are_rejected() {
        let message = encode(&Value::Binary(vec![0; MESSAGE_BYTES_MAX - 4])).unwrap();
        assert_eq!(message.len(), MESSAGE_BYTES_MAX + 1);
        let mut output = message.as_slice();
        let mut buffer = Vec::with_capacity(message.len());

        let error = read_message(&mut output, &mut buffer)
            .await
            .map(|_| ())
            .unwrap_err();

        assert!(error.to_string().contains("message larger than"));
        assert!(buffer.len() <= MESSAGE_BYTES_MAX + 1);
    }

    #[tokio::test]
    async fn the_message_limit_allows_a_full_message_and_the_next_message() {
        let mut messages = encode(&Value::Binary(vec![0; MESSAGE_BYTES_MAX - 5])).unwrap();
        assert_eq!(messages.len(), MESSAGE_BYTES_MAX);
        messages.push(0xc0);
        let mut output = messages.as_slice();
        let mut buffer = Vec::with_capacity(messages.len());

        let message = read_message(&mut output, &mut buffer).await.unwrap();
        assert!(
            matches!(message, Some(Value::Binary(bytes)) if bytes.len() == MESSAGE_BYTES_MAX - 5)
        );
        assert!(matches!(
            read_message(&mut output, &mut buffer).await.unwrap(),
            Some(Value::Nil)
        ));
        assert!(
            read_message(&mut output, &mut buffer)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn messages_split_across_reads_arrive_whole_and_truncation_fails() {
        let first = encode(&Value::Array(vec![
            Value::from(NOTIFICATION),
            Value::from("redraw"),
            Value::Array(vec![Value::from("x".repeat(100_000))]),
        ]))
        .unwrap();
        let second = encode(&Value::Array(vec![Value::from(RESPONSE)])).unwrap();
        let (head, tail) = first.split_at(first.len() / 2);
        let rest = [tail, second.as_slice()].concat();
        let mut output = head.chain(rest.as_slice());
        let mut buffer = Vec::new();
        let message = read_message(&mut output, &mut buffer)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.as_array().unwrap()[1].as_str(), Some("redraw"));
        assert!(
            read_message(&mut output, &mut buffer)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            read_message(&mut output, &mut buffer)
                .await
                .unwrap()
                .is_none()
        );

        let mut truncated = &first[..first.len() - 1];
        assert!(read_message(&mut truncated, &mut Vec::new()).await.is_err());
    }

    #[tokio::test]
    async fn redraws_and_finished_edits_signal_the_runtime_and_requests_receive_errors() {
        let mut stream = encode(&Value::Array(vec![
            Value::from(NOTIFICATION),
            Value::from("redraw"),
            Value::Array(vec![
                Value::Array(vec![
                    Value::from("grid_resize"),
                    Value::Array(vec![Value::from(1), Value::from(3), Value::from(1)]),
                ]),
                Value::Array(vec![Value::from("flush"), Value::Array(Vec::new())]),
            ]),
        ]))
        .unwrap();
        stream.extend(
            encode(&Value::Array(vec![
                Value::from(NOTIFICATION),
                Value::from(DONE_NOTIFICATION),
                Value::Array(Vec::new()),
            ]))
            .unwrap(),
        );
        stream.extend(
            encode(&Value::Array(vec![
                Value::from(REQUEST),
                Value::from(9),
                Value::from("pwf_question"),
                Value::Array(Vec::new()),
            ]))
            .unwrap(),
        );
        let screen = Mutex::new(NvimScreen::new());
        let (input, mut sent) = mpsc::channel(1);
        let (events, mut received) = mpsc::channel(EVENTS_MAX);
        follow_redraws(stream.as_slice(), &screen, &input, &events)
            .await
            .unwrap();
        assert!(matches!(received.try_recv(), Ok(NvimEvent::Redraw)));
        assert!(matches!(received.try_recv(), Ok(NvimEvent::Done)));
        assert_eq!(screen.lock().unwrap().size(), (3, 1));
        let response = rmpv::decode::read_value(&mut sent.try_recv().unwrap().as_slice()).unwrap();
        assert_eq!(
            response.as_array().unwrap()[..2],
            [Value::from(RESPONSE), Value::from(9)]
        );
    }
}
