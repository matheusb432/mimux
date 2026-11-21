//! `pwf session`'s dispatcher: picks one session's tasks among the open tasks of the working
//! directory's project, or the default scope, and hands them back to the CLI, which dispatches
//! them as it does task IDs given on its command line.

mod backend;
mod choices;
mod picker;

use std::{io, time::Duration};

use anyhow::{Context as _, Result};
use crossterm::event::{Event, EventStream};
use futures::StreamExt as _;
use pwf_client::{pb, session_dispatcher_state::SessionDispatcherState};
use pwf_models::session::{
    SessionTaskIds,
    options::{SessionChoices, SessionOptions},
};
use tokio::{
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, sleep_until},
};

pub(crate) use self::{
    choices::TypedChoice,
    picker::{ChoiceTarget, Listing, MouseTarget, Picker, PlanOutcome, PlanWarning},
};
use self::{
    choices::{Choices, EarlierValues, starting_choices},
    picker::{Notice, PickerExit},
};
use crate::{
    runtime::{FRAME_INTERVAL, TerminalSession},
    view,
};

/// Lets a burst of highlight moves pass before planning what Enter would start.
const PLAN_DELAY: Duration = Duration::from_millis(150);

/// What `pwf session` was given besides task IDs, and what it offers.
pub struct SessionDispatchOptions {
    pub options: SessionOptions,
    /// Where the choices start: what the command line chose.
    pub choices: SessionChoices,
    /// Whether Enter plans the session rather than starting it.
    pub dry_run: bool,
}

/// The session Enter picks: its tasks, in the order they were marked, and its choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionDispatch {
    pub task_ids: SessionTaskIds,
    pub choices: SessionChoices,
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

/// Runs until Enter picks the session to dispatch, returning it, or Esc leaves, returning
/// `None`; the terminal is restored either way before it returns.
/// The binary edge must verify that stdin and stdout are interactive terminals first.
pub async fn run(options: SessionDispatchOptions) -> Result<Option<SessionDispatch>> {
    let directory = std::env::current_dir().context("Cannot read the working directory.")?;
    let state_path = SessionDispatcherState::path();
    let (state, state_error) = match state_path.as_deref().map(SessionDispatcherState::load_from) {
        Some(Ok(state)) => (state, None),
        Some(Err(error)) => (SessionDispatcherState::default(), Some(error)),
        None => (SessionDispatcherState::default(), None),
    };
    let start = starting_choices(&options.options, options.choices, state.last_dispatch());
    let earlier = EarlierValues {
        models: state.model_recents().to_vec(),
        prompts: state.prompt_recents().to_vec(),
    };
    let dry_run = options.dry_run;
    let mut picker = Picker::new(
        Choices::new(options.options, start, earlier),
        dry_run,
        std::env::home_dir(),
    );
    if let Some(error) = state_error {
        picker.notice = Some(Notice {
            text: format!("{:#}", anyhow::Error::from(error)),
            alert: true,
        });
    }
    let mut workers = Workers {
        load: Some(tokio::spawn(backend::load(directory))),
        plan: None,
    };
    let (plans, mut planned) = mpsc::channel::<(SessionDispatch, PlanOutcome)>(4);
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
            Some((session, outcome)) = planned.recv() => {
                redraw = true;
                picker.planned(&session, outcome);
                None
            }
            () = sleep_until(plan_due.unwrap_or_else(Instant::now)), if plan_due.is_some() => {
                plan_due = None;
                if let Some(plan) = &picker.plan {
                    let session = SessionDispatch {
                        task_ids: plan.task_ids.clone(),
                        choices: plan.choices.clone(),
                    };
                    let request = pb::SessionRequest::from_choices(&session.task_ids, &session.choices);
                    let plans = plans.clone();
                    workers.plan = Some(tokio::spawn(async move {
                        let outcome = backend::plan(request).await;
                        let _ = plans.send((session, outcome)).await;
                    }));
                }
                None
            }
            () = sleep_until(frame_next), if redraw => None,
        };
        if let Some(exit) = exit {
            drop(terminal);
            return Ok(finish(exit, state, state_path.filter(|_| !dry_run)));
        }
        if picker.plan_wanted().is_some() {
            if let Some(worker) = workers.plan.take() {
                worker.abort();
            }
            plan_due = Some(Instant::now() + PLAN_DELAY);
        }
    }
}

/// The session to dispatch, if any, after recording its choices at `state_path`, which the next
/// dispatcher starts from; a failure to record only warns, since the session starts either way.
fn finish(
    exit: PickerExit,
    mut state: SessionDispatcherState,
    state_path: Option<std::path::PathBuf>,
) -> Option<SessionDispatch> {
    let PickerExit::Dispatch(session) = exit else {
        return None;
    };
    if let Some(path) = state_path {
        state.remember(&session.choices);
        if let Err(error) = state.store_to(&path) {
            eprintln!("warning: {:#}", anyhow::Error::from(error));
        }
    }
    Some(session)
}
