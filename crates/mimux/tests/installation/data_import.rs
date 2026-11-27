//! `mimux data import` against a stand-in mimux-server that records each `data` step it is asked
//! to run, so a refused import shows which steps ran.

use std::net::{Ipv4Addr, TcpListener};

use super::*;

struct ImportFixture {
    fixture: Fixture,
    mimux: PathBuf,
    server_log: PathBuf,
    snapshot: PathBuf,
}

impl ImportFixture {
    fn new(port: u16) -> TestResult<Self> {
        let fixture = Fixture::new()?;
        let server_log = fixture.directory.path().join("server.log");
        let mimux = fixture.isolated_runtime(Some(&format!(
            "#!/bin/sh\nif [ \"${{1-}}\" = \"--version\" ]; then printf 'mimux-server {}\\n'; exit 0; fi\n\
             printf '%s\\n' \"$*\" >> '{}'\n",
            env!("CARGO_PKG_VERSION"),
            server_log.display()
        )))?;
        fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
        fs::write(&fixture.config, format!("[server]\nport = {port}\n"))?;
        let snapshot = fixture.directory.path().join("snapshot");
        fs::create_dir_all(&snapshot)?;
        let database = fixture.database_path();
        fs::create_dir_all(database.parent().ok_or("database has no parent")?)?;
        fs::write(&database, "the target's database")?;
        Ok(Self {
            fixture,
            mimux,
            server_log,
            snapshot,
        })
    }

    fn import(&self) -> TestResult<Output> {
        let snapshot = self.snapshot.to_str().ok_or("snapshot path is not UTF-8")?;
        self.fixture
            .run(&self.mimux, &["data", "import", "--from", snapshot])
    }

    fn server_steps(&self) -> TestResult<String> {
        Ok(fs::read_to_string(&self.server_log)?)
    }
}

#[test]
fn import_refuses_while_a_process_listens_on_the_configured_port() -> TestResult {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let import = ImportFixture::new(listener.local_addr()?.port())?;

    let output = import.import()?;

    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(&format!("pid {}", std::process::id())),
        "{}",
        stderr(&output)
    );
    let steps = import.server_steps()?;
    assert!(steps.contains("stage-import"), "{steps}");
    assert!(!steps.contains("finish-import"), "{steps}");
    assert_eq!(
        fs::read_to_string(import.fixture.database_path())?,
        "the target's database"
    );
    Ok(())
}

#[test]
fn import_refuses_while_a_process_holds_the_database_open() -> TestResult {
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port();
    let import = ImportFixture::new(port)?;
    let _held = fs::File::open(import.fixture.database_path())?;

    let output = import.import()?;

    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(&format!("pid {}", std::process::id())),
        "{}",
        stderr(&output)
    );
    assert!(!import.server_steps()?.contains("finish-import"));
    Ok(())
}

#[test]
fn import_swaps_the_database_once_no_process_holds_it() -> TestResult {
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port();
    let import = ImportFixture::new(port)?;

    let output = import.import()?;

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(import.server_steps()?.contains("finish-import"));
    Ok(())
}
