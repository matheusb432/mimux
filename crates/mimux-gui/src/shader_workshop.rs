//! The window's shader workshop: a process of its own, `mimux-gui shader-workshop`, with a GL
//! context and no window, that links custom shader programs and draws pictures of shaders, so the
//! window neither waits for the driver's slow links nor draws the pictures. A link holds the
//! driver's locks, which every GL call of its process waits for, so the workshop runs apart from
//! the window rather than on a thread of it. The workshop uses the same driver as the
//! terminal, and the terminal's render thread loads a [program
//! binary](CustomProgramBinary) the workshop linked in a small part of the link's time, when its
//! driver and GPU are the workshop's.
//!
//! The window starts the workshop when it first asks for a job and talks to it from one thread,
//! one job at a time: links first, in the order asked, then pictures, the most recently asked
//! first, keeping at most [`PICTURE_JOBS_MAX`] waiting. A workshop that exits is started again
//! for the next job, at most [`STARTS_MAX`] times; without a GL context, as on a host whose EGL
//! lacks the surfaceless platform, jobs fail with [`WorkshopError::Unavailable`], and the
//! terminal's render thread links them itself.

mod child;
mod protocol;

use std::{
    collections::VecDeque,
    ffi::OsString,
    io::{BufReader, BufWriter},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
};

use mimux_gui::headless_gl::OffscreenPixels;
use mimux_models::ghostty::ShaderPath;
use mimux_terminal_renderer::{opengl::CustomProgramBinary, shadertoy::CustomShader};
use tokio::sync::oneshot;

pub(crate) use self::child::run;
use self::protocol::{Request, Response};
use crate::{gdk_egl, terminal_config::ConfigSource};

/// Pictures waiting at most; asking for more drops the oldest.
const PICTURE_JOBS_MAX: usize = 64;
/// Times the window starts its workshop at most, so one that keeps exiting stops being asked.
const STARTS_MAX: u8 = 3;

/// Why the workshop did not do a job.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum WorkshopError {
    #[error("the shader workshop has no OpenGL context: {0}")]
    Unavailable(String),
    /// The driver rejected the shader, or glslang the file, with the log.
    #[error("the shader was rejected: {0}")]
    Rejected(String),
    /// The workshop failed otherwise, so the terminal's render thread links the shader itself.
    #[error("the shader workshop failed: {0}")]
    Failed(String),
    /// Newer pictures took the job's place, or the window closed.
    #[error("the shader workshop dropped the job")]
    Dropped,
}

/// A shader's picture: premultiplied RGBA8 rows from top to bottom.
pub(crate) type ShaderPicture = OffscreenPixels;

/// The window's end of its workshop; dropping it closes the workshop's input, which ends it once
/// its job does.
pub(crate) struct ShaderWorkshop {
    shared: Arc<Shared>,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

#[derive(Default)]
struct Queue {
    links: VecDeque<LinkJob>,
    pictures: VecDeque<PictureJob>,
    /// Counts the window's configurations, which pictures draw with.
    generation: u64,
    stopped: bool,
}

struct LinkJob {
    glsl: String,
    reply: oneshot::Sender<Result<CustomProgramBinary, WorkshopError>>,
}

struct PictureJob {
    path: ShaderPath,
    generation: u64,
    reply: oneshot::Sender<Result<ShaderPicture, WorkshopError>>,
}

enum Job {
    Link(LinkJob),
    Picture(PictureJob),
}

impl ShaderWorkshop {
    /// A workshop for a window whose configuration loads from `source`, started on its first
    /// job.
    pub(crate) fn new(source: &ConfigSource) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
        });
        let mut arguments = source.workshop_arguments();
        if let Some(node) = gdk_egl::default_drm_node() {
            arguments.extend(["--drm-node".into(), node.path().into()]);
        }
        let thread_shared = Arc::clone(&shared);
        let started = std::thread::Builder::new()
            .name("mimux-gui-shader-workshop".to_owned())
            .spawn(move || serve(&thread_shared, &arguments));
        if let Err(error) = started {
            eprintln!(
                "the shader workshop did not start, so shaders link on the terminal's render thread: {error}"
            );
            shared.lock().stopped = true;
        }
        Self { shared }
    }

    /// Asks the workshop for links from any thread, such as the terminal's render thread, while
    /// the window keeps the workshop.
    pub(crate) fn linker(&self) -> ShaderLinker {
        ShaderLinker {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Draws the shader file at `path` over invented terminal text in the window's configuration
    /// and answers with the picture; a picture asked again replaces its earlier job.
    pub(crate) fn picture(
        &self,
        path: ShaderPath,
    ) -> oneshot::Receiver<Result<ShaderPicture, WorkshopError>> {
        let (reply, answer) = oneshot::channel();
        let mut queue = self.shared.lock();
        if queue.stopped {
            let _ = reply.send(Err(WorkshopError::Dropped));
            return answer;
        }
        if let Some(position) = queue.pictures.iter().position(|job| job.path == path)
            && let Some(replaced) = queue.pictures.remove(position)
        {
            let _ = replaced.reply.send(Err(WorkshopError::Dropped));
        }
        if queue.pictures.len() >= PICTURE_JOBS_MAX
            && let Some(oldest) = queue.pictures.pop_front()
        {
            let _ = oldest.reply.send(Err(WorkshopError::Dropped));
        }
        let generation = queue.generation;
        queue.pictures.push_back(PictureJob {
            path,
            generation,
            reply,
        });
        self.shared.wake.notify_one();
        answer
    }

    /// Draws later pictures in the window's configuration as it reads now.
    pub(crate) fn configuration_changed(&self) {
        self.shared.lock().generation += 1;
    }
}

/// Links custom shader programs in a window's workshop; once the window drops the workshop, every
/// link answers [`WorkshopError::Dropped`].
#[derive(Clone)]
pub(crate) struct ShaderLinker {
    shared: Arc<Shared>,
}

impl ShaderLinker {
    /// Links `shader`'s program and answers with its binary.
    pub(crate) fn link(
        &self,
        shader: &CustomShader,
    ) -> oneshot::Receiver<Result<CustomProgramBinary, WorkshopError>> {
        let (reply, answer) = oneshot::channel();
        let mut queue = self.shared.lock();
        if queue.stopped {
            let _ = reply.send(Err(WorkshopError::Dropped));
        } else {
            queue.links.push_back(LinkJob {
                glsl: shader.glsl().to_owned(),
                reply,
            });
            self.shared.wake.notify_one();
        }
        answer
    }

    /// Drops the links waiting for the workshop whose GLSL `wanted` does not hold, as when the
    /// window asks for other shaders before the workshop reached them.
    pub(crate) fn keep_links(&self, wanted: &[&str]) {
        let mut queue = self.shared.lock();
        let (kept, dropped): (VecDeque<LinkJob>, VecDeque<LinkJob>) =
            std::mem::take(&mut queue.links)
                .into_iter()
                .partition(|job| wanted.contains(&job.glsl.as_str()));
        queue.links = kept;
        for job in dropped {
            let _ = job.reply.send(Err(WorkshopError::Dropped));
        }
    }

    /// Whether both link in the same workshop.
    pub(crate) fn same_workshop(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
}

impl Drop for ShaderWorkshop {
    fn drop(&mut self) {
        let mut queue = self.shared.lock();
        queue.stopped = true;
        queue.links.clear();
        queue.pictures.clear();
        self.shared.wake.notify_one();
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next job, links first; `None` once the window dropped the workshop.
    fn next_job(&self) -> Option<Job> {
        let mut queue = self.lock();
        loop {
            if queue.stopped {
                return None;
            }
            if let Some(job) = queue.links.pop_front() {
                return Some(Job::Link(job));
            }
            if let Some(job) = queue.pictures.pop_back() {
                return Some(Job::Picture(job));
            }
            queue = self
                .wake
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The workshop's process and its pipes.
struct Workshop {
    process: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Drop for Workshop {
    fn drop(&mut self) {
        // Closing its input ends the workshop once its job does; it is reaped then.
        let _ = self.process.try_wait();
    }
}

/// The thread's loop: takes jobs until the window drops the workshop, starting the workshop's
/// process for the first and again after it exits.
fn serve(shared: &Shared, arguments: &[OsString]) {
    let mut workshop: Option<Workshop> = None;
    let mut starts = 0_u8;
    let mut unavailable: Option<String> = None;
    while let Some(job) = shared.next_job() {
        if workshop.is_none() && unavailable.is_none() {
            if starts >= STARTS_MAX {
                unavailable = Some("it exited too often".to_owned());
            } else {
                starts += 1;
                match start(arguments) {
                    Ok(started) => workshop = Some(started),
                    Err(reason) => unavailable = Some(reason),
                }
            }
        }
        let request = match &job {
            Job::Link(job) => Request::Link {
                glsl: job.glsl.clone(),
            },
            Job::Picture(job) => Request::Picture {
                path: PathBuf::from(job.path.as_ref()),
                generation: job.generation,
            },
        };
        let response = match (&mut workshop, &unavailable) {
            (_, Some(reason)) => Response::Unavailable(reason.clone()),
            (Some(started), None) => match exchange(started, &request) {
                Ok(response) => response,
                Err(error) => {
                    workshop = None;
                    Response::Failed(format!("the workshop stopped answering: {error}"))
                }
            },
            (None, None) => Response::Failed("the workshop did not start".to_owned()),
        };
        reply(job, response);
    }
}

fn start(arguments: &[OsString]) -> Result<Workshop, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut command = Command::new(executable);
    mimux_gui::gdk_environment::configure_workshop(&mut command);
    let mut process = command
        .arg("shader-workshop")
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("starting it: {error}"))?;
    let (Some(input), Some(output)) = (process.stdin.take(), process.stdout.take()) else {
        let _ = process.kill();
        return Err("it has no pipes".to_owned());
    };
    let mut workshop = Workshop {
        process,
        input: BufWriter::new(input),
        output: BufReader::new(output),
    };
    match protocol::read_response(&mut workshop.output) {
        Ok(Some(Response::Ready { renderer })) => {
            eprintln!("the shader workshop links custom shaders on {renderer}");
            Ok(workshop)
        }
        Ok(Some(Response::Unavailable(reason))) => Err(reason),
        Ok(_) => Err("it did not say it was ready".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}

fn exchange(workshop: &mut Workshop, request: &Request) -> std::io::Result<Response> {
    protocol::write_request(&mut workshop.input, request)?;
    protocol::read_response(&mut workshop.output)?.ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the workshop exited")
    })
}

fn reply(job: Job, response: Response) {
    let failure = |response: Response| match response {
        Response::Rejected(log) => WorkshopError::Rejected(log),
        Response::Unavailable(reason) => WorkshopError::Unavailable(reason),
        Response::Failed(error) => WorkshopError::Failed(error),
        Response::Ready { .. } | Response::Linked(_) | Response::Drawn(_) => {
            WorkshopError::Failed("the workshop answered another request".to_owned())
        }
    };
    match job {
        Job::Link(job) => {
            let answer = match response {
                Response::Linked(binary) => Ok(binary),
                other => Err(failure(other)),
            };
            let _ = job.reply.send(answer);
        }
        Job::Picture(job) => {
            let answer = match response {
                Response::Drawn(picture) => Ok(picture),
                other => Err(failure(other)),
            };
            let _ = job.reply.send(answer);
        }
    }
}
