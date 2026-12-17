//! herdr-core paints the Unicode cells of a Kitty virtual image on attach but omits
//! the upload they reference. Keep completed direct uploads while the terminal is
//! watched. A virtual placement does not depend on the viewer's cursor position.

use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroU32,
    sync::{Arc, Mutex, PoisonError, Weak},
};

use serde_json::Value;

const TERMINALS_MAX: usize = 32;
const TERMINAL_BYTES_MAX: usize = 2 << 20;
const IMAGES_MAX: usize = 64;
const COMMAND_BYTES_MAX: usize = 4096 + 512;

#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Terminal {
    address: String,
    created_ms: u64,
    pid: u64,
}

impl Terminal {
    fn from_reply(result: &Value) -> Option<Self> {
        let terminal = &result["terminal"];
        let address = terminal["address"].as_str()?;
        if address.is_empty() || address.len() > 32 {
            return None;
        }
        Some(Self {
            address: address.to_owned(),
            created_ms: terminal["created_ms"].as_u64()?,
            pid: terminal["pid"].as_u64()?,
        })
    }
}

#[derive(Default, Debug)]
pub(super) struct Cache(Mutex<BTreeMap<Terminal, Weak<Mutex<Recording>>>>);

impl Cache {
    pub(super) fn viewer(&self, result: &Value) -> Viewer {
        let Some(terminal) = Terminal::from_reply(result) else {
            return Viewer::default();
        };
        let mut terminals = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let existing = terminals.get(&terminal).and_then(Weak::upgrade);
        let Some(recording) = existing.or_else(|| {
            terminals.retain(|_, recording| recording.strong_count() > 0);
            if terminals.len() >= TERMINALS_MAX {
                return None;
            }
            let recording = Arc::default();
            terminals.insert(terminal, Arc::downgrade(&recording));
            Some(recording)
        }) else {
            return Viewer::default();
        };
        Viewer {
            recording: Some(recording),
            writer: Arc::default(),
            first_paint: true,
        }
    }
}

#[derive(Default)]
pub(super) struct Viewer {
    recording: Option<Arc<Mutex<Recording>>>,
    writer: Arc<()>,
    first_paint: bool,
}

impl Viewer {
    /// The interactive channel can see an upload before the observer's first snapshot.
    pub(super) fn before_paint(&self, bytes: &[u8]) {
        if let Some(recording) = &self.recording {
            recording
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observe_from(&self.writer, bytes);
        }
    }

    pub(super) fn output(&mut self, bytes: Vec<u8>) -> Vec<u8> {
        let Some(recording) = &self.recording else {
            return bytes;
        };
        let mut recording = recording.lock().unwrap_or_else(PoisonError::into_inner);
        let mut prefix = Vec::new();
        if std::mem::take(&mut self.first_paint) {
            for image in &recording.images {
                prefix.extend_from_slice(&image.bytes);
            }
        }
        recording.observe_from(&self.writer, &bytes);
        drop(recording);
        if prefix.is_empty() {
            return bytes;
        }
        prefix.extend_from_slice(&bytes);
        prefix
    }
}

#[derive(Default)]
struct Recording {
    writer: Weak<()>,
    scan: Scan,
    pending: Option<Image>,
    images: VecDeque<Image>,
}

#[derive(Default)]
enum Scan {
    #[default]
    Text,
    Escape,
    Application,
    Graphics(Vec<u8>),
    End(Vec<u8>),
}

struct Image {
    id: NonZeroU32,
    bytes: Vec<u8>,
}

impl Recording {
    fn observe_from(&mut self, writer: &Arc<()>, bytes: &[u8]) {
        // The viewers get copies of the same stream with different frame boundaries.
        // Let one of them assemble chunks, and discard its partial command on handoff.
        if self.writer.strong_count() == 0 {
            self.writer = Arc::downgrade(writer);
            self.scan = Scan::default();
            self.pending = None;
        }
        if self.writer.as_ptr() == Arc::as_ptr(writer) {
            self.observe(bytes);
        }
    }

    fn observe(&mut self, bytes: &[u8]) {
        if matches!(self.scan, Scan::Text) && !bytes.contains(&0x1b) {
            return;
        }
        for &byte in bytes {
            self.scan = match (std::mem::take(&mut self.scan), byte) {
                (Scan::Graphics(command), 0x1b) => Scan::End(command),
                (Scan::End(_), 0x1b) => {
                    self.pending = None;
                    Scan::Escape
                }
                (_, 0x1b) => Scan::Escape,
                (Scan::Escape, b'_') => Scan::Application,
                (Scan::Escape, b'c') => {
                    self.images.clear();
                    self.pending = None;
                    Scan::Text
                }
                (Scan::Application, b'G') => Scan::Graphics(Vec::new()),
                (Scan::Graphics(mut command), _) if command.len() < COMMAND_BYTES_MAX => {
                    command.push(byte);
                    Scan::Graphics(command)
                }
                (Scan::End(command), b'\\') => {
                    self.apply(&command);
                    Scan::Text
                }
                (Scan::Graphics(_) | Scan::End(_), _) => {
                    self.pending = None;
                    Scan::Text
                }
                _ => Scan::Text,
            };
        }
    }

    fn apply(&mut self, command: &[u8]) {
        let pending = self.pending.take();
        let Ok(text) = std::str::from_utf8(command) else {
            return;
        };
        let (header, data) = text.split_once(';').unwrap_or((text, ""));
        let field = |key: &str| header.split(',').find_map(|field| field.strip_prefix(key));
        let id = field("i=").and_then(|value| value.parse::<NonZeroU32>().ok());
        let action = field("a=");
        if action == Some("d") {
            match field("d=") {
                Some("i" | "I") => self.images.retain(|image| Some(image.id) != id),
                None | Some("a" | "A") => self.images.clear(),
                _ => {}
            }
            return;
        }
        if action != Some("p") && action != Some("q") && id.is_some() {
            self.images.retain(|image| Some(image.id) != id);
        }
        let Some(packet) = Packet::from_command(header, data) else {
            return;
        };
        let mut image = match (id, action) {
            (Some(id), Some("T")) if field("U=") == Some("1") => Image {
                id,
                bytes: Vec::new(),
            },
            (Some(id), Some("p")) if field("U=") == Some("1") && data.is_empty() => {
                let Some(index) = self.images.iter().position(|image| image.id == id) else {
                    return;
                };
                let Some(image) = self.images.remove(index) else {
                    return;
                };
                image
            }
            (None, None)
                if header
                    .split(',')
                    .all(|key| key.starts_with("m=") || key.starts_with("q=")) =>
            {
                let Some(image) = pending else {
                    return;
                };
                image
            }
            _ => return,
        };
        let size = image.bytes.len() + packet.0.len();
        if size > TERMINAL_BYTES_MAX {
            return;
        }
        let mut total = self
            .images
            .iter()
            .map(|image| image.bytes.len())
            .sum::<usize>()
            + size;
        while total > TERMINAL_BYTES_MAX || self.images.len() >= IMAGES_MAX {
            let Some(removed) = self.images.pop_front() else {
                return;
            };
            total -= removed.bytes.len();
        }
        image.bytes.extend_from_slice(&packet.0);
        if field("m=") == Some("1") {
            self.pending = Some(image);
        } else {
            self.images.push_back(image);
        }
    }
}

/// A direct image command that can be replayed without reading a file on the viewer's
/// computer, inserting terminal controls from the payload, or sending another reply.
struct Packet(Vec<u8>);

impl Packet {
    fn from_command(header: &str, data: &str) -> Option<Self> {
        if !data
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(&byte))
        {
            return None;
        }
        let mut bytes = b"\x1b_Gq=2".to_vec();
        let mut seen = [false; 128];
        for field in header.split(',') {
            let (key, value) = field.split_once('=')?;
            let [byte] = *key.as_bytes() else {
                return None;
            };
            if std::mem::replace(seen.get_mut(usize::from(byte))?, true) {
                return None;
            }
            match (key, value) {
                ("q", "0" | "1" | "2") => continue,
                ("a", "T" | "p")
                | ("t", "d")
                | ("f", "24" | "32" | "100")
                | ("m", "0" | "1")
                | ("U", "1") => {}
                (
                    "i" | "p" | "c" | "r" | "s" | "v" | "x" | "y" | "w" | "h" | "X" | "Y" | "C",
                    number,
                ) if number.parse::<u32>().is_ok() => {}
                ("z", number) if number.parse::<i32>().is_ok() => {}
                _ => return None,
            }
            bytes.push(b',');
            bytes.extend_from_slice(field.as_bytes());
        }
        bytes.push(b';');
        bytes.extend_from_slice(data.as_bytes());
        bytes.extend_from_slice(b"\x1b\\");
        Some(Self(bytes))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Cache;

    const FIRST: &[u8] = b"\x1b_Ga=T,U=1,q=1,f=24,i=7,s=2,v=1,m=1;/wAA\x1b\\";
    const LAST: &[u8] = b"\x1b_Gm=0;AP8A\x1b\\";
    const PAINT: &[u8] = b"\x18screen";
    const REPLAY: &[u8] =
        b"\x1b_Gq=2,a=T,U=1,f=24,i=7,s=2,v=1,m=1;/wAA\x1b\\\x1b_Gq=2,m=0;AP8A\x1b\\";

    fn terminal(created: u64) -> serde_json::Value {
        json!({"terminal": {"address":"t5","pid":12,"created_ms":created}})
    }

    #[test]
    fn images_sent_while_the_observer_attaches_precede_its_paint() {
        let cache = Cache::default();
        let mut live = cache.viewer(&terminal(1));
        live.before_paint(FIRST);
        live.before_paint(LAST);
        assert_eq!(live.output(PAINT.to_vec()), [REPLAY, PAINT].concat());
        assert_eq!(live.output(PAINT.to_vec()), PAINT);
    }

    #[test]
    fn late_viewer_gets_complete_silent_image_before_paint_once() {
        let cache = Cache::default();
        let mut live = cache.viewer(&terminal(1));
        for &byte in FIRST {
            assert_eq!(live.output(vec![byte]), [byte]);
        }
        let mut other = cache.viewer(&terminal(1));
        assert_eq!(other.output(PAINT.to_vec()), PAINT);
        assert_eq!(live.output(LAST.to_vec()), LAST);
        assert_eq!(other.output(LAST.to_vec()), LAST);
        let mut late = cache.viewer(&terminal(1));
        assert_eq!(late.output(PAINT.to_vec()), [REPLAY, PAINT].concat());
        assert_eq!(late.output(PAINT.to_vec()), PAINT);
        assert_eq!(cache.viewer(&terminal(2)).output(PAINT.to_vec()), PAINT);
        drop((live, other, late));
        assert_eq!(cache.viewer(&terminal(1)).output(PAINT.to_vec()), PAINT);
    }

    #[test]
    fn handoff_preserves_completed_images_and_discards_unfinished_transfers() {
        let cache = Cache::default();
        let mut writer = cache.viewer(&terminal(1));
        let mut observer = cache.viewer(&terminal(1));
        writer.output([FIRST, LAST].concat());
        observer.output(PAINT.to_vec());
        writer.output(b"\x1b_Ga=T,U=1,i=8,m=1;AAAA\x1b\\".to_vec());
        drop(writer);
        observer.output(LAST.to_vec());
        assert_eq!(
            cache.viewer(&terminal(1)).output(PAINT.to_vec()),
            [REPLAY, PAINT].concat()
        );
        observer.output(b"\x1b_Ga=d,d=i,i=7\x1b\\".to_vec());
        assert_eq!(cache.viewer(&terminal(1)).output(PAINT.to_vec()), PAINT);
    }

    #[test]
    fn an_oversized_transfer_is_dropped_without_replaying_a_partial_image() {
        let cache = Cache::default();
        let mut writer = cache.viewer(&terminal(1));
        writer.output(FIRST.to_vec());
        let part = format!("\x1b_Gm=1;{}\x1b\\", "A".repeat(4096));
        for _ in 0..super::TERMINAL_BYTES_MAX / 4096 {
            writer.output(part.as_bytes().to_vec());
        }
        writer.output(LAST.to_vec());
        assert_eq!(cache.viewer(&terminal(1)).output(PAINT.to_vec()), PAINT);
    }

    #[test]
    fn deletes_replacements_and_resets_invalidate_previous_image() {
        for invalidation in [
            b"\x1b_Ga=d,d=i,i=7\x1b\\".as_slice(),
            b"\x1b_Ga=d,d=A\x1b\\",
            b"\x1bc",
            b"\x1b_Ga=T,i=7,f=24;/wAA\x1b\\",
            b"\x1b_Ga=T,i=7,U=1,t=f;L3RtcA==\x1b\\",
            b"\x1b_Ga=T,i=7,U=1;AAAA\x07\x1b\\",
        ] {
            let cache = Cache::default();
            let mut live = cache.viewer(&terminal(1));
            live.output([FIRST, LAST, invalidation].concat());
            assert_eq!(cache.viewer(&terminal(1)).output(PAINT.to_vec()), PAINT);
        }
    }
}
