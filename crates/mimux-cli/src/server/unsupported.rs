use std::path::Path;

use mimux_models::connections::ConfiguredServerPort;

use super::{ServerSnapshot, UdpSocketSnapshot};
use crate::error::Error;

pub(super) fn inspect(_port: ConfiguredServerPort) -> Result<ServerSnapshot, Error> {
    Err(Error::Unavailable(
        "server health inspection is unsupported on this platform".to_owned(),
    ))
}

pub(super) fn udp_sockets(_port: ConfiguredServerPort) -> Result<Vec<UdpSocketSnapshot>, Error> {
    Err(Error::Unavailable(
        "UDP socket inspection is unsupported on this platform".to_owned(),
    ))
}

pub(super) fn database_holders(_database: &Path) -> Result<Vec<i32>, Error> {
    Err(Error::Unavailable(
        "open-database inspection is unsupported on this platform".to_owned(),
    ))
}
