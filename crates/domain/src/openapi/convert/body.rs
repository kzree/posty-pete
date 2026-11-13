use serde_json::Value;

use super::{
    Converter,
    params::{is_file, row},
};
use crate::{
    openapi::{example, warnings::Counted},
    request::{Body, KeyValue, RawKind},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaClass {
    Json,
    Form,
    Multipart,
    Xml,
    Text,
}

impl MediaClass {
    const PRIORITY: [MediaClass; 5] = [
        Self::Json,
        Self::Form,
        Self::Multipart,
        Self::Xml,
        Self::Text,
    ];

    fn of(media_type: &str) -> Option<Self> {
        let base = base_media_type(media_type);
        if base == "application/x-www-form-urlencoded" {
            Some(Self::Form)
        } else if base == "multipart/form-data" {
            Some(Self::Multipart)
        } else if base.ends_with("/json") || base.ends_with("+json") {
            Some(Self::Json)
        } else if base.ends_with("/xml") || base.ends_with("+xml") {
            Some(Self::Xml)
        } else if base.starts_with("text/") {
            Some(Self::Text)
        } else {
            None
        }
    }
}

fn base_media_type(media_type: &str) -> String {
    media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// The raw kind for a JSON, XML or text media type.
fn raw_kind(class: MediaClass, media_type: &str) -> RawKind {
    match class {
        MediaClass::Json => RawKind::Json,
        MediaClass::Xml => RawKind::Xml,
        _ if base_media_type(media_type) == "text/html" => RawKind::Html,
        _ => RawKind::Text,
    }
}

/// A Content-Type header for a raw body whose media type isn't the one the
/// kind sends anyway.
fn content_type_header(kind: RawKind, media_type: &str) -> Option<KeyValue> {
    let base = base_media_type(media_type);
    let default = base_media_type(kind.mime());
    (base != default && !media_type.contains('*')).then(|| row(true, "Content-Type", media_type))
}

impl<'a> Converter<'a> {
    pub(super) fn body_v3(&mut self, op: &'a Value, label: &str) -> (Body, Option<KeyValue>) {
        let content = self
            .spec
            .get(op, "requestBody")
            .and_then(|body| body.get("content"))
            .and_then(Value::as_object);
        let Some(content) = content else {
            return (Body::None, None);
        };
        let picked = MediaClass::PRIORITY.into_iter().find_map(|class| {
            content
                .iter()
                .find(|(media_type, _)| MediaClass::of(media_type) == Some(class))
                .map(|(media_type, media)| (class, media_type, media))
        });
        let Some((class, media_type, media)) = picked else {
            if let Some(media_type) = content.keys().next() {
                let kind = Counted::UnsupportedBody(base_media_type(media_type));
                self.spec.warnings.count(kind, label);
            }
            return (Body::None, None);
        };
        match class {
            MediaClass::Form | MediaClass::Multipart => {
                let fields = self.schema_fields(media, label);
                let body = if class == MediaClass::Form {
                    Body::UrlEncoded(fields)
                } else {
                    Body::FormData(fields)
                };
                (body, None)
            }
            MediaClass::Json => {
                let text = self.json_example(media, label);
                (
                    Body::Raw {
                        kind: RawKind::Json,
                        text: text.into(),
                    },
                    content_type_header(RawKind::Json, media_type),
                )
            }
            MediaClass::Xml | MediaClass::Text => {
                let kind = raw_kind(class, media_type);
                let text = media
                    .get("example")
                    .or_else(|| self.first_example(media))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let end = text.floor_char_boundary(example::MAX_BODY_BYTES);
                if end < text.len() {
                    self.spec.warnings.count(Counted::OversizedExample, label);
                }
                let text = text[..end].to_string();
                (
                    Body::Raw {
                        kind,
                        text: text.into(),
                    },
                    content_type_header(kind, media_type),
                )
            }
        }
    }

    fn json_example(&mut self, media: &'a Value, label: &str) -> String {
        if let Some(example) = media.get("example").or_else(|| self.first_example(media)) {
            let example = match parsed(example) {
                Some(value) => example::bounded(&value),
                None => example::bounded(example),
            };
            return self.json_text(example, label);
        }
        let Some(schema) = media.get("schema") else {
            return String::new();
        };
        self.generated_json(schema, label)
    }

    fn generated_json(&mut self, schema: &'a Value, label: &str) -> String {
        let mut example = example::generate(&mut self.spec, schema);
        if let Some(value) = parsed(&example.value) {
            let reparsed = example::bounded(&value);
            example.value = reparsed.value;
            example.oversized |= reparsed.oversized;
        }
        self.json_text(example, label)
    }

    fn json_text(&mut self, example: example::Example, label: &str) -> String {
        if example.truncated {
            self.spec.warnings.count(Counted::TruncatedExample, label);
        }
        let (text, cut) = pretty(&example.value);
        if example.oversized || cut {
            self.spec.warnings.count(Counted::OversizedExample, label);
        }
        text
    }

    /// Form fields from an object schema's properties.
    fn schema_fields(&mut self, media: &'a Value, label: &str) -> Vec<KeyValue> {
        let example = media.get("example").and_then(Value::as_object);
        let Some(schema) = media.get("schema") else {
            return Vec::new();
        };
        let mut properties = Vec::new();
        let mut required = Vec::new();
        self.collect_properties(schema, &mut properties, &mut required, 0);
        properties
            .into_iter()
            .map(|(name, property)| {
                let file = property.is_some_and(is_file);
                let value = if file {
                    self.spec
                        .warnings
                        .count(Counted::FileField, format!("{label} {name}"));
                    String::new()
                } else {
                    example
                        .and_then(|example| example.get(name))
                        .or_else(|| property.and_then(example::given))
                        .map_or_else(String::new, |value| self.cell_text(value, label))
                };
                row(required.contains(&name), name, value)
            })
            .collect()
    }

    fn collect_properties(
        &mut self,
        schema: &'a Value,
        properties: &mut Vec<(&'a str, Option<&'a Value>)>,
        required: &mut Vec<&'a str>,
        depth: usize,
    ) {
        if depth > example::MAX_DEPTH {
            return;
        }
        let Some(schema) = self.spec.resolve(schema) else {
            return;
        };
        for part in schema
            .get("allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            self.collect_properties(part, properties, required, depth + 1);
        }
        let names = schema.get("required").and_then(Value::as_array);
        required.extend(names.into_iter().flatten().filter_map(Value::as_str));
        for (name, property) in schema
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if !properties.iter().any(|(seen, _)| seen == name) {
                properties.push((name, self.spec.resolve(property)));
            }
        }
    }

    pub(super) fn body_v2(
        &mut self,
        op: &'a Value,
        body_param: Option<&'a Value>,
        form_params: &[&'a Value],
        label: &str,
    ) -> (Body, Option<KeyValue>) {
        let consumes: Vec<&str> = op
            .get("consumes")
            .or_else(|| self.spec.root.get("consumes"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let find = |class| {
            consumes
                .iter()
                .copied()
                .find(|mt| MediaClass::of(mt) == Some(class))
        };

        if let Some(param) = body_param {
            let json = find(MediaClass::Json);
            let (class, media_type) = match (json, find(MediaClass::Xml), find(MediaClass::Text)) {
                (Some(json), _, _) => (MediaClass::Json, json),
                _ if consumes.is_empty() => (MediaClass::Json, "application/json"),
                (None, Some(xml), _) => (MediaClass::Xml, xml),
                (None, None, Some(text)) => (MediaClass::Text, text),
                (None, None, None) => {
                    let kind = Counted::UnsupportedBody(base_media_type(consumes[0]));
                    self.spec.warnings.count(kind, label);
                    return (Body::None, None);
                }
            };
            let kind = raw_kind(class, media_type);
            let text = match (class, param.get("schema")) {
                (MediaClass::Json, Some(schema)) => self.generated_json(schema, label),
                _ => String::new(),
            };
            return (
                Body::Raw {
                    kind,
                    text: text.into(),
                },
                content_type_header(kind, media_type),
            );
        }

        if form_params.is_empty() {
            return (Body::None, None);
        }
        let mut multipart = find(MediaClass::Multipart).is_some();
        let fields = form_params
            .iter()
            .filter_map(|&param| {
                let name = param.get("name")?.as_str()?;
                let required = param.get("required").and_then(Value::as_bool) == Some(true);
                let value = if param.get("type").and_then(Value::as_str) == Some("file") {
                    multipart = true;
                    self.spec
                        .warnings
                        .count(Counted::FileField, format!("{label} {name}"));
                    String::new()
                } else {
                    self.param_value(param, label)
                };
                Some(row(required, name, value))
            })
            .collect();
        let body = if multipart {
            Body::FormData(fields)
        } else {
            Body::UrlEncoded(fields)
        };
        (body, None)
    }
}

/// A string example that holds JSON, parsed.
fn parsed(value: &Value) -> Option<Value> {
    serde_json::from_str(value.as_str()?).ok()
}

/// Pretty JSON, cut at [`example::MAX_BODY_BYTES`]; `true` if it was cut.
fn pretty(value: &Value) -> (String, bool) {
    let mut out = Capped::new(example::MAX_BODY_BYTES);
    let cut = serde_json::to_writer_pretty(&mut out, value).is_err();
    let bytes = out.bytes;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => {
            let valid = err.utf8_error().valid_up_to();
            let mut bytes = err.into_bytes();
            bytes.truncate(valid);
            String::from_utf8(bytes).unwrap_or_default()
        }
    };
    (text, cut)
}

/// A buffer that refuses writes past `limit` bytes.
pub(super) struct Capped {
    pub(super) bytes: Vec<u8>,
    limit: usize,
}

impl Capped {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
        }
    }
}

impl std::io::Write for Capped {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let room = self.limit - self.bytes.len();
        if room == 0 && !buf.is_empty() {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        let n = buf.len().min(room);
        self.bytes.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn pretty_bodies_are_capped() {
        let value = json!(["é".repeat(example::MAX_BODY_BYTES)]);
        let (text, cut) = pretty(&value);
        assert!(cut);
        assert!(text.len() <= example::MAX_BODY_BYTES);
        assert!(text.len() > example::MAX_BODY_BYTES - 4);

        assert_eq!(pretty(&json!({"a": 1})), ("{\n  \"a\": 1\n}".into(), false));
    }
}
