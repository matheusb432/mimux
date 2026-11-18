use mimux_models::{HostSession, ProfileId, terminal_catalog::TerminalCatalog};

use super::ports::DesktopClient;

/// Which of the profile's catalog sessions may be started.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogMembership {
    /// Only sessions of the profile's projects; any other session fails the command.
    Profile,
    /// Sessions of any project the catalog lists; one it does not list is left as it is.
    Any,
}

/// A catalog session to start before a window attaches to it, unless its machine runs it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StartCatalogSession {
    pub profile_id: ProfileId,
    pub session: HostSession,
    pub membership: CatalogMembership,
}

/// The catalog read before the start, and whether the session started.
#[derive(Clone, Debug)]
pub struct StartedCatalogSession {
    pub catalog: TerminalCatalog,
    pub started: bool,
}

/// Starts a catalog session in its project when its machine lists it as ended: this machine by
/// the catalog's live sessions, and another host once its latest listing shows the session
/// missing. While a host is unreachable or not yet listed, nothing starts and the window's tab
/// waits for it.
#[cqrsy::command]
pub async fn execute(
    command: StartCatalogSession,
    client: &impl DesktopClient,
) -> anyhow::Result<StartedCatalogSession> {
    let StartCatalogSession {
        profile_id,
        session,
        membership,
    } = command;
    let catalog = client.catalog(profile_id).await?;
    let entry = catalog.sessions.iter().find(|entry| {
        entry.session == session && (membership == CatalogMembership::Any || entry.in_profile)
    });
    let started = match entry {
        Some(entry) => needs_start(&catalog, &session, entry.live),
        None if membership == CatalogMembership::Profile => {
            anyhow::bail!("session does not belong to the desktop profile")
        }
        None => false,
    };
    if started {
        client.ensure_session(&session).await?;
    }
    Ok(StartedCatalogSession { catalog, started })
}

/// Whether `session`, whose catalog entry is `live` or not, ended on its machine.
fn needs_start(catalog: &TerminalCatalog, session: &HostSession, live: bool) -> bool {
    session.host().map_or(!live, |host| {
        catalog
            .remote_hosts
            .iter()
            .find(|state| &state.host == host)
            .is_some_and(|state| state.listing.lists_as_ended(session.name()))
    })
}
