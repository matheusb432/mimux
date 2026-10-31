use std::{
    collections::HashMap,
    fs::File,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

use anyhow::Context;
use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    zvariant::{OwnedValue, Structure, Value},
};

use super::{Process, bus_address, wait_for};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

pub(super) struct SessionBus {
    pub connection: Connection,
    registrations: mpsc::Receiver<String>,
    _process: Process,
}

impl SessionBus {
    pub fn start(directory: &Path) -> anyhow::Result<Self> {
        let address = bus_address(directory);
        let output = directory.join("bus-address");
        let process = Process(
            Command::new("dbus-daemon")
                .args([
                    "--session",
                    "--nofork",
                    "--print-address=1",
                    &format!("--address={address}"),
                ])
                .stdout(File::create(&output)?)
                .stderr(Stdio::null())
                .spawn()?,
        );
        wait_for("isolated session bus", || {
            Ok((!std::fs::read_to_string(&output)?.is_empty()).then_some(()))
        })?;
        let (registrations_tx, registrations) = mpsc::channel();
        let connection = Builder::address(address.as_str())?
            .method_timeout(Duration::from_secs(2))
            .serve_at(
                WATCHER_PATH,
                Watcher {
                    registrations: registrations_tx,
                    items: Vec::new(),
                },
            )?
            .build()?;
        Ok(Self {
            connection,
            registrations,
            _process: process,
        })
    }

    pub fn start_watcher(&self) -> anyhow::Result<String> {
        self.connection.request_name(WATCHER_NAME)?;
        self.registrations
            .recv_timeout(Duration::from_secs(5))
            .context("Clawd did not register with the tray host")
    }

    pub fn stop_watcher(&self) -> anyhow::Result<()> {
        self.connection.release_name(WATCHER_NAME)?;
        Ok(())
    }

    pub fn items(&self) -> anyhow::Result<Vec<String>> {
        Ok(zbus::blocking::fdo::DBusProxy::new(&self.connection)?
            .list_names()?
            .into_iter()
            .map(|name| name.to_string())
            .filter(|name| name.starts_with("org.kde.StatusNotifierItem-"))
            .collect())
    }

    pub fn activate(&self, service: &str, label: &str) -> anyhow::Result<()> {
        let proxy = Proxy::new(
            &self.connection,
            service,
            "/MenuBar",
            "com.canonical.dbusmenu",
        )?;
        let (id, _) = wait_for("tray menu item", || self.item(service, label))?;
        proxy.call::<_, _, ()>("Event", &(id, "clicked", Value::from(0_i32), 0_u32))?;
        Ok(())
    }

    pub fn checked(&self, service: &str, label: &str, expected: bool) -> anyhow::Result<()> {
        wait_for("tray checkmark reflects the windows", || {
            Ok(self.item(service, label)?.and_then(|(_, properties)| {
                let state = i32::try_from(properties.get("toggle-state")?).ok()?;
                (state == i32::from(expected)).then_some(())
            }))
        })
    }

    fn item(
        &self,
        service: &str,
        label: &str,
    ) -> anyhow::Result<Option<(i32, HashMap<String, OwnedValue>)>> {
        let proxy = Proxy::new(
            &self.connection,
            service,
            "/MenuBar",
            "com.canonical.dbusmenu",
        )?;
        let (_, (_, _, children)): (u32, Layout) =
            proxy.call("GetLayout", &(0_i32, -1_i32, Vec::<&str>::new()))?;
        find_item(children, label)
    }
}

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn find_item(
    children: Vec<OwnedValue>,
    label: &str,
) -> anyhow::Result<Option<(i32, HashMap<String, OwnedValue>)>> {
    for child in children {
        let (id, properties, children): Layout = Structure::try_from(child)?.try_into()?;
        if properties
            .get("label")
            .and_then(|value| <&str>::try_from(value).ok())
            == Some(label)
        {
            return Ok(Some((id, properties)));
        }
        if let Some(item) = find_item(children, label)? {
            return Ok(Some(item));
        }
    }
    Ok(None)
}

struct Watcher {
    registrations: mpsc::Sender<String>,
    items: Vec<String>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&mut self, service: String) {
        let _ = self.registrations.send(service.clone());
        if !self.items.contains(&service) {
            self.items.push(service);
        }
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.clone()
    }

    #[zbus(property)]
    #[expect(
        clippy::unused_self,
        reason = "D-Bus properties require an instance method"
    )]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    #[expect(
        clippy::unused_self,
        reason = "D-Bus properties require an instance method"
    )]
    fn protocol_version(&self) -> i32 {
        0
    }
}
