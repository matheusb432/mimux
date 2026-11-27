use std::{
    collections::HashSet,
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
};

use mimux_models::connections::ConfiguredServerPort;

use super::{ListenerSnapshot, ProcessSnapshot, ServerSnapshot};
use crate::error::Error;

const PROC_ROOT: &str = "/proc";
const SERVER_PROCESS_NAME: &str = "mimux-server";

pub(super) fn inspect(port: ConfiguredServerPort) -> Result<ServerSnapshot, Error> {
    inspect_proc(Path::new(PROC_ROOT), port).map_err(|error| {
        Error::Unavailable(format!(
            "Linux server health inspection is unavailable: {error}"
        ))
    })
}

pub(super) fn database_holders(database: &Path) -> Result<Vec<i32>, Error> {
    database_holders_in(Path::new(PROC_ROOT), database).map_err(|error| {
        Error::Unavailable(format!(
            "Linux open-database inspection is unavailable: {error}"
        ))
    })
}

fn database_holders_in(proc_root: &Path, database: &Path) -> io::Result<Vec<i32>> {
    let Some(paths) = database_file_paths(database)? else {
        return Ok(Vec::new());
    };
    let mut holders = Vec::new();
    for pid in process_ids(proc_root)? {
        let Ok(entries) = fs::read_dir(proc_root.join(pid.to_string()).join("fd")) else {
            continue;
        };
        if entries
            .flatten()
            .any(|entry| fs::read_link(entry.path()).is_ok_and(|target| paths.contains(&target)))
        {
            holders.push(pid);
        }
    }
    holders.sort_unstable();
    Ok(holders)
}

/// The database and its SQLite journal files as the kernel names them in `/proc/<pid>/fd`
/// links, which resolve symbolic links; `None` when the database's directory does not exist.
fn database_file_paths(database: &Path) -> io::Result<Option<HashSet<PathBuf>>> {
    let (Some(directory), Some(name)) = (database.parent(), database.file_name()) else {
        return Ok(None);
    };
    let directory = match fs::canonicalize(directory) {
        Ok(directory) => directory,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(Some(
        ["", "-wal", "-shm"]
            .into_iter()
            .map(|suffix| {
                let mut file_name = name.to_owned();
                file_name.push(suffix);
                directory.join(file_name)
            })
            .collect(),
    ))
}

fn process_ids(proc_root: &Path) -> io::Result<Vec<i32>> {
    Ok(fs::read_dir(proc_root)?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .collect())
}

fn inspect_proc(proc_root: &Path, port: ConfiguredServerPort) -> io::Result<ServerSnapshot> {
    let listeners = read_listeners(proc_root, port)?;
    let listener_ids = listeners
        .iter()
        .map(|listener| listener.id)
        .collect::<HashSet<_>>();
    let owners = read_listener_owners(proc_root, &listener_ids)?;
    Ok(ServerSnapshot { listeners, owners })
}

fn read_listener_owners(
    proc_root: &Path,
    listener_ids: &HashSet<u64>,
) -> io::Result<Vec<ProcessSnapshot>> {
    if listener_ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut owners = Vec::new();
    for pid in process_ids(proc_root)? {
        let Ok(process_listener_ids) = process_socket_inodes(proc_root, pid, listener_ids) else {
            continue;
        };
        if process_listener_ids.is_empty() {
            continue;
        }
        let is_mimux_server = fs::read_to_string(proc_root.join(pid.to_string()).join("comm"))
            .is_ok_and(|name| name.trim() == SERVER_PROCESS_NAME);
        owners.push(ProcessSnapshot {
            pid,
            is_mimux_server,
            listener_ids: process_listener_ids,
        });
    }
    Ok(owners)
}

fn process_socket_inodes(
    proc_root: &Path,
    pid: i32,
    listener_ids: &HashSet<u64>,
) -> io::Result<HashSet<u64>> {
    let mut inodes = HashSet::new();
    for entry in fs::read_dir(proc_root.join(pid.to_string()).join("fd"))? {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(target) = fs::read_link(entry.path()) else {
            continue;
        };
        if let Some(inode) = socket_inode(&target)
            && listener_ids.contains(&inode)
        {
            inodes.insert(inode);
        }
    }
    Ok(inodes)
}

fn socket_inode(target: &Path) -> Option<u64> {
    target
        .to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

fn read_listeners(
    proc_root: &Path,
    port: ConfiguredServerPort,
) -> io::Result<Vec<ListenerSnapshot>> {
    let mut listeners = Vec::new();
    let mut source_found = false;
    for name in ["tcp", "tcp6"] {
        match fs::read_to_string(proc_root.join("net").join(name)) {
            Ok(contents) => {
                source_found = true;
                listeners.extend(listeners_on_port(&contents, port));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if !source_found {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Linux TCP listener tables are unavailable",
        ));
    }
    Ok(listeners)
}

fn listeners_on_port(
    contents: &str,
    port: ConfiguredServerPort,
) -> impl Iterator<Item = ListenerSnapshot> + '_ {
    contents
        .lines()
        .skip(1)
        .filter_map(parse_listener)
        .filter_map(move |(candidate_port, listener)| {
            (candidate_port == port.get()).then_some(listener)
        })
}

fn parse_listener(line: &str) -> Option<(u16, ListenerSnapshot)> {
    let columns = line.split_whitespace().collect::<Vec<_>>();
    if columns.len() < 10 || columns[3] != "0A" {
        return None;
    }
    let (address_hex, port_hex) = columns[1].split_once(':')?;
    let address = match address_hex.len() {
        8 => IpAddr::V4(Ipv4Addr::from(
            u32::from_str_radix(address_hex, 16).ok()?.swap_bytes(),
        )),
        32 => {
            let mut octets = [0_u8; 16];
            for (index, chunk) in octets.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let group =
                    u32::from_str_radix(&address_hex[index * 8..(index + 1) * 8], 16).ok()?;
                chunk.copy_from_slice(&group.to_le_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some((
        u16::from_str_radix(port_hex, 16).ok()?,
        ListenerSnapshot {
            address,
            id: columns[9].parse().ok()?,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: &str = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1E61 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 100 0 0 10 0
   1: 0100007F:0050 00000000:0000 01 00000000:00000000 00:00000000 00000000  1000        0 12346 1 0000000000000000 100 0 0 10 0";
    const TCP6: &str = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:1E61 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 22345 1 0000000000000000 100 0 0 10 0";

    #[test]
    fn extracts_only_listeners_on_the_requested_port() {
        let listeners = listeners_on_port(TCP, ConfiguredServerPort::try_new(7777).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(listeners.len(), 1);
        assert_eq!(listeners[0].address, Ipv4Addr::LOCALHOST);
        assert_eq!(listeners[0].id, 12345);
        assert!(
            listeners_on_port(TCP, ConfiguredServerPort::try_new(80).unwrap())
                .next()
                .is_none()
        );
    }

    #[test]
    fn extracts_ipv6_loopback_listener() {
        let listeners = listeners_on_port(TCP6, ConfiguredServerPort::try_new(7777).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(listeners.len(), 1);
        assert_eq!(listeners[0].address, Ipv6Addr::LOCALHOST);
        assert_eq!(listeners[0].id, 22345);
    }

    #[test]
    fn parses_socket_inode_links() {
        assert_eq!(socket_inode(Path::new("socket:[12345]")), Some(12345));
        assert_eq!(socket_inode(Path::new("pipe:[12345]")), None);
    }
}
