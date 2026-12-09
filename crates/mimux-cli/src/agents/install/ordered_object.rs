//! A JSON object that keeps its members' order and, for raw members, their text as written, so an
//! edit rewrites only the members it changes.

use std::fmt;

use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{MapAccess, Visitor},
    ser::SerializeMap as _,
};
use serde_json::value::RawValue;

pub(super) struct OrderedObject<V>(Vec<(String, V)>);

impl<V> Default for OrderedObject<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V> OrderedObject<V> {
    pub(super) fn get(&self, key: &str) -> Option<&V> {
        self.0
            .iter()
            .find(|(member, _)| member == key)
            .map(|(_, value)| value)
    }

    /// Replaces the member named `key` in place, or appends it.
    pub(super) fn insert(&mut self, key: &str, value: V) {
        match self.0.iter_mut().find(|(member, _)| member == key) {
            Some((_, existing)) => *existing = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&str, &V)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value))
    }

    pub(super) fn map<W>(self, convert: impl Fn(V) -> W) -> OrderedObject<W> {
        OrderedObject(
            self.0
                .into_iter()
                .map(|(key, value)| (key, convert(value)))
                .collect(),
        )
    }

    /// Keeps the members `convert` returns a value for, in their order.
    pub(super) fn filter_map<W>(
        self,
        mut convert: impl FnMut(&str, V) -> Option<W>,
    ) -> OrderedObject<W> {
        OrderedObject(
            self.0
                .into_iter()
                .filter_map(|(key, value)| convert(&key, value).map(|value| (key, value)))
                .collect(),
        )
    }
}

impl<'de> Deserialize<'de> for OrderedObject<Box<RawValue>> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ObjectVisitor)
    }
}

struct ObjectVisitor;

impl<'de> Visitor<'de> for ObjectVisitor {
    type Value = OrderedObject<Box<RawValue>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
        let mut members = Vec::new();
        while let Some(member) = access.next_entry()? {
            members.push(member);
        }
        Ok(OrderedObject(members))
    }
}

impl<V: Serialize> Serialize for OrderedObject<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

/// The JSON object `text` holds, its members kept as written.
pub(super) fn parse(text: &str) -> Result<OrderedObject<Box<RawValue>>, serde_json::Error> {
    serde_json::from_str(text)
}

/// `object` as two-space-indented JSON, raw members as written, ending in a line break.
pub(super) fn render(object: &impl Serialize) -> Result<String, serde_json::Error> {
    let mut text = serde_json::to_string_pretty(object)?;
    text.push('\n');
    Ok(text)
}
