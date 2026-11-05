//! An app's items feed: the `text/event-stream` mimux follows at [`ITEMS_FEED_PATH`] on the
//! app's socket, and the icon it reads beside it.

use mimux_models::{
    agents::AgentTime,
    apps::{
        AppLink, AppPath, AppPathError,
        items::{
            AppItem, AppItemCountLabel, AppItemDetail, AppItemId, AppItemNoun, AppItemState,
            AppItemTextError, AppItemTitle, AppItems, AppItemsPushError,
        },
    },
};
use serde::Deserialize;
use thiserror::Error;

pub const ITEMS_FEED_PATH: &str = "/mimux/v1/items";
pub const ICON_PATH: &str = "/mimux/v1/icon";
/// Bounds one event's data, a single line of JSON.
pub const ITEMS_EVENT_DATA_BYTES_MAX: usize = 512 * 1024;
const ITEMS_EVENT_NAME: &[u8] = b"items";
/// The longest line worth reading: a data line holding the whole bound.
const LINE_BYTES_MAX: usize = ITEMS_EVENT_DATA_BYTES_MAX + b"data: ".len();

/// One event of the feed that mimux reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ItemsFeedEvent {
    /// An `items` event's data, a snapshot for [`decode_items`].
    Items(Vec<u8>),
    /// An `items` event whose data passed [`ITEMS_EVENT_DATA_BYTES_MAX`], which was discarded.
    Oversized,
}

/// An event's data so far.
#[derive(Debug, Default)]
enum EventData {
    #[default]
    Empty,
    Held(Vec<u8>),
    /// Passed [`ITEMS_EVENT_DATA_BYTES_MAX`]; the rest of the event is skipped.
    Oversized,
}

/// Splits the feed's bytes into its `items` events, holding at most one event's data, and
/// ignoring comments, other fields and other events.
#[derive(Debug, Default)]
pub struct ItemsFeedReader {
    line: Vec<u8>,
    /// The current line passed [`LINE_BYTES_MAX`]; its remaining bytes are skipped.
    line_oversized: bool,
    /// A line ended with a carriage return, so a line feed right after it ends nothing.
    after_carriage_return: bool,
    name_is_items: bool,
    data: EventData,
}

impl ItemsFeedReader {
    /// Reads `chunk`, returning the events it completed.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<ItemsFeedEvent> {
        let mut events = Vec::new();
        for &byte in chunk {
            let after_carriage_return = std::mem::take(&mut self.after_carriage_return);
            match byte {
                b'\n' if after_carriage_return => {}
                b'\n' | b'\r' => {
                    self.after_carriage_return = byte == b'\r';
                    self.end_line(&mut events);
                }
                _ if self.line_oversized => {}
                _ if self.line.len() == LINE_BYTES_MAX => {
                    self.line_oversized = true;
                    self.line.clear();
                }
                _ => self.line.push(byte),
            }
        }
        events
    }

    fn end_line(&mut self, events: &mut Vec<ItemsFeedEvent>) {
        if std::mem::take(&mut self.line_oversized) {
            self.data = EventData::Oversized;
            return;
        }
        let mut line = std::mem::take(&mut self.line);
        if line.is_empty() {
            self.dispatch(events);
        } else if !line.starts_with(b":") {
            let (field, value) = match line.iter().position(|&byte| byte == b':') {
                Some(colon) => {
                    let value = &line[colon + 1..];
                    (&line[..colon], value.strip_prefix(b" ").unwrap_or(value))
                }
                None => (&line[..], &[][..]),
            };
            match field {
                b"event" => self.name_is_items = value == ITEMS_EVENT_NAME,
                b"data" => self.append_data(value),
                _ => {}
            }
        }
        line.clear();
        self.line = line;
    }

    fn append_data(&mut self, value: &[u8]) {
        self.data = match std::mem::take(&mut self.data) {
            EventData::Empty if value.len() <= ITEMS_EVENT_DATA_BYTES_MAX => {
                EventData::Held(value.to_vec())
            }
            EventData::Held(mut data)
                if data.len() + 1 + value.len() <= ITEMS_EVENT_DATA_BYTES_MAX =>
            {
                data.push(b'\n');
                data.extend_from_slice(value);
                EventData::Held(data)
            }
            EventData::Empty | EventData::Held(_) | EventData::Oversized => EventData::Oversized,
        };
    }

    fn dispatch(&mut self, events: &mut Vec<ItemsFeedEvent>) {
        let is_items = std::mem::take(&mut self.name_is_items);
        match std::mem::take(&mut self.data) {
            EventData::Held(data) if is_items => events.push(ItemsFeedEvent::Items(data)),
            EventData::Oversized if is_items => events.push(ItemsFeedEvent::Oversized),
            EventData::Empty | EventData::Held(_) | EventData::Oversized => {}
        }
    }
}

/// A snapshot with the items it kept, and why it dropped any.
#[derive(Debug)]
pub struct DecodedItems {
    pub items: AppItems,
    pub problems: Vec<ItemsSnapshotProblem>,
}

/// Part of a snapshot mimux dropped while keeping the rest.
#[derive(Debug, Error)]
pub enum ItemsSnapshotProblem {
    #[error("item {index} was dropped: {reason}")]
    InvalidItem {
        index: usize,
        #[source]
        reason: InvalidAppItem,
    },
    #[error("item {index} was dropped: its ID repeats an earlier item's")]
    RepeatedId { index: usize },
    #[error("{dropped} items past the first 200 were dropped")]
    TooMany { dropped: usize },
    #[error("the count label was ignored: {0}")]
    InvalidCountLabel(String),
}

#[derive(Debug, Error)]
pub enum InvalidAppItem {
    #[error("{0}")]
    Shape(String),
    #[error(transparent)]
    Text(#[from] AppItemTextError),
    #[error("its state is not `needs_you`, `working` or `done`")]
    State,
    #[error("its `since` is not an RFC 3339 time")]
    Since,
    #[error("its path is not an absolute path of up to 4096 bytes")]
    Path,
    #[error("its link is not a relative path under the app's root")]
    Link,
}

/// The snapshot is not a JSON object with an `items` array.
#[derive(Debug, Error)]
#[error("the items snapshot is not valid: {0}")]
pub struct ItemsSnapshotError(#[source] serde_json::Error);

#[derive(Deserialize)]
struct RawSnapshot {
    items: Vec<serde_json::Value>,
    #[serde(default)]
    count_label: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawItem {
    id: String,
    title: String,
    #[serde(default)]
    detail: Option<String>,
    state: String,
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    path: Option<String>,
    link: String,
}

#[derive(Deserialize)]
struct RawCountLabel {
    one: String,
    other: String,
}

/// Decodes one `items` event's data, keeping the first [`mimux_models::apps::items::APP_ITEMS_MAX`]
/// valid items with distinct IDs and ignoring unknown fields.
pub fn decode_items(data: &[u8]) -> Result<DecodedItems, ItemsSnapshotError> {
    let snapshot: RawSnapshot = serde_json::from_slice(data).map_err(ItemsSnapshotError)?;
    let mut problems = Vec::new();
    let count_label = snapshot.count_label.and_then(|label| {
        count_label(label)
            .map_err(|reason| problems.push(ItemsSnapshotProblem::InvalidCountLabel(reason)))
            .ok()
    });
    let mut items = AppItems::new(count_label);
    let total = snapshot.items.len();
    for (index, value) in snapshot.items.into_iter().enumerate() {
        let item = match item(value) {
            Ok(item) => item,
            Err(reason) => {
                problems.push(ItemsSnapshotProblem::InvalidItem { index, reason });
                continue;
            }
        };
        match items.push(item) {
            Ok(()) => {}
            Err(AppItemsPushError::RepeatedId) => {
                problems.push(ItemsSnapshotProblem::RepeatedId { index });
            }
            Err(AppItemsPushError::Full) => {
                problems.push(ItemsSnapshotProblem::TooMany {
                    dropped: total - index,
                });
                break;
            }
        }
    }
    Ok(DecodedItems { items, problems })
}

fn count_label(value: serde_json::Value) -> Result<AppItemCountLabel, String> {
    let raw = RawCountLabel::deserialize(value).map_err(|error| error.to_string())?;
    Ok(AppItemCountLabel {
        one: AppItemNoun::try_new(raw.one).map_err(|error| error.to_string())?,
        other: AppItemNoun::try_new(raw.other).map_err(|error| error.to_string())?,
    })
}

fn item(value: serde_json::Value) -> Result<AppItem, InvalidAppItem> {
    let raw =
        RawItem::deserialize(value).map_err(|error| InvalidAppItem::Shape(error.to_string()))?;
    let state = match raw.state.as_str() {
        "needs_you" => AppItemState::NeedsYou,
        "working" => AppItemState::Working,
        "done" => AppItemState::Done,
        _ => return Err(InvalidAppItem::State),
    };
    let since = raw
        .since
        .map(|since| {
            since
                .parse::<jiff::Timestamp>()
                .map(|time| AgentTime::from_unix_micros(time.as_microsecond()))
                .map_err(|_| InvalidAppItem::Since)
        })
        .transpose()?;
    let path = match raw.path.as_deref().map(AppPath::normalize) {
        None | Some(Err(AppPathError::ParentSegment)) => None,
        Some(Ok(path)) => Some(path),
        Some(Err(AppPathError::Invalid)) => return Err(InvalidAppItem::Path),
    };
    Ok(AppItem {
        id: AppItemId::try_new(raw.id)?,
        title: AppItemTitle::try_new(raw.title)?,
        detail: AppItemDetail::try_new(raw.detail.unwrap_or_default())?,
        state,
        since,
        path,
        link: AppLink::try_new(raw.link).map_err(|_| InvalidAppItem::Link)?,
        project: None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    const ITEM: &str = r#"{"id":"dawn-chorus/2@gus","title":"Dawn chorus, round 2","detail":"dawn-chorus/2@gus · 1 of 3 picked","state":"needs_you","since":"2026-11-03T20:00:00Z","path":"/home/me/games/birdsong/","link":"rounds/dawn-chorus/2@gus/","rank":7}"#;

    fn decode(data: &str) -> DecodedItems {
        decode_items(data.as_bytes()).unwrap()
    }

    fn with_items(items: &[String]) -> String {
        format!(r#"{{"items":[{}]}}"#, items.join(","))
    }

    fn item_with(field: &str, value: &str) -> String {
        let mut item: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(ITEM).unwrap();
        item.insert(field.to_owned(), serde_json::from_str(value).unwrap());
        serde_json::Value::Object(item).to_string()
    }

    #[test]
    fn a_snapshot_keeps_its_items_and_label_and_ignores_unknown_fields() {
        let decoded = decode(&format!(
            r#"{{"count_label":{{"one":"round","other":"rounds"}},"version":3,"items":[{ITEM}]}}"#
        ));
        assert!(decoded.problems.is_empty(), "{:?}", decoded.problems);
        let label = decoded.items.count_label().unwrap();
        assert_eq!(
            (label.one.as_ref(), label.other.as_ref()),
            ("round", "rounds")
        );
        assert_eq!(decoded.items.as_slice().len(), 1);
        let item = &decoded.items.as_slice()[0];
        assert_eq!(item.id.as_ref(), "dawn-chorus/2@gus");
        assert_eq!(item.state, AppItemState::NeedsYou);
        assert_eq!(
            item.since,
            Some(AgentTime::from_unix_micros(1_793_736_000_000_000))
        );
        assert_eq!(
            item.path.as_ref().map(AsRef::as_ref),
            Some("/home/me/games/birdsong")
        );
        assert_eq!(item.link.as_ref(), "rounds/dawn-chorus/2@gus/");
        let bare = decode(&with_items(&[
            r#"{"id":"a","title":"A","state":"done","link":""}"#.to_owned(),
        ]));
        assert_eq!(bare.items.as_slice().len(), 1);
        let bare_item = &bare.items.as_slice()[0];
        assert_eq!(
            (bare_item.since, &bare_item.path, bare_item.detail.as_ref()),
            (None, &None, "")
        );
        assert!(bare.items.count_label().is_none());
    }

    #[test]
    fn invalid_items_are_dropped_and_the_rest_kept() {
        let decoded = decode(&with_items(&[
            item_with("state", r#""waiting""#),
            item_with("since", r#""yesterday""#),
            item_with("path", r#""games/birdsong""#),
            item_with("link", r#""/rounds""#),
            item_with("title", r#""""#),
            item_with("title", "5"),
            item_with("id", r#""b""#),
            item_with("id", r#""b""#),
        ]));
        let reasons: Vec<_> = decoded
            .problems
            .iter()
            .map(|problem| match problem {
                ItemsSnapshotProblem::InvalidItem { reason, .. } => match reason {
                    InvalidAppItem::Shape(_) => "shape",
                    InvalidAppItem::Text(_) => "text",
                    InvalidAppItem::State => "state",
                    InvalidAppItem::Since => "since",
                    InvalidAppItem::Path => "path",
                    InvalidAppItem::Link => "link",
                },
                ItemsSnapshotProblem::RepeatedId { .. } => "repeated",
                ItemsSnapshotProblem::TooMany { .. }
                | ItemsSnapshotProblem::InvalidCountLabel(_) => "other",
            })
            .collect();
        assert_eq!(
            reasons,
            [
                "state", "since", "path", "link", "text", "shape", "repeated"
            ]
        );
        assert_eq!(decoded.items.as_slice().len(), 1);
    }

    #[test]
    fn a_parent_segment_leaves_an_item_unmatched_rather_than_dropped() {
        let decoded = decode(&with_items(&[item_with("path", r#""/home/me/../x""#)]));
        assert!(decoded.problems.is_empty());
        assert_eq!(decoded.items.as_slice()[0].path, None);
    }

    #[test]
    fn snapshots_keep_their_first_200_items_and_ignore_a_bad_label() {
        let items: Vec<_> = (0..205)
            .map(|index| item_with("id", &format!(r#""{index}""#)))
            .collect();
        let decoded = decode(&format!(
            r#"{{"count_label":{{"one":""}},"items":[{}]}}"#,
            items.join(",")
        ));
        assert_eq!(decoded.items.as_slice().len(), 200);
        assert_eq!(decoded.items.as_slice()[199].id.as_ref(), "199");
        assert!(decoded.items.count_label().is_none());
        assert!(matches!(
            decoded.problems.as_slice(),
            [
                ItemsSnapshotProblem::InvalidCountLabel(_),
                ItemsSnapshotProblem::TooMany { dropped: 5 }
            ]
        ));
    }

    #[test]
    fn a_snapshot_that_is_not_an_object_with_items_is_refused() {
        for data in [
            "",
            "[]",
            "{\"items\":3}",
            "{\"count_label\":null}",
            "{\"items\":[}",
        ] {
            assert!(decode_items(data.as_bytes()).is_err(), "{data}");
        }
    }

    #[test]
    fn the_reader_yields_items_events_across_chunks_and_skips_the_rest() {
        let stream = ": keepalive\r\n\r\nevent: items\r\ndata: {\"items\":\r\ndata: []}\r\n\r\n\
                      event: progress\ndata: 1\n\n\
                      data: unnamed\n\n\
                      event:items\rdata:{\"items\":[]}\r\r";
        let mut reader = ItemsFeedReader::default();
        let events: Vec<_> = stream
            .as_bytes()
            .chunks(3)
            .flat_map(|chunk| reader.push(chunk))
            .collect();
        assert_eq!(
            events,
            [
                ItemsFeedEvent::Items(b"{\"items\":\n[]}".to_vec()),
                ItemsFeedEvent::Items(b"{\"items\":[]}".to_vec()),
            ]
        );
    }

    #[test]
    fn an_oversized_event_is_discarded_without_holding_its_bytes_and_the_next_one_reads() {
        let mut reader = ItemsFeedReader::default();
        let mut events = reader.push(b"event: items\ndata: ");
        let block = vec![b'x'; 64 * 1024];
        for _ in 0..9 {
            events.extend(reader.push(&block));
            assert!(
                reader.line.len() <= LINE_BYTES_MAX && !matches!(reader.data, EventData::Held(_))
            );
        }
        events.extend(reader.push(b"\n\nevent: items\ndata: {\"items\":[]}\n\n"));
        events.extend(reader.push(b"event: items\ndata: "));
        events.extend(reader.push(&vec![b'x'; ITEMS_EVENT_DATA_BYTES_MAX - 100]));
        events.extend(reader.push(b"\ndata: "));
        events.extend(reader.push(&[b'y'; 200]));
        events.extend(reader.push(b"\n\n"));
        assert_eq!(
            events,
            [
                ItemsFeedEvent::Oversized,
                ItemsFeedEvent::Items(b"{\"items\":[]}".to_vec()),
                ItemsFeedEvent::Oversized,
            ]
        );
    }
}
