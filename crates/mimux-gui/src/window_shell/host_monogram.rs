//! Host monograms, after the MUX-0303 Monogram pick: the letters that tell a host apart from the
//! other configured hosts and this machine, and the tint each configured host draws them in.

/// One of the tints the stylesheet defines for configured hosts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HostTint(u8);

impl HostTint {
    /// How many tints the stylesheet defines; hosts past them reuse tints in order.
    pub const COUNT: u8 = 6;

    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT).map(Self)
    }

    #[must_use]
    pub const fn index(self) -> u8 {
        self.0
    }

    fn from_position(position: usize) -> Self {
        let index = position % usize::from(Self::COUNT);
        Self(u8::try_from(index).unwrap_or_default())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostMonogram {
    /// One letter, or two when another known machine's name starts with the same one.
    pub letters: String,
    /// Absent for this machine and for a host the configuration no longer lists.
    pub tint: Option<HostTint>,
}

/// This machine and the configured hosts in configuration order, whose monograms tell each
/// other apart.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HostMonograms {
    local: String,
    remote: Vec<String>,
}

impl HostMonograms {
    #[must_use]
    pub const fn new(local: String, remote: Vec<String>) -> Self {
        Self { local, remote }
    }

    /// The monogram of `host`, this machine's or another's; a configured host takes the tint of
    /// its place in the configuration, so tints stay apart for the first [`HostTint::COUNT`].
    #[must_use]
    pub fn monogram(&self, host: &str) -> HostMonogram {
        let shares_initial = std::iter::once(&self.local)
            .chain(&self.remote)
            .any(|other| other != host && same_initial(other, host));
        let mut characters = host.chars();
        let mut letters: String = characters
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .collect();
        if shares_initial && let Some(second) = characters.next() {
            letters.extend(second.to_lowercase());
        }
        let tint = self
            .remote
            .iter()
            .position(|remote| remote == host)
            .map(HostTint::from_position);
        HostMonogram { letters, tint }
    }
}

fn same_initial(left: &str, right: &str) -> bool {
    let initial = |name: &str| {
        name.chars()
            .next()
            .map(|first| first.to_lowercase().to_string())
    };
    initial(left) == initial(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monograms(local: &str, remote: &[&str]) -> HostMonograms {
        HostMonograms::new(
            local.to_owned(),
            remote.iter().map(|&host| host.to_owned()).collect(),
        )
    }

    #[test]
    fn a_shared_initial_takes_a_second_letter() {
        let hosts = monograms("tower", &["laptop", "Tablet"]);
        assert_eq!(hosts.monogram("tower").letters, "To");
        assert_eq!(hosts.monogram("Tablet").letters, "Ta");
        assert_eq!(hosts.monogram("laptop").letters, "L");
        assert_eq!(hosts.monogram("").letters, "");
    }

    #[test]
    fn configured_hosts_take_tints_in_configuration_order() {
        let remote: Vec<String> = (0..=HostTint::COUNT)
            .map(|index| format!("host-{index}"))
            .collect();
        let hosts = HostMonograms::new("tower".to_owned(), remote.clone());
        let tints: Vec<_> = remote
            .iter()
            .map(|host| hosts.monogram(host).tint.map(HostTint::index))
            .collect();
        assert_eq!(tints, [0, 1, 2, 3, 4, 5, 0].map(Some));
        assert_eq!(hosts.monogram("tower").tint, None);
        assert_eq!(hosts.monogram("retired").tint, None);
    }
}
