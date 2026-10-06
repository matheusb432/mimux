use mimux_models::connections::ConfiguredServerPort;

use super::ServerSnapshot;
use crate::error::Error;

pub(super) fn inspect(_port: ConfiguredServerPort) -> Result<ServerSnapshot, Error> {
    Err(Error::Unavailable(
        "server health inspection is unsupported on this platform".to_owned(),
    ))
}
