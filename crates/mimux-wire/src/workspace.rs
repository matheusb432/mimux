//! The workspace replication contracts outside the gRPC services: the environment a peer's
//! `ssh` gives `mimux workspace watch`.

#[cfg(feature = "grpc")]
pub mod watch_environment;
