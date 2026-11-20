use std::time::Duration;

use mimux_models::resource_monitors::{
    report::ReportTopCount, sample::sample_resources, snapshot::ResourceSnapshot,
};

use crate::ports::{ResourceReadError, ResourceReader, TrafficReader};

/// How long apart the two readings a snapshot measures CPU shares between are.
pub const RESOURCE_SNAPSHOT_WINDOW: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct GetResourceSnapshot {
    pub top: ReportTopCount,
}

/// Reads twice, [`RESOURCE_SNAPSHOT_WINDOW`] apart, and samples the second reading against the
/// first, with the traffic tally as of the second.
#[cqrsy::query]
pub async fn execute(
    query: GetResourceSnapshot,
    reader: &impl ResourceReader,
    traffic: &impl TrafficReader,
) -> Result<ResourceSnapshot, ResourceReadError> {
    let first = reader.read_resources().await?;
    let baseline = sample_resources(&first, None).baseline;
    tokio::time::sleep(RESOURCE_SNAPSHOT_WINDOW).await;
    let second = reader.read_resources().await?;
    let traffic = traffic.read_traffic();
    let window = second.uptime.saturating_sub(first.uptime);
    let sample = sample_resources(&second, Some(&baseline)).sample;
    Ok(ResourceSnapshot::new(sample, traffic, window, query.top))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::resource_monitors::CpuPercent;

    use super::*;
    use crate::resource_monitors::{
        fakes::{self, FakeReader, FakeTraffic, reading},
        get_resource_snapshot,
    };

    #[tokio::test(start_paused = true)]
    async fn a_snapshot_measures_cpu_between_its_two_readings() {
        let reader = FakeReader::new([reading(100, 1000), reading(101, 1080)]);
        let snapshot = get_resource_snapshot::execute(
            GetResourceSnapshot {
                top: ReportTopCount::DEFAULT,
            },
            &reader,
            &FakeTraffic::new([fakes::traffic(40)]),
        )
        .await
        .unwrap();
        assert_eq!(snapshot.window, Duration::from_secs(1));
        assert_eq!(snapshot.traffic, fakes::traffic(40));
        assert_eq!(
            snapshot.sample.sessions[0].cpu,
            CpuPercent::try_new(80.0).ok()
        );
    }
}
