use mimux_models::resource_monitors::traffic::TrafficUsage;

/// Reads the server's running traffic tally: each client's totals since the server started,
/// those of closed connections included.
pub trait TrafficReader: Send + Sync + 'static {
    fn read_traffic(&self) -> TrafficUsage;
}
