use std::{
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    process::Child,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use super::{client, database};
use crate::{task, task::Step};

const REQUIRED_CMDS: &[&str] = &["cargo", "trunk"];
const DEV_SERVER_PORT: u16 = 7682;
const BACKEND_SERVER_PORT: u16 = 7683;
const BACKEND_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(100);

struct UpPlan {
    build_backend: Step,
    migrate_database: Step,
    run_backend: Step,
    serve_client: Step,
}

struct RunningChild {
    child: Child,
}

impl RunningChild {
    fn spawn(step: &Step, root: &Path) -> Result<Self> {
        Ok(Self {
            child: task::spawn(step, root)?,
        })
    }
}

impl Drop for RunningChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn plan(root: &Path, release: bool) -> UpPlan {
    let mut build_args = vec![
        "build".to_owned(),
        "--quiet".to_owned(),
        "-p".to_owned(),
        "mimux-server".to_owned(),
        "-p".to_owned(),
        "mimux-migrator".to_owned(),
    ];
    if release {
        build_args.push("--release".to_owned());
    }

    let backend_binary = if release {
        "target/release/mimux-server"
    } else {
        "target/debug/mimux-server"
    };
    let migrator_binary = if release {
        "target/release/mimux-migrator"
    } else {
        "target/debug/mimux-migrator"
    };
    let mut migrate_database = Step::new(
        "migrate development database",
        migrator_binary,
        Vec::<String>::new(),
    );
    migrate_database.env_overrides.push((
        "MIMUX_DATABASE_PATH",
        root.join(".run/dev-state/data/mimux/mimux.db")
            .display()
            .to_string(),
    ));

    UpPlan {
        build_backend: Step::new("build backend", "cargo", build_args),
        migrate_database,
        run_backend: Step {
            label: format!("run mimux-server (hermetic, port {BACKEND_SERVER_PORT})"),
            program: backend_binary.into(),
            args: vec![
                "--hermetic".to_owned(),
                "--port".to_owned(),
                BACKEND_SERVER_PORT.to_string(),
            ],
            env_overrides: vec![],
        },
        serve_client: client::serve_step(release, DEV_SERVER_PORT),
    }
}

pub fn exec(root: &Path, args: &crate::cli::UpArgs) -> Result<()> {
    for &command in REQUIRED_CMDS {
        if which::which(command).is_err() {
            bail!("{command} not found");
        }
    }

    database::setup_development(root)?;
    let plan = plan(root, args.release);
    task::run(&plan.build_backend, root)?;
    task::run(&plan.migrate_database, root)?;

    let interrupted = Arc::new(AtomicBool::new(false));
    let interrupted_for_handler = Arc::clone(&interrupted);
    ctrlc::set_handler(move || {
        interrupted_for_handler.store(true, Ordering::Relaxed);
    })
    .context("installing development-server signal handler")?;

    let result = run_development_servers(root, &plan, &interrupted);
    client::restore_gitkeep(root)?;
    result
}

fn ensure_port_available(label: &str, address: SocketAddr) -> Result<()> {
    let listener = TcpListener::bind(address)
        .with_context(|| format!("{label} cannot listen on {address}"))?;
    drop(listener);
    Ok(())
}

fn run_development_servers(root: &Path, plan: &UpPlan, interrupted: &AtomicBool) -> Result<()> {
    let backend_address = SocketAddr::from(([127, 0, 0, 1], BACKEND_SERVER_PORT));
    ensure_port_available("development backend", backend_address)?;
    let mut backend = RunningChild::spawn(&plan.run_backend, root)?;
    wait_for_backend(&mut backend.child, interrupted)?;
    if interrupted.load(Ordering::Relaxed) {
        return Ok(());
    }

    let dev_server_address = SocketAddr::from(([127, 0, 0, 1], DEV_SERVER_PORT));
    ensure_port_available("Trunk development server", dev_server_address)?;
    let mut trunk = RunningChild::spawn(&plan.serve_client, root)?;

    supervise(&mut backend.child, &mut trunk.child, interrupted)
}

fn wait_for_backend(child: &mut Child, interrupted: &AtomicBool) -> Result<()> {
    let address = SocketAddr::from(([127, 0, 0, 1], BACKEND_SERVER_PORT));
    let deadline = Instant::now() + BACKEND_STARTUP_TIMEOUT;
    loop {
        if interrupted.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            bail!("mimux-server exited before listening on {address} ({status})");
        }
        if TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("mimux-server did not listen on {address} within {BACKEND_STARTUP_TIMEOUT:?}");
        }
        thread::sleep(PROCESS_POLL_INTERVAL);
    }
}

fn supervise(backend: &mut Child, trunk: &mut Child, interrupted: &AtomicBool) -> Result<()> {
    loop {
        if interrupted.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(status) = backend.try_wait()? {
            bail!("mimux-server exited while Trunk was serving ({status})");
        }
        if let Some(status) = trunk.try_wait()? {
            if status.success() {
                return Ok(());
            }
            bail!("Trunk exited while serving ({status})");
        }
        thread::sleep(PROCESS_POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use std::{net::TcpListener, path::Path};

    use super::*;

    #[test]
    fn debug_plan_builds_backend_then_runs_trunk_and_backend() {
        let root = Path::new("/workspace/mimux");
        let plan = plan(root, false);
        assert_eq!(plan.build_backend.program, Path::new("cargo"));
        assert_eq!(
            plan.build_backend.args,
            [
                "build",
                "--quiet",
                "-p",
                "mimux-server",
                "-p",
                "mimux-migrator"
            ]
        );
        assert_eq!(
            plan.migrate_database.program,
            Path::new("target/debug/mimux-migrator")
        );
        assert_eq!(
            plan.migrate_database.env_overrides,
            [(
                "MIMUX_DATABASE_PATH",
                "/workspace/mimux/.run/dev-state/data/mimux/mimux.db".to_owned()
            )]
        );
        assert_eq!(
            plan.run_backend.program,
            Path::new("target/debug/mimux-server")
        );
        assert_eq!(plan.run_backend.args, ["--hermetic", "--port", "7683"]);
        assert_eq!(plan.serve_client.program, Path::new("trunk"));
        assert_eq!(
            plan.serve_client.args,
            [
                "--config",
                "crates/mimux-browser/Trunk.toml",
                "serve",
                "--port",
                "7682",
            ]
        );
    }

    #[test]
    fn release_plan_selects_release_backend_and_client_builds() {
        let plan = plan(Path::new("/workspace/mimux"), true);
        assert_eq!(
            plan.build_backend.args.last(),
            Some(&"--release".to_owned())
        );
        assert_eq!(
            plan.run_backend.program,
            Path::new("target/release/mimux-server")
        );
        assert_eq!(
            plan.migrate_database.program,
            Path::new("target/release/mimux-migrator")
        );
        assert!(
            plan.serve_client
                .args
                .iter()
                .any(|argument| argument == "--release")
        );
    }

    #[test]
    fn occupied_development_address_is_rejected() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();

        let error = ensure_port_available("development client", address).unwrap_err();

        assert!(error.to_string().contains("development client"));
        assert!(error.to_string().contains(&address.to_string()));
    }
}
