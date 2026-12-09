use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
};

use super::LanRuntime;
use crate::webtransport::{
    ListenerAddressChoice, TransportRuntime,
    test_support::{StandInLanAddresses, udp_port_held, udp_port_released},
};

// Linux routes all of 127.0.0.0/8 to loopback, so this stands in for a LAN address.
const LAN_STAND_IN: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 3));

async fn migrated_database(data_home: &std::path::Path) -> anyhow::Result<sqlx::SqlitePool> {
    let database_path = mimux_infra::db::database_path_in(data_home);
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path).await?;
    mimux_infra::db::migrate_database(&database_path, &migration_pool).await?;
    migration_pool.close().await;
    mimux_infra::db::build_runtime_pool(&database_path).await
}

#[tokio::test]
async fn the_stream_listener_binds_the_lan_addresses_while_the_lan_listener_serves()
-> anyhow::Result<()> {
    let data_home = tempfile::tempdir()?;
    let transport = TransportRuntime::bind(
        ListenerAddressChoice::Routed {
            loopback: Ipv4Addr::LOCALHOST.into(),
        },
        0,
        Arc::new(StandInLanAddresses::new(vec![LAN_STAND_IN])),
    )
    .await?;
    let lan = LanRuntime::new(
        migrated_database(data_home.path()).await?,
        transport.clone(),
    )
    .await?;
    let application = Arc::new(axum::Router::new());
    lan.initialize(&application).await?;
    let lan_port = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?
        .local_addr()?
        .port();

    lan.enable(Some(lan_port)).await?;
    assert!(udp_port_held(LAN_STAND_IN, transport.port()));
    lan.disable().await?;
    assert!(udp_port_released(LAN_STAND_IN, transport.port()).await);
    Ok(())
}
