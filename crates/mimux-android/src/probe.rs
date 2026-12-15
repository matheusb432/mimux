//! Whether a computer answers at its addresses: a TCP connection to its SSH port, bounded in time,
//! where a refusal counts as an answer, since only a running machine refuses.

use std::{
    io,
    net::{SocketAddr, TcpStream, ToSocketAddrs as _},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use mimux_models::phone_computer_list::ProbeAddresses;

/// The port the app knocks on: SSH's, which Mimux's computers serve.
pub const PROBE_PORT: u16 = 22;
/// How long one look for a computer waits for an answer at all its addresses together.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// On the home network a second local attempt fits within a short check.
pub(super) const PROBE_TIMEOUT_HOME: Duration = Duration::from_millis(700);
/// How long past the connections' deadline a look waits for their outcomes to arrive, so a
/// connection that fails at its deadline still counts.
const OUTCOME_GRACE: Duration = Duration::from_millis(250);
/// The resolved addresses of one name the app tries, such as a tailnet name's IPv4 and IPv6 ones.
const RESOLVED_ADDRESSES_MAX: usize = 4;

/// What one look for a computer found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reach {
    /// Something at one of its addresses answered.
    Answered,
    /// Nothing answered, and an address went unanswered as a sleeping machine's does.
    Silent,
    /// No address could be tried, as with the phone offline or a name that does not resolve.
    Inconclusive,
}

impl Reach {
    /// What one connection attempt says.
    fn of_connection(outcome: &io::Result<TcpStream>) -> Self {
        match outcome {
            Ok(_) => Self::Answered,
            Err(error) => match error.kind() {
                io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset => Self::Answered,
                io::ErrorKind::TimedOut | io::ErrorKind::HostUnreachable => Self::Silent,
                _ => Self::Inconclusive,
            },
        }
    }

    /// Answered once any answered, else silent once any was silent.
    fn combine(outcomes: impl IntoIterator<Item = Self>) -> Self {
        outcomes
            .into_iter()
            .min_by_key(|outcome| match outcome {
                Self::Answered => 0,
                Self::Silent => 1,
                Self::Inconclusive => 2,
            })
            .unwrap_or(Self::Inconclusive)
    }
}

/// Looks for a computer at each of its addresses at once, at `port`, for up to `timeout` and a
/// moment more for the outcomes to arrive. A name whose lookup outlasts that counts as untried; its
/// thread ends when the phone's resolver gives up.
#[must_use]
pub fn probe(addresses: &ProbeAddresses, port: u16, timeout: Duration) -> Reach {
    let deadline = Instant::now() + timeout;
    let (sender, receiver) = mpsc::channel();
    for address in addresses.as_slice() {
        let sender = sender.clone();
        let host = address.as_str().to_owned();
        thread::spawn(move || {
            // The receiver has gone once the look ended without this address.
            let _ = sender.send(probe_address(&host, port, deadline));
        });
    }
    drop(sender);
    let outcomes_deadline = deadline + OUTCOME_GRACE;
    let mut outcomes = Vec::new();
    loop {
        match receiver.recv_timeout(outcomes_deadline.saturating_duration_since(Instant::now())) {
            Ok(Reach::Answered) => return Reach::Answered,
            Ok(outcome) => outcomes.push(outcome),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        }
    }
    Reach::combine(outcomes)
}

fn probe_address(host: &str, port: u16, deadline: Instant) -> Reach {
    let Ok(resolved) = (host, port).to_socket_addrs() else {
        return Reach::Inconclusive;
    };
    let mut outcomes = Vec::new();
    for address in resolved.take(RESOLVED_ADDRESSES_MAX) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            outcomes.push(Reach::Silent);
            break;
        }
        let connection = connect(&address, remaining, deadline);
        let outcome = Reach::of_connection(&connection);
        if let Err(error) = &connection {
            log::debug!("looking for {host} at {address}: {error} -> {outcome:?}");
        }
        if outcome == Reach::Answered {
            return outcome;
        }
        outcomes.push(outcome);
    }
    Reach::combine(outcomes)
}

fn connect(address: &SocketAddr, remaining: Duration, deadline: Instant) -> io::Result<TcpStream> {
    // A short local check would otherwise finish before TCP retransmits a lost packet.
    if remaining > PROBE_TIMEOUT_HOME || remaining <= PROBE_TIMEOUT_HOME / 2 {
        return TcpStream::connect_timeout(address, remaining);
    }
    let result = TcpStream::connect_timeout(address, remaining / 2);
    let left = deadline.saturating_duration_since(Instant::now());
    if result
        .as_ref()
        .is_err_and(|error| error.kind() == io::ErrorKind::TimedOut)
        && !left.is_zero()
    {
        return TcpStream::connect_timeout(address, left);
    }
    result
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::Reach;

    #[test]
    fn a_refusal_answers_and_a_timeout_or_unreachable_host_is_silent() {
        let failed = |kind: io::ErrorKind| Reach::of_connection(&Err(io::Error::from(kind)));
        assert_eq!(failed(io::ErrorKind::ConnectionRefused), Reach::Answered);
        assert_eq!(failed(io::ErrorKind::ConnectionReset), Reach::Answered);
        assert_eq!(failed(io::ErrorKind::TimedOut), Reach::Silent);
        assert_eq!(failed(io::ErrorKind::HostUnreachable), Reach::Silent);
        assert_eq!(
            failed(io::ErrorKind::NetworkUnreachable),
            Reach::Inconclusive
        );
        assert_eq!(failed(io::ErrorKind::PermissionDenied), Reach::Inconclusive);
    }

    #[test]
    fn any_answer_wins_then_any_silence() {
        use Reach::{Answered, Inconclusive, Silent};
        assert_eq!(Reach::combine([Silent, Inconclusive, Answered]), Answered);
        assert_eq!(Reach::combine([Inconclusive, Silent]), Silent);
        assert_eq!(Reach::combine([Inconclusive]), Inconclusive);
        assert_eq!(Reach::combine([]), Inconclusive);
    }
}
