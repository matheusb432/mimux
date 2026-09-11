use std::{io::Read as _, net::Ipv4Addr};

pub fn addresses() -> std::io::Result<Vec<Ipv4Addr>> {
    let mut addresses = if_addrs::get_if_addrs()?
        .into_iter()
        .filter(is_lan_interface)
        .filter_map(|interface| match interface.ip() {
            std::net::IpAddr::V4(address) if address.is_private() && !address.is_loopback() => {
                Some(address)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    addresses.sort_unstable();
    let mut seen = std::collections::BTreeSet::new();
    Ok(addresses
        .into_iter()
        .filter(|address| seen.insert(*address))
        .take(16)
        .collect())
}

fn is_lan_interface(interface: &if_addrs::Interface) -> bool {
    interface.is_oper_up()
        && matches!(interface.ip(), std::net::IpAddr::V4(ip) if ip.is_private() && !ip.is_loopback())
        && default_interface().is_none_or(|name| name == interface.name)
}

fn default_interface() -> Option<String> {
    let mut routes = String::new();
    std::fs::File::open("/proc/net/route")
        .ok()?
        .take(64 * 1024)
        .read_to_string(&mut routes)
        .ok()?;
    default_interface_from_routes(&routes).map(str::to_owned)
}

fn default_interface_from_routes(routes: &str) -> Option<&str> {
    routes
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let interface = fields.next()?;
            let destination = fields.next()?;
            fields.next()?;
            let flags = u16::from_str_radix(fields.next()?, 16).ok()?;
            fields.next()?;
            fields.next()?;
            let metric = fields.next()?.parse::<u32>().ok()?;
            let mask = fields.next()?;
            (destination == "00000000" && mask == "00000000" && flags & 1 != 0)
                .then_some((metric, interface))
        })
        .min()
        .map(|(_, interface)| interface)
}

#[cfg(test)]
mod tests;
