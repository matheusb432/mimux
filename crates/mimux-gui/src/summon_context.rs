//! What a main or quake window offers the Ask window when the user summons it: whether the window
//! is active, and the session its shown tab shows, with the tab's project. Each window publishes it
//! as the state of its `context` application action, which `mimux-gui ask toggle` reads over the
//! session bus to pick the conversation to show.

use std::borrow::Cow;

use gtk4::glib::{self, prelude::*, variant::StaticVariantType};
use mimux_models::{HostSession, ProjectId, RemoteHost, SessionName};
use thiserror::Error;

use crate::window_shell::WindowShell;

/// The encoded state: whether the window is active, then the shown session's host, name, and
/// project, each empty when absent, since D-Bus carries no `GVariant` maybe.
type EncodedContext = (bool, String, String, String);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SummonContext {
    /// Whether the window has the keyboard focus, as GTK's `is-active` reports it.
    pub window_active: bool,
    /// The shown tab, absent while the window shows no session tab.
    pub tab: Option<SummonTab>,
}

/// The session a window's shown tab shows, and the tab's project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SummonTab {
    pub session: HostSession,
    /// Absent for a session outside every project.
    pub project: Option<ProjectId>,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum SummonContextError {
    #[error("the window context has type `{0}`")]
    Type(String),
    #[error("the window context names a host or project without a session")]
    SessionMissing,
    #[error("the window context's {0} is invalid")]
    Field(&'static str),
}

impl SummonContext {
    /// The context of a window showing `shell`, which is active when `window_active`.
    #[must_use]
    pub fn from_shell(shell: &WindowShell, window_active: bool) -> Self {
        let tabs = shell.tabs();
        let tab = tabs
            .shown_in_row()
            .and_then(|id| tabs.session(id))
            .map(|tab| SummonTab {
                session: tab.session().clone(),
                project: tab.project().map(|project| project.id.clone()),
            });
        Self { window_active, tab }
    }
}

impl StaticVariantType for SummonContext {
    fn static_variant_type() -> Cow<'static, glib::VariantTy> {
        EncodedContext::static_variant_type()
    }
}

impl ToVariant for SummonContext {
    fn to_variant(&self) -> glib::Variant {
        let (host, session, project) = self.tab.as_ref().map_or_else(Default::default, |tab| {
            (
                tab.session
                    .host()
                    .map(|host| host.as_ref().to_owned())
                    .unwrap_or_default(),
                tab.session.name().to_string(),
                tab.project
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            )
        });
        (self.window_active, host, session, project).to_variant()
    }
}

impl TryFrom<&glib::Variant> for SummonContext {
    type Error = SummonContextError;

    fn try_from(variant: &glib::Variant) -> Result<Self, Self::Error> {
        let (window_active, host, session, project) = variant
            .get::<EncodedContext>()
            .ok_or_else(|| SummonContextError::Type(variant.type_().to_string()))?;
        let present = |field: String| (!field.is_empty()).then_some(field);
        let (host, session, project) = (present(host), present(session), present(project));
        let Some(session) = session else {
            if host.is_some() || project.is_some() {
                return Err(SummonContextError::SessionMissing);
            }
            return Ok(Self {
                window_active,
                tab: None,
            });
        };
        let name =
            SessionName::try_new(session).map_err(|_| SummonContextError::Field("session"))?;
        let session = match host {
            Some(host) => HostSession::remote(
                RemoteHost::try_new(host).map_err(|_| SummonContextError::Field("host"))?,
                name,
            ),
            None => HostSession::local(name),
        };
        let project = project
            .map(ProjectId::try_new)
            .transpose()
            .map_err(|_| SummonContextError::Field("project"))?;
        Ok(Self {
            window_active,
            tab: Some(SummonTab { session, project }),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gtk4::gio;
    use mimux_models::connections::ConfiguredServerPort;

    use super::*;
    use crate::{
        test_fixtures::{HeadlessWindow, local, project_id, session_tab},
        window_shell::{
            WindowSessions,
            settings_program::{ProgramSearch, SettingsProgram},
        },
    };

    #[test]
    fn a_window_offers_the_session_its_shown_tab_shows_with_the_tabs_project() {
        // An empty search finds no `mimux`, so the Settings tab opens stopped and runs nothing.
        let settings = SettingsProgram::new(
            ConfiguredServerPort::try_new(7681).unwrap(),
            PathBuf::from("config.toml"),
            ProgramSearch::default(),
        );
        let mut window = HeadlessWindow::with_settings(WindowSessions::ProfileTabs, Some(settings));
        assert_eq!(
            SummonContext::from_shell(&window.shell, true),
            SummonContext {
                window_active: true,
                tab: None,
            },
            "the startup picker shows no session"
        );
        window.restore(vec![
            session_tab("beta", Some("BET")),
            session_tab("notes", None),
        ]);
        let select = |window: &mut HeadlessWindow, session: &str| {
            let tab = window
                .shell
                .tabs()
                .sessions()
                .iter()
                .find(|tab| *tab.session() == local(session))
                .unwrap()
                .id();
            window.shell.select(tab);
        };

        select(&mut window, "beta");
        assert_eq!(
            SummonContext::from_shell(&window.shell, false),
            SummonContext {
                window_active: false,
                tab: Some(SummonTab {
                    session: local("beta"),
                    project: Some(project_id("BET")),
                }),
            }
        );
        select(&mut window, "notes");
        assert_eq!(
            SummonContext::from_shell(&window.shell, true).tab,
            Some(SummonTab {
                session: local("notes"),
                project: None,
            })
        );

        assert!(window.shell.open_settings());
        assert_eq!(
            SummonContext::from_shell(&window.shell, true).tab,
            None,
            "the Settings tab shows no session"
        );
    }

    fn decode(variant: &glib::Variant) -> Result<SummonContext, SummonContextError> {
        SummonContext::try_from(variant)
    }

    #[test]
    fn contexts_round_trip_through_their_variant() {
        let session = |host: Option<&str>| {
            let name = SessionName::try_new("mimux-2".to_owned()).unwrap();
            match host {
                Some(host) => {
                    HostSession::remote(RemoteHost::try_new(host.to_owned()).unwrap(), name)
                }
                None => HostSession::local(name),
            }
        };
        for context in [
            SummonContext::default(),
            SummonContext {
                window_active: true,
                tab: Some(SummonTab {
                    session: session(Some("gus")),
                    project: Some(ProjectId::try_new("MUX".to_owned()).unwrap()),
                }),
            },
            SummonContext {
                window_active: false,
                tab: Some(SummonTab {
                    session: session(None),
                    project: None,
                }),
            },
        ] {
            let variant = context.to_variant();
            assert_eq!(variant.type_(), &*SummonContext::static_variant_type());
            assert_eq!(decode(&variant), Ok(context));
            // The state reaches `mimux-gui ask toggle` in a `Describe` reply.
            let message = gio::DBusMessage::new_method_call(
                None,
                "/io/github/mimux/Gui",
                Some("org.gtk.Actions"),
                "Describe",
            );
            message.set_body(&(variant,).to_variant());
            assert!(message.to_blob(gio::DBusCapabilityFlags::NONE).is_ok());
        }
        // The forwarded `toggle` action takes a context, and an action's description names its
        // parameter type as a D-Bus signature.
        assert!(glib::Variant::is_signature(
            SummonContext::static_variant_type().as_str()
        ));
    }

    #[test]
    fn a_context_naming_no_valid_session_is_refused() {
        let encoded = |host: Option<&str>, session: Option<&str>, project: Option<&str>| {
            (
                true,
                host.unwrap_or_default(),
                session.unwrap_or_default(),
                project.unwrap_or_default(),
            )
                .to_variant()
        };
        assert_eq!(
            decode(&encoded(Some("gus"), None, None)),
            Err(SummonContextError::SessionMissing)
        );
        assert_eq!(
            decode(&encoded(None, None, Some("MUX"))),
            Err(SummonContextError::SessionMissing)
        );
        assert_eq!(
            decode(&encoded(None, Some("two words"), None)),
            Err(SummonContextError::Field("session"))
        );
        assert_eq!(
            decode(&encoded(Some("-oProxyCommand"), Some("mimux"), None)),
            Err(SummonContextError::Field("host"))
        );
        assert_eq!(
            decode(&"mimux".to_variant()),
            Err(SummonContextError::Type("s".to_owned()))
        );
    }
}
