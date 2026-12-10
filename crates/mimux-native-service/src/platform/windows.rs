use std::{
    os::windows::ffi::OsStrExt as _,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, VARIANT_FALSE, VARIANT_TRUE},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            TaskScheduler::{
                IAction, IExecAction, ILogonTrigger, IRegisteredTask, ITaskDefinition, ITaskFolder,
                ITaskService, TASK_ACTION_EXEC, TASK_CREATE_OR_UPDATE, TASK_INSTANCES_IGNORE_NEW,
                TASK_LOGON_INTERACTIVE_TOKEN, TASK_RUNLEVEL_LUA, TASK_STATE_QUEUED,
                TASK_STATE_RUNNING, TASK_TRIGGER_LOGON, TaskScheduler,
            },
            Variant::VARIANT,
        },
    },
    core::{BSTR, HRESULT, Interface as _},
};

use crate::{Error, ServiceStatus};

const TASK_NAME: &str = "Mimux Server";
// Priority 5 gives the server and its child shells the normal process class.
const NORMAL_TASK_PRIORITY: i32 = 5;

/// The installed Mimux scheduled task and the arguments needed to register it.
#[derive(Clone, Debug)]
pub struct MimuxService {
    server: PathBuf,
    port: u16,
}

impl MimuxService {
    /// What registers the service, as a report names it.
    pub const REGISTRATION: &str = "Task Scheduler task `Mimux Server`";

    #[must_use]
    pub fn new(server: impl Into<PathBuf>, port: u16) -> Self {
        Self {
            server: server.into(),
            port,
        }
    }

    /// Reports whether the current user's scheduled task is installed and running.
    pub fn status() -> Result<ServiceStatus, Error> {
        Scheduler::connect()?.status()
    }

    /// Registers an on-demand, least-privilege task for the logged-in user.
    pub fn register(&self, autostart_enabled: bool) -> Result<(), Error> {
        Scheduler::connect()?.register(&self.server, self.port, autostart_enabled)
    }

    /// Removes the current user's scheduled task.
    pub fn unregister() -> Result<(), Error> {
        Scheduler::connect()?.unregister()
    }

    /// Starts the current user's scheduled task on demand.
    pub fn start() -> Result<(), Error> {
        Scheduler::connect()?.start()
    }

    /// Stops every running instance of the current user's scheduled task.
    pub fn stop() -> Result<(), Error> {
        Scheduler::connect()?.stop()
    }

    /// Replaces only the task definition, preserving any currently running instance.
    pub fn set_autostart(&self, enabled: bool) -> Result<(), Error> {
        let scheduler = Scheduler::connect()?;
        if scheduler.task()?.is_none() {
            return Err(Error::NotInstalled);
        }
        scheduler.register(&self.server, self.port, enabled)
    }
}

struct Scheduler {
    folder: ITaskFolder,
    service: ITaskService,
    _apartment: ComApartment,
}

impl Scheduler {
    fn connect() -> Result<Self, Error> {
        let apartment = ComApartment::initialize()?;
        let empty = VARIANT::default();
        let service: ITaskService = unsafe {
            CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
                .platform("opening Windows Task Scheduler")?
        };
        unsafe {
            service
                .Connect(&empty, &empty, &empty, &empty)
                .platform("connecting to Windows Task Scheduler")?;
        }
        let folder = unsafe {
            service
                .GetFolder(&BSTR::from("\\"))
                .platform("opening the Task Scheduler root folder")?
        };
        Ok(Self {
            folder,
            service,
            _apartment: apartment,
        })
    }

    fn status(&self) -> Result<ServiceStatus, Error> {
        let Some(task) = self.task()? else {
            return Ok(ServiceStatus::NotInstalled);
        };
        let state = unsafe {
            task.State()
                .platform("reading the Mimux scheduled-task status")?
        };
        Ok(
            if state == TASK_STATE_RUNNING || state == TASK_STATE_QUEUED {
                ServiceStatus::Running
            } else {
                ServiceStatus::Stopped
            },
        )
    }

    fn register(&self, server: &Path, port: u16, autostart: bool) -> Result<(), Error> {
        let definition = self.definition(server, port, autostart)?;
        let user_id = self.user_id()?;
        let user = VARIANT::from(user_id.as_str());
        let empty = VARIANT::default();
        unsafe {
            self.folder
                .RegisterTaskDefinition(
                    &BSTR::from(TASK_NAME),
                    &definition,
                    TASK_CREATE_OR_UPDATE.0,
                    &user,
                    &empty,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &empty,
                )
                .platform("registering the Mimux scheduled task")?;
        }
        Ok(())
    }

    fn unregister(&self) -> Result<(), Error> {
        if self.task()?.is_none() {
            return Ok(());
        }
        unsafe {
            self.folder
                .DeleteTask(&BSTR::from(TASK_NAME), 0)
                .platform("removing the Mimux scheduled task")
        }
    }

    fn start(&self) -> Result<(), Error> {
        let task = self.task()?.ok_or(Error::NotInstalled)?;
        unsafe {
            task.Run(&VARIANT::default())
                .platform("starting the Mimux scheduled task")?;
        }
        Ok(())
    }

    fn stop(&self) -> Result<(), Error> {
        let Some(task) = self.task()? else {
            return Err(Error::NotInstalled);
        };
        if self.status()? == ServiceStatus::Running {
            unsafe {
                task.Stop(0).platform("stopping the Mimux scheduled task")?;
            }
        }
        Ok(())
    }

    fn task(&self) -> Result<Option<IRegisteredTask>, Error> {
        match unsafe { self.folder.GetTask(&BSTR::from(TASK_NAME)) } {
            Ok(task) => Ok(Some(task)),
            Err(error) if is_not_found(&error) => Ok(None),
            Err(error) => Err(platform_error("opening the Mimux scheduled task", &error)),
        }
    }

    fn definition(
        &self,
        server: &Path,
        port: u16,
        autostart: bool,
    ) -> Result<ITaskDefinition, Error> {
        let definition = unsafe {
            self.service
                .NewTask(0)
                .platform("creating the Mimux scheduled-task definition")?
        };
        let user_id = self.user_id()?;
        unsafe {
            definition
                .RegistrationInfo()
                .platform("opening scheduled-task registration metadata")?
                .SetDescription(&BSTR::from(
                    "Runs the Mimux loopback server for the current user.",
                ))
                .platform("describing the Mimux scheduled task")?;

            let principal = definition
                .Principal()
                .platform("opening the Mimux scheduled-task principal")?;
            principal
                .SetUserId(&BSTR::from(user_id.as_str()))
                .platform("selecting the current scheduled-task user")?;
            principal
                .SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)
                .platform("selecting interactive-token task logon")?;
            principal
                .SetRunLevel(TASK_RUNLEVEL_LUA)
                .platform("selecting least-privilege task execution")?;

            let settings = definition
                .Settings()
                .platform("opening the Mimux scheduled-task settings")?;
            settings
                .SetEnabled(VARIANT_TRUE)
                .platform("enabling the Mimux scheduled task")?;
            settings
                .SetAllowDemandStart(VARIANT_TRUE)
                .platform("allowing on-demand Mimux startup")?;
            settings
                .SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)
                .platform("preventing duplicate Mimux scheduled tasks")?;
            settings
                .SetDisallowStartIfOnBatteries(VARIANT_FALSE)
                .platform("allowing Mimux startup on battery power")?;
            settings
                .SetStopIfGoingOnBatteries(VARIANT_FALSE)
                .platform("allowing Mimux to continue on battery power")?;
            settings
                .SetExecutionTimeLimit(&BSTR::from("PT0S"))
                .platform("removing the Mimux task execution limit")?;
            settings
                .SetPriority(NORMAL_TASK_PRIORITY)
                .platform("selecting normal Mimux task priority")?;

            if autostart {
                let trigger = definition
                    .Triggers()
                    .platform("opening the Mimux scheduled-task triggers")?
                    .Create(TASK_TRIGGER_LOGON)
                    .platform("creating the Mimux logon trigger")?;
                let logon: ILogonTrigger = trigger
                    .cast()
                    .platform("configuring the Mimux logon trigger")?;
                logon
                    .SetUserId(&BSTR::from(user_id.as_str()))
                    .platform("selecting the Mimux logon-trigger user")?;
            }

            let action: IAction = definition
                .Actions()
                .platform("opening the Mimux scheduled-task actions")?
                .Create(TASK_ACTION_EXEC)
                .platform("creating the Mimux executable action")?;
            let action: IExecAction = action
                .cast()
                .platform("configuring the Mimux executable action")?;
            action
                .SetPath(&path_bstr(server))
                .platform("setting the Mimux server executable")?;
            action
                .SetArguments(&BSTR::from(format!("--port {port}")))
                .platform("setting the Mimux server arguments")?;
            if let Some(directory) = server.parent() {
                action
                    .SetWorkingDirectory(&path_bstr(directory))
                    .platform("setting the Mimux server working directory")?;
            }
        }
        Ok(definition)
    }

    fn user_id(&self) -> Result<String, Error> {
        let user = unsafe {
            self.service
                .ConnectedUser()
                .platform("reading the Task Scheduler user")?
                .to_string()
        };
        let domain = unsafe {
            self.service
                .ConnectedDomain()
                .platform("reading the Task Scheduler domain")?
                .to_string()
        };
        Ok(if domain.is_empty() || user.contains('\\') {
            user
        } else {
            format!("{domain}\\{user}")
        })
    }
}

struct ComApartment;

impl ComApartment {
    fn initialize() -> Result<Self, Error> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .platform("initializing Windows COM")?;
        }
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

trait WindowsResult<T> {
    fn platform(self, action: &'static str) -> Result<T, Error>;
}

impl<T> WindowsResult<T> for windows::core::Result<T> {
    fn platform(self, action: &'static str) -> Result<T, Error> {
        self.map_err(|error| platform_error(action, &error))
    }
}

fn platform_error(action: &'static str, error: &windows::core::Error) -> Error {
    Error::Platform {
        action,
        diagnostic: error.to_string(),
    }
}

fn is_not_found(error: &windows::core::Error) -> bool {
    error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0)
}

fn path_bstr(path: &Path) -> BSTR {
    BSTR::from_wide(&path.as_os_str().encode_wide().collect::<Vec<_>>())
}
