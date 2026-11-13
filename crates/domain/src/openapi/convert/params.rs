use serde_json::{Map, Value};

use super::{Converter, Operation, body::Capped};
use crate::{
    openapi::{example, warnings::Counted},
    request::KeyValue,
};

impl<'a> Converter<'a> {
    /// Path-level parameters overridden by operation-level ones with the same
    /// name and location.
    pub(super) fn parameters(&mut self, operation: &Operation<'a>) -> Vec<&'a Value> {
        let mut merged: Vec<&'a Value> = Vec::new();
        for source in [operation.item, operation.op] {
            let params = source.get("parameters").and_then(Value::as_array);
            for param in params.into_iter().flatten() {
                let Some(param) = self.spec.resolve(param) else {
                    continue;
                };
                let key = |p: &'a Value| (p.get("name"), p.get("in"));
                match merged.iter_mut().find(|seen| key(seen) == key(param)) {
                    Some(seen) => *seen = param,
                    None => merged.push(param),
                }
            }
        }
        merged
    }

    /// The parameter's example, default or first enum value, else empty.
    pub(super) fn param_value(&mut self, param: &'a Value, label: &str) -> String {
        let value = match param.get("example").or_else(|| param.get("x-example")) {
            Some(example) => Some(example),
            None => self.first_example(param).or_else(|| {
                param
                    .get("schema")
                    .and_then(|schema| self.spec.resolve(schema))
                    .and_then(example::given)
                    .or_else(|| example::given(param))
            }),
        };
        value.map_or_else(String::new, |value| self.cell_text(value, label))
    }

    /// [`value_text`] within the operation's budget; empty once it runs out.
    pub(super) fn cell_text(&mut self, value: &Value, label: &str) -> String {
        match value_text_within(value, self.cell_bytes) {
            Some(text) => {
                self.cell_bytes -= text.len();
                text
            }
            None => {
                self.cell_bytes = 0;
                self.spec.warnings.count(Counted::OversizedExample, label);
                String::new()
            }
        }
    }

    /// The `value` of the first entry in an `examples` map.
    pub(super) fn first_example(&mut self, object: &'a Value) -> Option<&'a Value> {
        let first = object.get("examples")?.as_object()?.values().next()?;
        self.spec.resolve(first)?.get("value")
    }

    pub(super) fn add_path_variable(&mut self, name: &str, value: String) {
        match self.path_variables.iter_mut().find(|row| row.key == name) {
            Some(row) if row.value.is_empty() => row.value = value,
            Some(_) => {}
            None => self.path_variables.push(row(true, name, value)),
        }
    }
}

pub(super) fn row(enabled: bool, key: &str, value: impl Into<String>) -> KeyValue {
    KeyValue {
        enabled,
        key: key.to_string(),
        value: value.into(),
    }
}

pub(super) fn is_absolute(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| !url.cannot_be_a_base())
}

pub(super) fn is_file(schema: &Value) -> bool {
    let format = schema.get("format").and_then(Value::as_str);
    match example::schema_type(schema) {
        Some("file") => true,
        Some("string") => {
            matches!(format, Some("binary" | "base64"))
                || schema.get("contentMediaType").is_some()
                || schema.get("contentEncoding").is_some()
        }
        Some("array") => schema.get("items").is_some_and(is_file),
        _ => false,
    }
}

/// Text for a table cell: strings as-is, lists comma-separated, other values
/// as JSON.
pub(super) fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(value_text).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// [`value_text`], or `None` if it's longer than `limit` bytes.
fn value_text_within(value: &Value, limit: usize) -> Option<String> {
    match value {
        Value::Null => Some(String::new()),
        Value::String(s) => (s.len() <= limit).then(|| s.clone()),
        Value::Array(items) => {
            let mut text = String::new();
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    text.push(',');
                }
                let left = limit.checked_sub(text.len())?;
                text.push_str(&value_text_within(item, left)?);
            }
            (text.len() <= limit).then_some(text)
        }
        other => {
            let mut out = Capped::new(limit);
            serde_json::to_writer(&mut out, other).ok()?;
            String::from_utf8(out.bytes).ok()
        }
    }
}

/// The `{name}`s in a path or server URL template, in order.
fn template_names(template: &str) -> impl Iterator<Item = &str> {
    template.split('{').skip(1).filter_map(|rest| {
        let name = &rest[..rest.find('}')?];
        (!name.is_empty()).then_some(name)
    })
}

pub(super) fn path_template_names(path: &str) -> Vec<&str> {
    template_names(path).collect()
}

pub(super) fn path_with_variables(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push('{');
        out.push_str(&rest[start..=start + len]);
        out.push('}');
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

pub(super) fn fill_server_variables(url: &str, variables: Option<&Value>) -> String {
    let mut out = url.to_string();
    let variables = variables.and_then(Value::as_object);
    for name in template_names(url) {
        let value = variables
            .and_then(|variables: &Map<String, Value>| variables.get(name))
            .and_then(|variable| {
                variable
                    .get("default")
                    .or_else(|| variable.get("enum")?.as_array()?.first())
            })
            .map(value_text);
        if let Some(value) = value {
            out = out.replacen(&format!("{{{name}}}"), &value, 1);
        }
    }
    out
}
