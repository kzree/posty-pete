//! Reading a response for checks and extractions: the body as text or
//! JSON, JSON path matches and header values.

use std::cell::OnceCell;

use serde_json::Value;
use serde_json_path::JsonPath;

use crate::response::Response;

/// Longest `expected` or `actual` text, in characters.
pub const MAX_RESULT_CHARS: usize = 200;

/// The response body, with its JSON parsed on first use.
pub(crate) struct Body<'a> {
    response: &'a Response,
    json: OnceCell<Option<Value>>,
}

impl<'a> Body<'a> {
    pub(crate) fn new(response: &'a Response) -> Self {
        Self {
            response,
            json: OnceCell::new(),
        }
    }

    pub(crate) fn text(&self) -> Result<&'a str, String> {
        match self.response.text() {
            Some(text) => Ok(text),
            None if self.response.is_binary() => Err("Body is binary".into()),
            None => Err("Body isn't available".into()),
        }
    }

    pub(crate) fn json(&self) -> Result<&Value, String> {
        let text = self.text().map_err(|_| "Body isn't JSON".to_owned())?;
        self.json
            .get_or_init(|| serde_json::from_str(text).ok())
            .as_ref()
            .ok_or_else(|| "Body isn't JSON".into())
    }
}

/// The values `path` matches in the JSON body.
pub(crate) fn json_query<'b>(body: &'b Body, path: &str) -> Result<Vec<&'b Value>, String> {
    let path = JsonPath::parse(path.trim()).map_err(|err| format!("Invalid JSON path: {err}"))?;
    Ok(path.query(body.json()?).all())
}

/// The only match; zero or several matches are an error.
pub(crate) fn single_match<'v>(nodes: &[&'v Value]) -> Result<&'v Value, String> {
    match nodes {
        [node] => Ok(node),
        [] => Err("no match".into()),
        _ => Err(format!(
            "{} matches: {}",
            nodes.len(),
            describe_nodes(nodes)
        )),
    }
}

pub(crate) fn header_values<'a>(response: &'a Response, name: &str) -> Vec<&'a str> {
    let name = name.trim();
    response
        .headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

pub(crate) fn describe_nodes(nodes: &[&Value]) -> String {
    nodes
        .iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn unknown_type(value: &Value) -> String {
    value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("no type")
        .to_owned()
}

pub(crate) fn cap(text: &str) -> String {
    match text.char_indices().nth(MAX_RESULT_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}
