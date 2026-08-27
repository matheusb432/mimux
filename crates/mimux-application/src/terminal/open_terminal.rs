use mimux_models::SessionName;
use thiserror::Error;

use crate::ports::{TerminalClient, TerminalClientError, TerminalSession};

pub struct OpenTerminal {
    pub session_name: SessionName,
}

pub struct OpenedTerminal {
    pub session: Box<dyn TerminalSession>,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("multiplexer session does not exist: {session_name}")]
    SessionNotFound { session_name: SessionName },
    #[error(transparent)]
    Terminal(#[from] TerminalClientError),
}

pub fn execute(
    command: OpenTerminal,
    terminal: &dyn TerminalClient,
) -> Result<OpenedTerminal, Error> {
    let session_name = command.session_name;
    if !terminal.session_exists(&session_name)? {
        return Err(Error::SessionNotFound { session_name });
    }

    let session = terminal.open(&session_name)?;
    Ok(OpenedTerminal { session })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use mimux_models::SessionName;

    use super::{Error, OpenTerminal};
    use crate::{
        ports::{TerminalClient, TerminalClientError, TerminalSession},
        terminal::open_terminal,
    };

    #[derive(Clone, Copy)]
    enum Inspection {
        Exists,
        Missing,
        Fails,
    }

    struct TerminalClientStub {
        inspection: Inspection,
        attach_error: Option<String>,
        inspected: Mutex<Vec<SessionName>>,
        opened: Mutex<Vec<SessionName>>,
    }

    impl TerminalClientStub {
        fn new(inspection: Inspection) -> Self {
            Self {
                inspection,
                attach_error: None,
                inspected: Mutex::new(Vec::new()),
                opened: Mutex::new(Vec::new()),
            }
        }

        fn failing_to_attach(message: &str) -> Self {
            Self {
                attach_error: Some(message.to_owned()),
                ..Self::new(Inspection::Exists)
            }
        }
    }

    impl TerminalClient for TerminalClientStub {
        fn session_exists(&self, name: &SessionName) -> Result<bool, TerminalClientError> {
            self.inspected
                .lock()
                .expect("inspected session lock")
                .push(name.clone());
            match self.inspection {
                Inspection::Exists => Ok(true),
                Inspection::Missing => Ok(false),
                Inspection::Fails => Err(TerminalClientError::InspectSession {
                    message: "multiplexer unavailable".to_owned(),
                }),
            }
        }

        fn open(
            &self,
            name: &SessionName,
        ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
            self.opened
                .lock()
                .expect("opened session lock")
                .push(name.clone());
            if let Some(message) = &self.attach_error {
                return Err(TerminalClientError::AttachSession {
                    message: message.clone(),
                });
            }
            Ok(Box::new(TerminalSessionStub))
        }
    }

    struct TerminalSessionStub;

    impl TerminalSession for TerminalSessionStub {
        fn take_io(&mut self) -> Option<crate::ports::TerminalIo> {
            panic!("the operation must not consume the terminal session")
        }

        fn resize(&self, _cols: u16, _rows: u16) {
            panic!("the operation must not resize the terminal session")
        }

        fn shutdown(self: Box<Self>) {
            panic!("the operation must not shut down the terminal session")
        }
    }

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).expect("test session name is valid")
    }

    fn command(raw: &str) -> OpenTerminal {
        OpenTerminal {
            session_name: name(raw),
        }
    }

    #[test]
    fn existing_session_is_attached_by_exact_name() {
        let terminal = TerminalClientStub::new(Inspection::Exists);

        open_terminal::execute(command("work"), &terminal).expect("existing session attaches");

        assert_eq!(
            terminal
                .inspected
                .into_inner()
                .expect("inspected session lock"),
            [name("work")]
        );
        assert_eq!(
            terminal.opened.into_inner().expect("opened session lock"),
            [name("work")]
        );
    }

    #[test]
    fn missing_session_is_rejected_without_opening_a_terminal() {
        let terminal = TerminalClientStub::new(Inspection::Missing);

        let error = open_terminal::execute(command("work"), &terminal)
            .err()
            .expect("missing session is rejected");

        assert!(matches!(
            error,
            Error::SessionNotFound { session_name } if session_name == name("work")
        ));
        assert!(
            terminal
                .opened
                .into_inner()
                .expect("opened session lock")
                .is_empty()
        );
    }

    #[test]
    fn session_inspection_failure_is_operational_error() {
        let terminal = TerminalClientStub::new(Inspection::Fails);

        let error = open_terminal::execute(command("work"), &terminal)
            .err()
            .expect("inspection failure propagates");

        assert!(matches!(
            error,
            Error::Terminal(TerminalClientError::InspectSession { message })
                if message == "multiplexer unavailable"
        ));
        assert!(
            terminal
                .opened
                .into_inner()
                .expect("opened session lock")
                .is_empty()
        );
    }

    #[test]
    fn attach_failure_is_operational_error() {
        let terminal = TerminalClientStub::failing_to_attach("pty unavailable");

        let error = open_terminal::execute(command("work"), &terminal)
            .err()
            .expect("attach failure propagates");

        assert!(matches!(
            error,
            Error::Terminal(TerminalClientError::AttachSession { message })
                if message == "pty unavailable"
        ));
    }
}
