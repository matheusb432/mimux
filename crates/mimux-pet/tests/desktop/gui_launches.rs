//! Desktop helpers that read the mimux-gui stand-in's launches and the startup notifications
//! Clawd broadcasts for them.

use std::{fs, path::Path, process::Command};

use anyhow::Context;
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask},
    },
};

use super::{Desktop, GUI_STAND_IN_NAME, wait_for};

const STARTUP_BEGIN_ATOM: &[u8] = b"_NET_STARTUP_INFO_BEGIN";
const STARTUP_CONTINUATION_ATOM: &[u8] = b"_NET_STARTUP_INFO";

/// One run of the mimux-gui stand-in: its process, the startup ID it was handed, and its
/// arguments.
#[derive(Debug)]
pub(super) struct GuiLaunch {
    pub(super) process_id: u32,
    pub(super) startup_id: String,
    pub(super) arguments: String,
}

impl Desktop {
    /// Every run of the mimux-gui stand-in so far.
    pub(super) fn gui_launches(&self) -> anyhow::Result<Vec<GuiLaunch>> {
        let path = self
            .directory
            .path()
            .join(format!("{GUI_STAND_IN_NAME}.launches"));
        let record = fs::read_to_string(path).unwrap_or_default();
        record
            .lines()
            .map(|line| {
                let mut fields = line.splitn(3, '\t');
                let mut field = || fields.next().context("a launch records three fields");
                Ok(GuiLaunch {
                    process_id: field()?.parse()?,
                    startup_id: field()?.to_owned(),
                    arguments: field()?.to_owned(),
                })
            })
            .collect()
    }

    /// Lets the next run of the mimux-gui stand-in keep running, as a launch that becomes the
    /// mimux-gui window does, until `release_gui_launch`.
    pub(super) fn hold_next_gui_launch(&self) -> anyhow::Result<()> {
        let hold = self
            .directory
            .path()
            .join(format!("{GUI_STAND_IN_NAME}.hold"));
        let status = Command::new("touch").arg(hold).status()?;
        anyhow::ensure!(status.success(), "could not hold the next mimux-gui launch");
        Ok(())
    }

    pub(super) fn release_gui_launch(&self, launch: &GuiLaunch) -> anyhow::Result<()> {
        fs::remove_file(
            self.directory
                .path()
                .join(format!("{GUI_STAND_IN_NAME}.held.{}", launch.process_id)),
        )?;
        let process = Path::new("/proc").join(launch.process_id.to_string());
        wait_for("the released mimux-gui launch exits", || {
            Ok((!process.exists()).then_some(()))
        })
    }

    /// Waits for the `count`th run of the mimux-gui stand-in and returns it.
    pub(super) fn gui_launch(&self, count: usize) -> anyhow::Result<GuiLaunch> {
        wait_for("Clawd runs mimux-gui", || {
            let mut launches = self.gui_launches()?;
            Ok((launches.len() >= count).then(|| launches.swap_remove(count - 1)))
        })
    }

    /// The command line mimux-gui gets to open `session` on this desktop's server.
    pub(super) fn gui_open_arguments(&self, session: &str) -> String {
        format!("--port {} open -- {session}", self.mimux.port())
    }

    /// Delivers the startup notification messages clients broadcast on the root window from now
    /// on to `startup_messages`.
    pub(super) fn watch_startup_messages(&self) -> anyhow::Result<()> {
        self.conn
            .change_window_attributes(
                self.root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )?
            .check()?;
        Ok(())
    }

    /// The startup notification messages broadcast since the last call, each reassembled from
    /// its client messages.
    pub(super) fn startup_messages(&self) -> anyhow::Result<Vec<String>> {
        let begin = self
            .conn
            .intern_atom(false, STARTUP_BEGIN_ATOM)?
            .reply()?
            .atom;
        let continuation = self
            .conn
            .intern_atom(false, STARTUP_CONTINUATION_ATOM)?
            .reply()?
            .atom;
        let mut messages = Vec::new();
        let mut partial: Vec<u8> = Vec::new();
        while let Some(event) = self.conn.poll_for_event()? {
            let Event::ClientMessage(message) = event else {
                continue;
            };
            if message.type_ == begin {
                partial.clear();
            } else if message.type_ != continuation {
                continue;
            }
            let bytes = message.data.as_data8();
            let end = bytes.iter().position(|&byte| byte == 0);
            partial.extend_from_slice(&bytes[..end.unwrap_or(bytes.len())]);
            if end.is_some() {
                messages.push(String::from_utf8(std::mem::take(&mut partial))?);
            }
        }
        Ok(messages)
    }
}

/// Asserts that `launch` carries a startup ID that ends in a click's X time and that Clawd
/// announced it to the window manager among `messages`.
pub(super) fn assert_announced(launch: &GuiLaunch, messages: &[String]) {
    let time = launch
        .startup_id
        .rsplit_once("_TIME")
        .map_or_default(|(_, time)| time);
    assert!(
        !time.is_empty() && time.bytes().all(|byte| byte.is_ascii_digit()),
        "the startup ID ends in the click's time: {launch:?}"
    );
    let announcement = format!("new: ID=\"{}\"", launch.startup_id);
    assert!(
        messages
            .iter()
            .any(|message| message.starts_with(&announcement)
                && message.contains(&format!("TIMESTAMP={time}"))),
        "Clawd announces {} before the launch: {messages:?}",
        launch.startup_id
    );
}
