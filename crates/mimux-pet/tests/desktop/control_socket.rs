//! Desktop helpers that talk to Mimo's control socket as the settings picker does, and read
//! the settings he publishes.

use std::{fs, io, os::unix::net::UnixDatagram};

use super::{CHOOSE_FLOOR, CHOOSE_WALK_RANGE, Desktop, wait_for};

#[test]
#[ignore = "requires Xvfb and xdotool; run `just pet desktop`"]
fn pet_look_changes_live_and_survives_restart() -> anyhow::Result<()> {
    let mut desktop = Desktop::new()?;
    let pet = wait_for("Mimo appears", || desktop.window(b"Mimo"))?;
    desktop.published("look", &serde_json::json!("violet-radio-bot"))?;
    let mint = [0xbd, 0xd6, 0x48, 255];
    let coral = [0x61, 0x73, 0xee, 255];
    for (look, pixel) in [("mint-sprout", mint), ("coral-owl", coral)] {
        desktop.request(&format!(r#"{{"request":"set-look","look":"{look}"}}"#))?;
        desktop.published("look", &serde_json::json!(look))?;
        wait_for(&format!("Mimo paints {look} in place"), || {
            Ok(desktop
                .pixels(pet)?
                .as_chunks::<4>()
                .0
                .contains(&pixel)
                .then_some(()))
        })?;
    }
    desktop.restart()?;
    let pet = wait_for("Mimo reappears", || desktop.window(b"Mimo"))?;
    desktop.published("look", &serde_json::json!("coral-owl"))?;
    wait_for("Mimo starts as the coral owl", || {
        Ok(desktop
            .pixels(pet)?
            .as_chunks::<4>()
            .0
            .contains(&coral)
            .then_some(()))
    })
}

impl Desktop {
    /// Sends `request` to Mimo's control socket, as the settings picker does, and waits until
    /// he has carried it out.
    pub(super) fn request(&self, request: &str) -> anyhow::Result<()> {
        let handled_before = self.requests_handled()?;
        let socket_path = self.directory.path().join("mimux-pet/desk.sock");
        let socket = UnixDatagram::unbound()?;
        wait_for("Mimo takes settings requests", || {
            match socket.send_to(request.as_bytes(), &socket_path) {
                Ok(_) => Ok(Some(())),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    Ok(None)
                }
                Err(error) => Err(error.into()),
            }
        })?;
        wait_for(&format!("Mimo carries out {request}"), || {
            Ok((self.requests_handled()? > handled_before).then_some(()))
        })
    }

    /// How many settings requests the running pet has carried out, as it last published.
    pub(super) fn requests_handled(&self) -> anyhow::Result<u64> {
        Ok(self
            .published_value("requestsHandled")?
            .and_then(|value| value.as_u64())
            .unwrap_or_default())
    }

    /// The value at `key` of what Mimo last published, or `None` while he publishes nothing.
    pub(super) fn published_value(&self, key: &str) -> anyhow::Result<Option<serde_json::Value>> {
        let path = self.directory.path().join("mimux-pet/desk-settings.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(None);
        };
        let mut settings: serde_json::Value = serde_json::from_str(&text)?;
        Ok(settings.get_mut(key).map(serde_json::Value::take))
    }

    /// Waits until the settings Mimo publishes for the settings picker hold `value` at `key`.
    pub(super) fn published(&self, key: &str, value: &serde_json::Value) -> anyhow::Result<()> {
        wait_for(&format!("Mimo publishes {key} = {value}"), || {
            Ok((self.published_value(key)?.as_ref() == Some(value)).then_some(()))
        })
    }

    pub(super) fn choose_floor(&self, floor_y: i32) -> anyhow::Result<()> {
        self.request(CHOOSE_FLOOR)?;
        wait_for("floor picker opens", || self.window(b"Mimo walking bounds"))?;
        self.input(&["mousemove", "200", &floor_y.to_string(), "click", "1"])?;
        wait_for("floor selection closes", || {
            Ok(self.window(b"Mimo walking bounds")?.is_none().then_some(()))
        })
    }

    pub(super) fn choose_walk_range(&self, from: i32, to: i32) -> anyhow::Result<()> {
        self.request(CHOOSE_WALK_RANGE)?;
        wait_for("range picker opens", || self.window(b"Mimo walking bounds"))?;
        self.input(&[
            "mousemove",
            &from.to_string(),
            "300",
            "mousedown",
            "1",
            "mousemove",
            &to.to_string(),
            "300",
            "mouseup",
            "1",
        ])?;
        wait_for("range selection closes", || {
            Ok(self.window(b"Mimo walking bounds")?.is_none().then_some(()))
        })
    }

    pub(super) fn set_scale(&self, percentage: u16) -> anyhow::Result<()> {
        let factor = f64::from(percentage) / 100.0;
        self.request(&format!(r#"{{"request":"set-scale","scale":{factor}}}"#))
    }

    pub(super) fn set_widget_scale(&self, percentage: u16) -> anyhow::Result<()> {
        self.request(&format!(
            r#"{{"request":"set-usage-scale","scale":{percentage}}}"#
        ))
    }
}
