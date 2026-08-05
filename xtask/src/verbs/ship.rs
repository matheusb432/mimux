use std::path::Path;

use anyhow::{Result, bail};

use super::{
    build, check, test, tls,
    tls::{HTTPS_PORT, tailscale_json},
};
use crate::{
    cli::TestArgs,
    env, tailscale,
    task::{self, Step},
};

const REQUIRED_ENV_KEYS: &[&str] = &["MIMUX_PORT"];

const REQUIRED_CMDS: &[&str] = &["cargo", "trunk", "curl", "tailscale"];

fn preflight(env_file: &Path, have_command: &dyn Fn(&str) -> bool) -> Result<()> {
    env::dotenv_require(env_file, REQUIRED_ENV_KEYS)?;

    for &command in REQUIRED_CMDS {
        if !have_command(command) {
            bail!("{command} not found");
        }
    }
    Ok(())
}

fn restart(root: &Path) -> Result<()> {
    let server = root.join("target/release/mimux-server");
    task::run(&Step::new("stop mimux-server", &server, ["down"]), root)?;
    task::run(&Step::new("start mimux-server", server, ["up"]), root)
}

pub fn exec(root: &Path, args: &crate::cli::ShipArgs) -> Result<()> {
    let env_file_str = std::env::var("MIMUX_UP_ENV_FILE").unwrap_or_else(|_| ".env".into());
    let env_file = if Path::new(&env_file_str).is_absolute() {
        std::path::PathBuf::from(env_file_str)
    } else {
        root.join(&env_file_str)
    };
    preflight(&env_file, &|command| which::which(command).is_ok())?;
    let url = tailscale::self_https_url(&tailscale_json(&["status", "--json"])?, HTTPS_PORT)?;

    if !args.force {
        check::exec(root)?;
    }

    build::exec(root, true)?;

    if !args.force {
        test::exec(
            root,
            &TestArgs {
                command: None,
                e2e: false,
                all: true,
                evidences: false,
                verbose: false,
                json: false,
            },
        )?;
    }

    restart(root)?;
    tls::up::exec(root)?;
    if matches!(tls::status::exec(root)?, tls::status::ExitCode::NotServing) {
        bail!("tailscale serve is not exposing HTTPS on :{HTTPS_PORT}");
    }
    task::run(
        &Step::new(
            "smoke HTTPS URL",
            "curl",
            ["-fsS", "-I", "--connect-timeout", "5", url.as_str()],
        ),
        root,
    )?;

    println!("Environment up: {url}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use tempfile::NamedTempFile;

    use super::*;

    fn env_with_port(f: &mut NamedTempFile) {
        writeln!(f, "MIMUX_PORT=7681").unwrap();
    }

    #[test]
    fn preflight_fails_before_any_step_on_missing_key() {
        let f = NamedTempFile::new().unwrap();

        let result = preflight(f.path(), &|_| true);

        assert!(result.is_err(), "must fail on missing MIMUX_PORT");
        assert!(
            result.unwrap_err().to_string().contains("MIMUX_PORT"),
            "error must name the missing key"
        );
    }

    #[test]
    fn preflight_fails_on_missing_required_command() {
        let mut f = NamedTempFile::new().unwrap();
        env_with_port(&mut f);

        let result = preflight(f.path(), &|command| command != "tailscale");
        assert!(result.is_err(), "must fail when tailscale is missing");
        assert!(result.unwrap_err().to_string().contains("tailscale"));
    }
}
