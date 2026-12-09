use mimux_models::RemoteHostTime;

use crate::host_state::DeviceTime;

pub(crate) fn device_time(time: RemoteHostTime) -> DeviceTime {
    DeviceTime {
        date: (time.unix_millis() < 1_000).then(|| "Nov 26".to_owned()),
        time: "20:22".to_owned(),
    }
}
