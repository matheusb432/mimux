//! `pwf session`'s dispatcher: picks one session's tasks among the open tasks of the working
//! directory's project, or the default scope, and hands them back to the CLI, which dispatches
//! them as it does task IDs given on its command line.

mod backend;
mod picker;

use std::{io, time::Duration};

use anyhow::{Context as _, Result};
use crossterm::event::{Event, EventStream};
use futures::StreamExt as _;
use pwf_client::pb;
use pwf_models::session::SessionTaskIds;
use tokio::{
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, sleep_until},
};

use self::picker::PickerExit;
pub(crate) use self::picker::{Listing, MouseTarget, Picker, PlanOutcome, PlanWarning};
use crate::{
    runtime::{FRAME_INTERVAL, TerminalSession},
    view,
};

/// Lets a burst of highlight moves pass before planning what Enter would start.
const PLAN_DELAY: Duration = Duration::from_millis(150);

/// What `pwf session` was given besides task IDs.
pub struct SessionDispatchOptions {
    /// The request each selection is planned with, its task IDs left empty.
    pub request: pb::SessionRequest,
    /// The options of the command Enter runs, quoted for a shell, which the command line shows
    /// after the task IDs.
    pub command_line_options: String,
}

/// Aborts the dispatcher's reads when it ends.
#[derive(Default)]
struct Workers {
    load: Option<JoinHandle<Result<crate::backend::OpenTasks, String>>>,
    plan: Option<JoinHandle<()>>,
}

impl Drop for Workers {
    fn drop(&mut self) {
        for worker in [
            self.load.as_ref().map(JoinHandle::abort_handle),
            self.plan.as_ref().map(JoinHandle::abort_handle),
        ]
        .into_iter()
        .flatten()
        {
            worker.abort();
        }
    }
}

/// Runs until Enter picks the tasks to dispatch, returning them, or Esc leaves, returning
/// `None`; the terminal is restored either way before it returns.
/// The binary edge must verify that stdin and stdout are interactive terminals first.
pub async fn run(options: SessionDispatchOptions) -> Result<Option<SessionTaskIds>> {
    let directory = std::env::current_dir().context("Cannot read the working directory.")?;
    let mut picker = Picker::new(options.command_line_options, std::env::home_dir());
    let mut workers = Workers {
        load: Some(tokio::spawn(backend::load(directory))),
        plan: None,
    };
    let (plans, mut planned) = mpsc::channel::<(SessionTaskIds, PlanOutcome)>(4);
    let mut terminal = TerminalSession::new()?;
    let mut input = EventStream::new();
    let mut plan_due = None;
    let mut redraw = true;
    let mut frame_next = Instant::now();
    loop {
        if redraw && Instant::now() >= frame_next {
            terminal.draw(|frame| view::session_dispatcher::render(frame, &mut picker))?;
            frame_next = Instant::now() + FRAME_INTERVAL;
            redraw = false;
        }
        let exit = tokio::select! {
            event = input.next() => match event {
                Some(Ok(Event::Key(key))) => { redraw = true; picker.handle_key(key) }
                Some(Ok(Event::Paste(text))) => { redraw = true; picker.paste(&text); None }
                Some(Ok(Event::Mouse(mouse))) => { redraw = true; picker.handle_mouse(mouse) }
                Some(Ok(Event::Resize(..) | Event::FocusGained)) => { redraw = true; None }
                Some(Ok(_)) => None,
                Some(Err(error)) => return Err(error.into()),
                None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Terminal input closed.").into()),
            },
            loaded = async { workers.load.as_mut()?.await.ok() }, if workers.load.is_some() => {
                workers.load = None;
                redraw = true;
                picker.loaded(loaded.unwrap_or_else(|| Err("Listing the open tasks failed.".into())));
                None
            }
            Some((task_ids, outcome)) = planned.recv() => {
                redraw = true;
                picker.planned(&task_ids, outcome);
                None
            }
            () = sleep_until(plan_due.unwrap_or_else(Instant::now)), if plan_due.is_some() => {
                plan_due = None;
                if let Some(plan) = &picker.plan {
                    let task_ids = plan.task_ids.clone();
                    let mut request = options.request.clone();
                    request.task_ids = task_ids.iter().map(ToString::to_string).collect();
                    let plans = plans.clone();
                    workers.plan = Some(tokio::spawn(async move {
                        let outcome = backend::plan(request).await;
                        let _ = plans.send((task_ids, outcome)).await;
                    }));
                }
                None
            }
            () = sleep_until(frame_next), if redraw => None,
        };
        if let Some(exit) = exit {
            drop(terminal);
            return Ok(match exit {
                PickerExit::Dispatch(task_ids) => Some(task_ids),
                PickerExit::Leave => None,
            });
        }
        if picker.plan_wanted().is_some() {
            if let Some(worker) = workers.plan.take() {
                worker.abort();
            }
            plan_due = Some(Instant::now() + PLAN_DELAY);
        }
    }
}
