//! Trims the tool schemas every agent session loads to what agents need to call the tools.

use serde_json::{Map, Value};

/// Drops `$schema`, since MCP reads schemas as JSON Schema 2020-12 by default; the `null` that
/// optional fields' types allow, since agents omit an optional field rather than send null; the
/// Rust integer widths schemars names as formats, which no client validates, with the bounds an
/// unsigned width implies, since field docs state the ranges a tool accepts; and the closed
/// objects that refusing unknown fields declares, since decoding refuses them anyway.
pub(crate) fn compact(schema: &mut Map<String, Value>) {
    schema.remove("$schema");
    compact_types(schema);
}

fn compact_types(schema: &mut Map<String, Value>) {
    if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
        schema.remove("additionalProperties");
    }
    let format = schema
        .get("format")
        .and_then(Value::as_str)
        .filter(|format| format.starts_with("int") || format.starts_with("uint"))
        .map(str::to_owned);
    if let Some(format) = format {
        schema.remove("format");
        if format.starts_with("uint") {
            remove_bound(schema, "minimum", 0);
            if let Some(maximum) = narrow_unsigned_maximum(&format) {
                remove_bound(schema, "maximum", maximum);
            }
        }
    }
    if let Some(Value::Array(types)) = schema.get("type")
        && let [first, second] = types.as_slice()
    {
        let null = Value::from("null");
        let kept = match (first == &null, second == &null) {
            (false, true) => Some(first.clone()),
            (true, false) => Some(second.clone()),
            _ => None,
        };
        if let Some(kept) = kept {
            schema.insert("type".to_owned(), kept);
        }
    }
    schema.values_mut().for_each(compact_value);
}

/// The maximum schemars states for the unsigned widths narrower than JSON's integers.
fn narrow_unsigned_maximum(format: &str) -> Option<u64> {
    match format {
        "uint8" => Some(u8::MAX.into()),
        "uint16" => Some(u16::MAX.into()),
        _ => None,
    }
}

fn remove_bound(schema: &mut Map<String, Value>, bound: &str, value: u64) {
    if schema.get(bound).and_then(Value::as_u64) == Some(value) {
        schema.remove(bound);
    }
}

fn compact_value(value: &mut Value) {
    match value {
        Value::Object(nested) => compact_types(nested),
        Value::Array(items) => items.iter_mut().for_each(compact_value),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn schemas_lose_their_dialect_nullable_optional_types_integer_widths_and_closed_objects() {
        let mut schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "host": {"type": ["string", "null"]},
                "keys": {"type": ["array", "null"], "items": {"type": "string"}},
                "both": {"type": ["string", "integer"]},
                "answers": {"items": {"$ref": "#/$defs/Answer"}, "type": ["null", "array"]},
                "wait": {"type": ["integer", "null"], "format": "uint32", "minimum": 0},
                "option": {"type": "integer", "format": "uint8", "minimum": 0, "maximum": 255},
                "lines": {"type": "integer", "format": "uint16", "minimum": 1, "maximum": 2000},
                "offset": {"type": "integer", "format": "int64", "minimum": 0},
                "when": {"type": "string", "format": "date-time"},
            },
            "$defs": {"Answer": {
                "properties": {"text": {"type": ["string", "null"]}},
                "additionalProperties": false,
            }},
            "items": {"additionalProperties": {"type": "string"}},
        });
        compact(schema.as_object_mut().unwrap());

        assert_eq!(
            schema,
            json!({
                "type": "object",
                "properties": {
                    "host": {"type": "string"},
                    "keys": {"type": "array", "items": {"type": "string"}},
                    "both": {"type": ["string", "integer"]},
                    "answers": {"items": {"$ref": "#/$defs/Answer"}, "type": "array"},
                    "wait": {"type": "integer"},
                    "option": {"type": "integer"},
                    "lines": {"type": "integer", "minimum": 1, "maximum": 2000},
                    "offset": {"type": "integer", "minimum": 0},
                    "when": {"type": "string", "format": "date-time"},
                },
                "$defs": {"Answer": {"properties": {"text": {"type": "string"}}}},
                "items": {"additionalProperties": {"type": "string"}},
            })
        );
    }
}
