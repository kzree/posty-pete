//! Declarative checks on a response: status, time, headers, body text and
//! JSON paths (RFC 9535, via `serde_json_path`).

use std::cell::OnceCell;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json_path::JsonPath;

use crate::response::{Response, StatusClass};

/// Longest `expected` or `actual` text, in characters.
pub const MAX_RESULT_CHARS: usize = 200;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Check {
    StatusEquals {
        #[serde(default = "ok")]
        status: u16,
    },
    StatusClass {
        #[serde(default = "success")]
        class: StatusClass,
    },
    /// Inclusive on both ends.
    StatusInRange {
        #[serde(default)]
        min: u16,
        #[serde(default)]
        max: u16,
    },
    TimeBelow {
        #[serde(default)]
        ms: u64,
    },
    HeaderExists {
        #[serde(default)]
        name: String,
    },
    HeaderEquals {
        #[serde(default)]
        name: String,
        #[serde(default)]
        value: String,
    },
    HeaderContains {
        #[serde(default)]
        name: String,
        #[serde(default)]
        value: String,
    },
    BodyContains {
        #[serde(default)]
        text: String,
    },
    BodyNotContains {
        #[serde(default)]
        text: String,
    },
    JsonExists {
        #[serde(default)]
        path: String,
    },
    JsonNotExists {
        #[serde(default)]
        path: String,
    },
    JsonEquals {
        #[serde(default)]
        path: String,
        #[serde(default)]
        value: Value,
    },
    JsonContains {
        #[serde(default)]
        path: String,
        #[serde(default)]
        value: Value,
    },
    JsonType {
        #[serde(default)]
        path: String,
        #[serde(default)]
        value_type: JsonType,
    },
    JsonLength {
        #[serde(default)]
        path: String,
        #[serde(default)]
        length: usize,
    },
    /// A check this version doesn't know, kept as-is so saving doesn't drop it.
    #[serde(untagged)]
    Unknown(Value),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JsonType {
    #[default]
    String,
    Number,
    Boolean,
    Array,
    Object,
    Null,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    pub passed: bool,
    pub expected: String,
    pub actual: String,
}

/// Runs every check, parsing the JSON body at most once.
pub fn check_all(checks: &[Check], response: &Response) -> Vec<CheckResult> {
    let body = Body::new(response);
    checks
        .iter()
        .map(|c| c.check_body(response, &body))
        .collect()
}

impl Check {
    pub fn check(&self, response: &Response) -> CheckResult {
        self.check_body(response, &Body::new(response))
    }

    /// A short description for the editor, e.g. "Status is 2xx".
    pub fn label(&self) -> String {
        match self {
            Self::StatusEquals { status } => format!("Status is {status}"),
            Self::StatusClass { class } => format!("Status is {}", class_name(*class)),
            Self::StatusInRange { min, max } => format!("Status is {min}–{max}"),
            Self::TimeBelow { ms } => format!("Response time below {ms} ms"),
            Self::HeaderExists { name } => format!("Header {name} exists"),
            Self::HeaderEquals { name, value } => format!("Header {name} equals {value:?}"),
            Self::HeaderContains { name, value } => format!("Header {name} contains {value:?}"),
            Self::BodyContains { text } => format!("Body contains {text:?}"),
            Self::BodyNotContains { text } => format!("Body doesn't contain {text:?}"),
            Self::JsonExists { path } => format!("{path} exists"),
            Self::JsonNotExists { path } => format!("{path} doesn't exist"),
            Self::JsonEquals { path, value } => format!("{path} equals {value}"),
            Self::JsonContains { path, value } => format!("{path} contains {value}"),
            Self::JsonType { path, value_type } => {
                format!("{path} is {}", type_phrase(*value_type))
            }
            Self::JsonLength { path, length } => format!("{path} has length {length}"),
            Self::Unknown(value) => format!("Unknown check ({})", unknown_type(value)),
        }
    }

    /// A check of a type this version doesn't know.
    #[cfg(any(test, feature = "test-support"))]
    pub fn unknown(check_type: &str) -> Self {
        Self::Unknown(serde_json::json!({ "type": check_type }))
    }

    fn check_body(&self, response: &Response, body: &Body) -> CheckResult {
        match self {
            Self::StatusEquals { status } => result(
                response.status == *status,
                status.to_string(),
                response.status.to_string(),
            ),
            Self::StatusClass { class } => result(
                response.status / 100 == class_digit(*class),
                class_name(*class),
                response.status.to_string(),
            ),
            Self::StatusInRange { min, max } => result(
                (*min..=*max).contains(&response.status),
                format!("{min}–{max}"),
                response.status.to_string(),
            ),
            Self::TimeBelow { ms } => {
                let elapsed = response.elapsed.as_millis();
                result(
                    elapsed < u128::from(*ms),
                    format!("below {ms} ms"),
                    format!("{elapsed} ms"),
                )
            }
            Self::HeaderExists { name } => {
                let values = header_values(response, name);
                result(
                    !values.is_empty(),
                    "present".into(),
                    describe_header(&values),
                )
            }
            Self::HeaderEquals { name, value } => {
                let values = header_values(response, name);
                result(
                    values.iter().any(|v| v == value),
                    format!("{value:?}"),
                    describe_header(&values),
                )
            }
            Self::HeaderContains { name, value } => {
                let values = header_values(response, name);
                result(
                    values.iter().any(|v| v.contains(value.as_str())),
                    format!("contains {value:?}"),
                    describe_header(&values),
                )
            }
            Self::BodyContains { text } => {
                let expected = format!("contains {text:?}");
                match body.text() {
                    Ok(body) => result(body.contains(text.as_str()), expected, cap(body)),
                    Err(problem) => fail(expected, problem),
                }
            }
            Self::BodyNotContains { text } => {
                let expected = format!("doesn't contain {text:?}");
                match body.text() {
                    Ok(body) => match body.find(text.as_str()) {
                        Some(at) => fail(expected, excerpt(body, at)),
                        None => pass(expected, "not found".into()),
                    },
                    Err(problem) => fail(expected, problem),
                }
            }
            Self::JsonExists { path } => {
                json_check(body, path, "exists".into(), |nodes| match nodes {
                    [] => fail("exists".into(), "no match".into()),
                    _ => pass("exists".into(), describe_nodes(nodes)),
                })
            }
            Self::JsonNotExists { path } => {
                let expected = "doesn't exist".to_owned();
                json_check(body, path, expected.clone(), |nodes| match nodes {
                    [] => pass(expected, "no match".into()),
                    _ => fail(expected, describe_nodes(nodes)),
                })
            }
            Self::JsonEquals { path, value } => {
                let expected = value.to_string();
                json_check(body, path, expected.clone(), |nodes| {
                    single(nodes, expected, |node, expected| {
                        result(json_eq(node, value), expected, node.to_string())
                    })
                })
            }
            Self::JsonContains { path, value } => {
                let expected = format!("contains {value}");
                json_check(body, path, expected.clone(), |nodes| {
                    single(nodes, expected, |node, expected| {
                        json_contains(node, value, expected)
                    })
                })
            }
            Self::JsonType { path, value_type } => {
                let expected = type_name(*value_type).to_owned();
                json_check(body, path, expected.clone(), |nodes| {
                    single(nodes, expected, |node, expected| {
                        result(
                            json_type(node) == *value_type,
                            expected,
                            type_name(json_type(node)).into(),
                        )
                    })
                })
            }
            Self::JsonLength { path, length } => {
                let expected = format!("length {length}");
                json_check(body, path, expected.clone(), |nodes| {
                    single(nodes, expected, |node, expected| {
                        let actual = match node {
                            Value::String(s) => s.chars().count(),
                            Value::Array(items) => items.len(),
                            Value::Object(map) => map.len(),
                            other => {
                                return fail(
                                    expected,
                                    format!("{} has no length", type_phrase(json_type(other))),
                                );
                            }
                        };
                        result(actual == *length, expected, format!("length {actual}"))
                    })
                })
            }
            Self::Unknown(value) => fail(
                "a check this version supports".into(),
                format!("Unknown check ({})", unknown_type(value)),
            ),
        }
    }
}

/// The response body, with its JSON parsed on first use.
pub(super) struct Body<'a> {
    response: &'a Response,
    json: OnceCell<Option<Value>>,
}

impl<'a> Body<'a> {
    pub(super) fn new(response: &'a Response) -> Self {
        Self {
            response,
            json: OnceCell::new(),
        }
    }

    fn text(&self) -> Result<&'a str, String> {
        match self.response.text() {
            Some(text) => Ok(text),
            None if self.response.is_binary() => Err("Body is binary".into()),
            None => Err("Body isn't available".into()),
        }
    }

    fn json(&self) -> Result<&Value, String> {
        let text = self.text().map_err(|_| "Body isn't JSON".to_owned())?;
        self.json
            .get_or_init(|| serde_json::from_str(text).ok())
            .as_ref()
            .ok_or_else(|| "Body isn't JSON".into())
    }
}

/// How the editor shows a JSON check value: plain text for a string that
/// wouldn't read back as JSON, JSON otherwise.
pub fn json_value_text(value: &Value) -> String {
    match value {
        Value::String(s) if serde_json::from_str::<Value>(s).is_err() => s.clone(),
        other => other.to_string(),
    }
}

/// A JSON check value typed in the editor: JSON if the text is JSON, else
/// the text as a string.
pub fn parse_json_value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
}

/// Why `path` isn't a valid JSON path, or `None` if it is.
pub fn json_path_problem(path: &str) -> Option<String> {
    JsonPath::parse(path.trim())
        .err()
        .map(|err| format!("Invalid JSON path: {err}"))
}

/// The values `path` matches in the JSON body.
pub(super) fn json_query<'b>(body: &'b Body, path: &str) -> Result<Vec<&'b Value>, String> {
    let path = JsonPath::parse(path.trim()).map_err(|err| format!("Invalid JSON path: {err}"))?;
    Ok(path.query(body.json()?).all())
}

fn json_check(
    body: &Body,
    path: &str,
    expected: String,
    check: impl FnOnce(&[&Value]) -> CheckResult,
) -> CheckResult {
    match json_query(body, path) {
        Ok(nodes) => check(&nodes),
        Err(problem) => fail(expected, problem),
    }
}

/// The only match; zero or several matches are an error.
pub(super) fn single_match<'v>(nodes: &[&'v Value]) -> Result<&'v Value, String> {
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

/// Runs `check` on the only match; zero or several matches fail.
fn single(
    nodes: &[&Value],
    expected: String,
    check: impl FnOnce(&Value, String) -> CheckResult,
) -> CheckResult {
    match single_match(nodes) {
        Ok(node) => check(node, expected),
        Err(problem) => fail(expected, problem),
    }
}

fn json_contains(node: &Value, value: &Value, expected: String) -> CheckResult {
    match node {
        Value::String(s) => {
            let needle = match value {
                Value::String(needle) => needle.clone(),
                other => other.to_string(),
            };
            result(s.contains(&needle), expected, node.to_string())
        }
        Value::Array(items) => result(
            items.iter().any(|item| json_eq(item, value)),
            expected,
            node.to_string(),
        ),
        other => fail(
            expected,
            format!(
                "{} isn't a string or array: {other}",
                type_phrase(json_type(other))
            ),
        ),
    }
}

/// Like `==`, but `1` equals `1.0`.
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x.is_f64() || y.is_f64() => {
            x.as_f64() == y.as_f64()
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| json_eq(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, a)| y.get(key).is_some_and(|b| json_eq(a, b)))
        }
        _ => a == b,
    }
}

fn json_type(value: &Value) -> JsonType {
    match value {
        Value::String(_) => JsonType::String,
        Value::Number(_) => JsonType::Number,
        Value::Bool(_) => JsonType::Boolean,
        Value::Array(_) => JsonType::Array,
        Value::Object(_) => JsonType::Object,
        Value::Null => JsonType::Null,
    }
}

fn type_name(value_type: JsonType) -> &'static str {
    match value_type {
        JsonType::String => "string",
        JsonType::Number => "number",
        JsonType::Boolean => "boolean",
        JsonType::Array => "array",
        JsonType::Object => "object",
        JsonType::Null => "null",
    }
}

fn type_phrase(value_type: JsonType) -> &'static str {
    match value_type {
        JsonType::String => "a string",
        JsonType::Number => "a number",
        JsonType::Boolean => "a boolean",
        JsonType::Array => "an array",
        JsonType::Object => "an object",
        JsonType::Null => "null",
    }
}

fn class_digit(class: StatusClass) -> u16 {
    match class {
        StatusClass::Informational => 1,
        StatusClass::Success => 2,
        StatusClass::Redirect => 3,
        StatusClass::ClientError => 4,
        StatusClass::ServerError => 5,
    }
}

fn class_name(class: StatusClass) -> String {
    format!("{}xx", class_digit(class))
}

pub(super) fn header_values<'a>(response: &'a Response, name: &str) -> Vec<&'a str> {
    let name = name.trim();
    response
        .headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

fn describe_header(values: &[&str]) -> String {
    match values {
        [] => "missing".into(),
        _ => values
            .iter()
            .map(|v| format!("{v:?}"))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn describe_nodes(nodes: &[&Value]) -> String {
    nodes
        .iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The body from a little before byte offset `at`.
fn excerpt(body: &str, at: usize) -> String {
    let start = body[..at]
        .char_indices()
        .rev()
        .nth(39)
        .map_or(0, |(i, _)| i);
    let prefix = if start > 0 { "…" } else { "" };
    cap(&format!("{prefix}{}", cap(&body[start..])))
}

pub(super) fn unknown_type(value: &Value) -> String {
    value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("no type")
        .to_owned()
}

pub(super) fn cap(text: &str) -> String {
    match text.char_indices().nth(MAX_RESULT_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn result(passed: bool, expected: String, actual: String) -> CheckResult {
    CheckResult {
        passed,
        expected: cap(&expected),
        actual: cap(&actual),
    }
}

fn pass(expected: String, actual: String) -> CheckResult {
    result(true, expected, actual)
}

fn fail(expected: String, actual: String) -> CheckResult {
    result(false, expected, actual)
}

fn ok() -> u16 {
    200
}

fn success() -> StatusClass {
    StatusClass::Success
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Response {
        Response::new(
            status,
            headers
                .iter()
                .map(|(n, v)| (n.to_string(), v.to_string()))
                .collect(),
            body.to_vec(),
            Duration::from_millis(120),
        )
    }

    fn json_response(body: &str) -> Response {
        response(
            200,
            &[("Content-Type", "application/json")],
            body.as_bytes(),
        )
    }

    fn passes(check: Check, response: &Response) -> CheckResult {
        let result = check.check(response);
        assert!(result.passed, "{} should pass: {result:?}", check.label());
        result
    }

    fn fails(check: Check, response: &Response) -> CheckResult {
        let result = check.check(response);
        assert!(!result.passed, "{} should fail: {result:?}", check.label());
        result
    }

    fn path(path: &str) -> String {
        path.to_owned()
    }

    #[test]
    fn json_values_read_as_json_or_text() {
        assert_eq!(parse_json_value("42"), json!(42));
        assert_eq!(parse_json_value("\"42\""), json!("42"));
        assert_eq!(parse_json_value("{\"a\": [1]}"), json!({"a": [1]}));
        assert_eq!(parse_json_value("hello"), json!("hello"));
        assert_eq!(parse_json_value(""), json!(""));
        for value in [
            json!("hello"),
            json!("42"),
            json!("true"),
            json!(null),
            json!([1, "a"]),
        ] {
            assert_eq!(parse_json_value(&json_value_text(&value)), value);
        }
        assert_eq!(json_value_text(&json!("hello")), "hello");
        assert_eq!(json_value_text(&json!("42")), "\"42\"");
    }

    #[test]
    fn json_path_problem_flags_only_invalid_paths() {
        assert_eq!(json_path_problem(" $.data[0].id "), None);
        assert_eq!(json_path_problem("$"), None);
        let problem = json_path_problem("$.data[").unwrap();
        assert!(problem.starts_with("Invalid JSON path: "), "{problem}");
        assert!(json_path_problem("data.id").is_some());
    }

    #[test]
    fn status_equals() {
        let r = response(201, &[], b"");
        passes(Check::StatusEquals { status: 201 }, &r);
        let result = fails(Check::StatusEquals { status: 200 }, &r);
        assert_eq!(
            (result.expected.as_str(), result.actual.as_str()),
            ("200", "201")
        );
    }

    #[test]
    fn status_class() {
        let r = response(404, &[], b"");
        passes(
            Check::StatusClass {
                class: StatusClass::ClientError,
            },
            &r,
        );
        let result = fails(
            Check::StatusClass {
                class: StatusClass::Success,
            },
            &r,
        );
        assert_eq!(
            (result.expected.as_str(), result.actual.as_str()),
            ("2xx", "404")
        );
        fails(
            Check::StatusClass {
                class: StatusClass::Informational,
            },
            &response(600, &[], b""),
        );
    }

    #[test]
    fn status_in_range() {
        let check = Check::StatusInRange { min: 200, max: 204 };
        passes(check.clone(), &response(200, &[], b""));
        passes(check.clone(), &response(204, &[], b""));
        let result = fails(check, &response(205, &[], b""));
        assert_eq!(result.expected, "200–204");
        fails(
            Check::StatusInRange { min: 300, max: 200 },
            &response(250, &[], b""),
        );
    }

    #[test]
    fn time_below() {
        let r = response(200, &[], b"");
        passes(Check::TimeBelow { ms: 121 }, &r);
        let result = fails(Check::TimeBelow { ms: 120 }, &r);
        assert_eq!(
            (result.expected.as_str(), result.actual.as_str()),
            ("below 120 ms", "120 ms")
        );
    }

    #[test]
    fn headers_match_names_case_insensitively() {
        let r = response(
            200,
            &[
                ("Content-Type", "application/json; charset=utf-8"),
                ("Set-Cookie", "a=1"),
                ("set-cookie", "b=2"),
            ],
            b"",
        );
        passes(
            Check::HeaderExists {
                name: "content-type".into(),
            },
            &r,
        );
        let result = fails(
            Check::HeaderExists {
                name: "X-Missing".into(),
            },
            &r,
        );
        assert_eq!(result.actual, "missing");

        passes(
            Check::HeaderEquals {
                name: "SET-COOKIE".into(),
                value: "b=2".into(),
            },
            &r,
        );
        let result = fails(
            Check::HeaderEquals {
                name: "Set-Cookie".into(),
                value: "c=3".into(),
            },
            &r,
        );
        assert_eq!(result.actual, r#""a=1", "b=2""#);

        passes(
            Check::HeaderContains {
                name: "Content-Type".into(),
                value: "json".into(),
            },
            &r,
        );
        fails(
            Check::HeaderContains {
                name: "Content-Type".into(),
                value: "xml".into(),
            },
            &r,
        );
        fails(
            Check::HeaderContains {
                name: "X-Missing".into(),
                value: "".into(),
            },
            &r,
        );
    }

    #[test]
    fn body_contains() {
        let r = response(200, &[], b"hello world");
        passes(Check::BodyContains { text: "o w".into() }, &r);
        let result = fails(
            Check::BodyContains {
                text: "World".into(),
            },
            &r,
        );
        assert_eq!(result.actual, "hello world");

        passes(
            Check::BodyNotContains {
                text: "error".into(),
            },
            &r,
        );
        let result = fails(
            Check::BodyNotContains {
                text: "world".into(),
            },
            &r,
        );
        assert_eq!(result.actual, "hello world");
    }

    #[test]
    fn body_not_contains_shows_the_match() {
        let body = format!("{}needle{}", "a".repeat(100), "b".repeat(500));
        let r = response(200, &[], body.as_bytes());
        let result = fails(
            Check::BodyNotContains {
                text: "needle".into(),
            },
            &r,
        );
        assert!(
            result
                .actual
                .starts_with(&format!("…{}needle", "a".repeat(40)))
        );
        assert_eq!(result.actual.chars().count(), MAX_RESULT_CHARS + 1);
    }

    #[test]
    fn binary_bodies_fail_text_and_json_checks() {
        let r = response(200, &[("Content-Type", "image/png")], b"\x89PNG\0\0");
        let result = fails(Check::BodyContains { text: "PNG".into() }, &r);
        assert_eq!(result.actual, "Body is binary");
        let result = fails(Check::BodyNotContains { text: "x".into() }, &r);
        assert_eq!(result.actual, "Body is binary");
        let result = fails(Check::JsonNotExists { path: path("$.a") }, &r);
        assert_eq!(result.actual, "Body isn't JSON");
    }

    #[test]
    fn taken_body_is_reported() {
        let mut r = response(200, &[], b"text");
        r.take_display_body();
        let result = fails(
            Check::BodyContains {
                text: "text".into(),
            },
            &r,
        );
        assert_eq!(result.actual, "Body isn't available");
    }

    #[test]
    fn non_json_bodies_fail_json_checks() {
        for body in [&b"<html></html>"[..], b"", b"{\"a\": 1"] {
            let r = response(200, &[("Content-Type", "application/json")], body);
            let result = fails(Check::JsonExists { path: path("$") }, &r);
            assert_eq!(result.actual, "Body isn't JSON");
            fails(Check::JsonNotExists { path: path("$.a") }, &r);
        }
    }

    #[test]
    fn json_under_any_content_type_is_checked() {
        let r = response(200, &[("Content-Type", "text/plain")], br#"{"a": 1}"#);
        passes(
            Check::JsonEquals {
                path: path("$.a"),
                value: json!(1),
            },
            &r,
        );
    }

    #[test]
    fn invalid_paths_report_the_parse_error() {
        let r = json_response(r#"{"a": 1}"#);
        for bad in ["a.b", "$[", "", "$.a[?(@.b ==)]"] {
            let result = fails(Check::JsonExists { path: path(bad) }, &r);
            assert!(
                result.actual.starts_with("Invalid JSON path: "),
                "{bad}: {}",
                result.actual
            );
        }
        let result = fails(
            Check::JsonEquals {
                path: path("nope"),
                value: json!(1),
            },
            &response(200, &[], b"not json"),
        );
        assert!(result.actual.starts_with("Invalid JSON path: "));
    }

    #[test]
    fn json_exists() {
        let r = json_response(r#"{"data": {"id": 42, "tags": [], "gone": null}}"#);
        let result = passes(
            Check::JsonExists {
                path: path("$.data.id"),
            },
            &r,
        );
        assert_eq!(result.actual, "42");
        passes(
            Check::JsonExists {
                path: path("$.data.gone"),
            },
            &r,
        );
        passes(
            Check::JsonExists {
                path: path(" $.data.tags "),
            },
            &r,
        );
        let result = fails(
            Check::JsonExists {
                path: path("$.data.name"),
            },
            &r,
        );
        assert_eq!(result.actual, "no match");
    }

    #[test]
    fn json_not_exists() {
        let r = json_response(r#"{"data": {"id": 42}}"#);
        passes(
            Check::JsonNotExists {
                path: path("$.error"),
            },
            &r,
        );
        let result = fails(
            Check::JsonNotExists {
                path: path("$.data"),
            },
            &r,
        );
        assert_eq!(result.actual, r#"{"id":42}"#);
    }

    #[test]
    fn json_equals() {
        let r = json_response(
            r#"{"id": 42, "price": 10.0, "name": "Pete", "obj": {"b": [1, 2], "a": null}}"#,
        );
        passes(
            Check::JsonEquals {
                path: path("$.id"),
                value: json!(42),
            },
            &r,
        );
        passes(
            Check::JsonEquals {
                path: path("$.price"),
                value: json!(10),
            },
            &r,
        );
        passes(
            Check::JsonEquals {
                path: path("$.name"),
                value: json!("Pete"),
            },
            &r,
        );
        passes(
            Check::JsonEquals {
                path: path("$.obj"),
                value: json!({"a": null, "b": [1.0, 2]}),
            },
            &r,
        );
        let result = fails(
            Check::JsonEquals {
                path: path("$.id"),
                value: json!("42"),
            },
            &r,
        );
        assert_eq!(
            (result.expected.as_str(), result.actual.as_str()),
            (r#""42""#, "42")
        );
        fails(
            Check::JsonEquals {
                path: path("$.obj"),
                value: json!({"a": null}),
            },
            &r,
        );
        let result = fails(
            Check::JsonEquals {
                path: path("$.missing"),
                value: json!(1),
            },
            &r,
        );
        assert_eq!(result.actual, "no match");
    }

    #[test]
    fn several_matches_fail_single_value_checks() {
        let r = json_response(r#"{"items": [{"id": 1}, {"id": 2}]}"#);
        let result = fails(
            Check::JsonEquals {
                path: path("$.items[*].id"),
                value: json!(1),
            },
            &r,
        );
        assert_eq!(result.actual, "2 matches: 1, 2");
        passes(
            Check::JsonExists {
                path: path("$.items[*].id"),
            },
            &r,
        );
        passes(
            Check::JsonEquals {
                path: path("$.items[?@.id > 1].id"),
                value: json!(2),
            },
            &r,
        );
    }

    #[test]
    fn json_contains() {
        let r = json_response(
            r#"{"msg": "user 42 created", "ids": [1, 2.5, {"a": 1}], "n": 3, "o": {}}"#,
        );
        passes(
            Check::JsonContains {
                path: path("$.msg"),
                value: json!("created"),
            },
            &r,
        );
        passes(
            Check::JsonContains {
                path: path("$.msg"),
                value: json!(42),
            },
            &r,
        );
        fails(
            Check::JsonContains {
                path: path("$.msg"),
                value: json!("deleted"),
            },
            &r,
        );
        passes(
            Check::JsonContains {
                path: path("$.ids"),
                value: json!(1.0),
            },
            &r,
        );
        passes(
            Check::JsonContains {
                path: path("$.ids"),
                value: json!({"a": 1}),
            },
            &r,
        );
        fails(
            Check::JsonContains {
                path: path("$.ids"),
                value: json!("1"),
            },
            &r,
        );
        let result = fails(
            Check::JsonContains {
                path: path("$.n"),
                value: json!(3),
            },
            &r,
        );
        assert_eq!(result.actual, "a number isn't a string or array: 3");
        fails(
            Check::JsonContains {
                path: path("$.o"),
                value: json!("a"),
            },
            &r,
        );
    }

    #[test]
    fn json_type() {
        let r = json_response(r#"{"s": "x", "n": 1.5, "b": false, "a": [], "o": {}, "z": null}"#);
        for (p, value_type) in [
            ("$.s", JsonType::String),
            ("$.n", JsonType::Number),
            ("$.b", JsonType::Boolean),
            ("$.a", JsonType::Array),
            ("$.o", JsonType::Object),
            ("$.z", JsonType::Null),
        ] {
            passes(
                Check::JsonType {
                    path: path(p),
                    value_type,
                },
                &r,
            );
        }
        let result = fails(
            Check::JsonType {
                path: path("$.a"),
                value_type: JsonType::Object,
            },
            &r,
        );
        assert_eq!(
            (result.expected.as_str(), result.actual.as_str()),
            ("object", "array")
        );
    }

    #[test]
    fn json_length() {
        let r = json_response(r#"{"s": "héllo", "a": [1, 2, 3], "o": {"k": 1}, "n": 5}"#);
        passes(
            Check::JsonLength {
                path: path("$.s"),
                length: 5,
            },
            &r,
        );
        passes(
            Check::JsonLength {
                path: path("$.a"),
                length: 3,
            },
            &r,
        );
        passes(
            Check::JsonLength {
                path: path("$.o"),
                length: 1,
            },
            &r,
        );
        let result = fails(
            Check::JsonLength {
                path: path("$.a"),
                length: 2,
            },
            &r,
        );
        assert_eq!(result.actual, "length 3");
        let result = fails(
            Check::JsonLength {
                path: path("$.n"),
                length: 1,
            },
            &r,
        );
        assert_eq!(result.actual, "a number has no length");
    }

    #[test]
    fn actual_is_capped() {
        let body = "x".repeat(1_000);
        let r = response(200, &[], body.as_bytes());
        let result = fails(Check::BodyContains { text: "y".into() }, &r);
        assert_eq!(result.actual, format!("{}…", "x".repeat(MAX_RESULT_CHARS)));
        let r = json_response(&format!(r#"{{"s": "{}"}}"#, "é".repeat(500)));
        let result = fails(
            Check::JsonEquals {
                path: path("$.s"),
                value: json!(""),
            },
            &r,
        );
        assert_eq!(result.actual.chars().count(), MAX_RESULT_CHARS + 1);
    }

    #[test]
    fn check_all_runs_every_check() {
        let r = json_response(r#"{"id": 7}"#);
        let checks = [
            Check::StatusClass {
                class: StatusClass::Success,
            },
            Check::JsonEquals {
                path: path("$.id"),
                value: json!(7),
            },
            Check::JsonExists {
                path: path("$.name"),
            },
        ];
        let passed: Vec<_> = check_all(&checks, &r).iter().map(|r| r.passed).collect();
        assert_eq!(passed, [true, true, false]);
    }

    #[test]
    fn labels() {
        let cases = [
            (Check::StatusEquals { status: 200 }, "Status is 200"),
            (
                Check::StatusClass {
                    class: StatusClass::Success,
                },
                "Status is 2xx",
            ),
            (
                Check::StatusInRange { min: 200, max: 299 },
                "Status is 200–299",
            ),
            (Check::TimeBelow { ms: 500 }, "Response time below 500 ms"),
            (
                Check::HeaderExists {
                    name: "ETag".into(),
                },
                "Header ETag exists",
            ),
            (
                Check::HeaderEquals {
                    name: "X-A".into(),
                    value: "1".into(),
                },
                r#"Header X-A equals "1""#,
            ),
            (
                Check::HeaderContains {
                    name: "Content-Type".into(),
                    value: "json".into(),
                },
                r#"Header Content-Type contains "json""#,
            ),
            (
                Check::BodyContains { text: "ok".into() },
                r#"Body contains "ok""#,
            ),
            (
                Check::BodyNotContains {
                    text: "error".into(),
                },
                r#"Body doesn't contain "error""#,
            ),
            (Check::JsonExists { path: path("$.id") }, "$.id exists"),
            (
                Check::JsonNotExists {
                    path: path("$.error"),
                },
                "$.error doesn't exist",
            ),
            (
                Check::JsonEquals {
                    path: path("$.data.id"),
                    value: json!(42),
                },
                "$.data.id equals 42",
            ),
            (
                Check::JsonContains {
                    path: path("$.tags"),
                    value: json!("a"),
                },
                r#"$.tags contains "a""#,
            ),
            (
                Check::JsonType {
                    path: path("$.items"),
                    value_type: JsonType::Array,
                },
                "$.items is an array",
            ),
            (
                Check::JsonLength {
                    path: path("$.items"),
                    length: 3,
                },
                "$.items has length 3",
            ),
            (
                Check::Unknown(json!({"type": "json_schema"})),
                "Unknown check (json_schema)",
            ),
        ];
        for (check, label) in cases {
            assert_eq!(check.label(), label);
        }
    }

    #[test]
    fn serialized_shape() {
        assert_eq!(
            serde_json::to_value(Check::StatusClass {
                class: StatusClass::Success
            })
            .unwrap(),
            json!({"type": "status_class", "class": "2xx"})
        );
        assert_eq!(
            serde_json::to_value(Check::JsonEquals {
                path: path("$.id"),
                value: json!(42)
            })
            .unwrap(),
            json!({"type": "json_equals", "path": "$.id", "value": 42})
        );
        assert_eq!(
            serde_json::to_value(Check::JsonType {
                path: path("$"),
                value_type: JsonType::Boolean
            })
            .unwrap(),
            json!({"type": "json_type", "path": "$", "value_type": "boolean"})
        );
    }

    #[test]
    fn every_check_round_trips() {
        let checks = vec![
            Check::StatusEquals { status: 204 },
            Check::StatusClass {
                class: StatusClass::ServerError,
            },
            Check::StatusInRange { min: 200, max: 299 },
            Check::TimeBelow { ms: 300 },
            Check::HeaderExists {
                name: "ETag".into(),
            },
            Check::HeaderEquals {
                name: "A".into(),
                value: "b".into(),
            },
            Check::HeaderContains {
                name: "A".into(),
                value: "b".into(),
            },
            Check::BodyContains { text: "ok".into() },
            Check::BodyNotContains {
                text: "error".into(),
            },
            Check::JsonExists { path: path("$.a") },
            Check::JsonNotExists { path: path("$.b") },
            Check::JsonEquals {
                path: path("$.c"),
                value: json!({"x": [1, null]}),
            },
            Check::JsonContains {
                path: path("$.d"),
                value: json!("e"),
            },
            Check::JsonType {
                path: path("$.f"),
                value_type: JsonType::Null,
            },
            Check::JsonLength {
                path: path("$.g"),
                length: 2,
            },
        ];
        let text = serde_json::to_string(&checks).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Check>>(&text).unwrap(), checks);
    }

    #[test]
    fn missing_fields_get_defaults() {
        let checks: Vec<Check> = serde_json::from_value(json!([
            {"type": "status_equals"},
            {"type": "status_class"},
            {"type": "json_equals", "path": "$.a"},
            {"type": "json_type", "extra": true},
        ]))
        .unwrap();
        assert_eq!(
            checks,
            [
                Check::StatusEquals { status: 200 },
                Check::StatusClass {
                    class: StatusClass::Success
                },
                Check::JsonEquals {
                    path: path("$.a"),
                    value: Value::Null
                },
                Check::JsonType {
                    path: String::new(),
                    value_type: JsonType::String
                },
            ]
        );
    }

    #[test]
    fn unknown_checks_are_kept_and_fail() {
        let raw = json!({"type": "json_schema", "schema": {"type": "object"}});
        let check: Check = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(check, Check::Unknown(raw.clone()));
        assert_eq!(serde_json::to_value(&check).unwrap(), raw);
        let result = fails(check, &json_response("{}"));
        assert_eq!(result.actual, "Unknown check (json_schema)");
        let check: Check =
            serde_json::from_value(json!({"type": "status_class", "class": "9xx"})).unwrap();
        assert!(matches!(check, Check::Unknown(_)));
    }
}
