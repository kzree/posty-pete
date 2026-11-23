//! Values taken from a response into run variables for later steps.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::response_query::{Body, header_values, json_query, single_match, unknown_type};
use crate::{response::Response, test_suite::format::cap, variables::is_valid_name};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Extraction {
    /// The run variable to set.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub source: ExtractSource,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExtractSource {
    JsonPath {
        #[serde(default)]
        path: String,
    },
    /// Several values are joined with ", ".
    Header {
        #[serde(default)]
        name: String,
    },
    Status,
    /// A source this version doesn't know, kept as-is so saving doesn't drop it.
    #[serde(untagged)]
    Unknown(Value),
}

/// Runs every extraction, parsing the JSON body at most once.
pub fn extract_all<'e>(
    extractions: &'e [Extraction],
    response: &Response,
) -> Vec<Result<(&'e str, String), String>> {
    let body = Body::new(response);
    extractions
        .iter()
        .map(|e| e.extract_body(response, &body))
        .collect()
}

impl Extraction {
    pub fn new(name: impl Into<String>, source: ExtractSource) -> Self {
        Self {
            name: name.into(),
            source,
        }
    }

    /// The trimmed name, if it's a valid `{{variable}}` name.
    pub fn variable_name(&self) -> Option<&str> {
        let name = self.name.trim();
        is_valid_name(name).then_some(name)
    }

    /// The variable name and its value. On an error the caller leaves the
    /// variable unset.
    pub fn extract(&self, response: &Response) -> Result<(&str, String), String> {
        self.extract_body(response, &Body::new(response))
    }

    /// A short description for the editor, e.g. "token ← $.data.token".
    pub fn label(&self) -> String {
        let source = match &self.source {
            ExtractSource::JsonPath { path } => path.trim().to_owned(),
            ExtractSource::Header { name } => format!("header {}", name.trim()),
            ExtractSource::Status => "status".into(),
            ExtractSource::Unknown(value) => format!("unknown source ({})", unknown_type(value)),
        };
        format!("{} ← {source}", self.name.trim())
    }

    fn extract_body(&self, response: &Response, body: &Body) -> Result<(&str, String), String> {
        let name = self
            .variable_name()
            .ok_or_else(|| format!("Invalid variable name {:?}", self.name.trim()))?;
        let value = match &self.source {
            ExtractSource::JsonPath { path } => {
                let nodes = json_query(body, path)?;
                if nodes.is_empty() {
                    return Err(format!("{} not found", path.trim()));
                }
                let node = single_match(&nodes).map_err(|problem| cap(&problem))?;
                match node {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                }
            }
            ExtractSource::Header { name } => {
                let values = header_values(response, name);
                if values.is_empty() {
                    return Err(format!("Header {} not found", name.trim()));
                }
                values.join(", ")
            }
            ExtractSource::Status => response.status.to_string(),
            ExtractSource::Unknown(value) => {
                return Err(format!("Unknown source ({})", unknown_type(value)));
            }
        };
        Ok((name, value))
    }
}

impl ExtractSource {
    /// A source of a type this version doesn't know.
    #[cfg(any(test, feature = "test-support"))]
    pub fn unknown(source_type: &str) -> Self {
        Self::Unknown(serde_json::json!({ "type": source_type }))
    }
}

impl Default for ExtractSource {
    fn default() -> Self {
        Self::JsonPath {
            path: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn response(status: u16, headers: &[(&str, &str)], body: &str) -> Response {
        Response::new(
            status,
            headers
                .iter()
                .map(|(n, v)| (n.to_string(), v.to_string()))
                .collect(),
            body.as_bytes().to_vec(),
            Duration::from_millis(10),
        )
    }

    fn json_path(name: &str, path: &str) -> Extraction {
        Extraction::new(name, ExtractSource::JsonPath { path: path.into() })
    }

    fn header(name: &str, header: &str) -> Extraction {
        Extraction::new(
            name,
            ExtractSource::Header {
                name: header.into(),
            },
        )
    }

    fn value(extraction: &Extraction, response: &Response) -> Result<String, String> {
        extraction.extract(response).map(|(_, value)| value)
    }

    #[test]
    fn json_path_values_as_text() {
        let r = response(
            200,
            &[],
            r#"{"data": {"token": "abc", "id": 42, "ratio": 1.5, "ok": true, "none": null,
                "user": {"name": "Ann", "tags": ["a", "b"]}}}"#,
        );
        let cases = [
            ("$.data.token", "abc"),
            ("$.data.id", "42"),
            ("$.data.ratio", "1.5"),
            ("$.data.ok", "true"),
            ("$.data.none", "null"),
            (" $.data.user.tags ", r#"["a","b"]"#),
            ("$.data.user", r#"{"name":"Ann","tags":["a","b"]}"#),
        ];
        for (path, expected) in cases {
            assert_eq!(value(&json_path("v", path), &r).as_deref(), Ok(expected));
        }
        assert_eq!(
            json_path(" token ", "$.data.token").extract(&r),
            Ok(("token", "abc".to_owned()))
        );
    }

    #[test]
    fn json_path_problems() {
        let r = response(200, &[], r#"{"items": [1, 2]}"#);
        assert_eq!(
            value(&json_path("t", "$.token"), &r),
            Err("$.token not found".into())
        );
        assert_eq!(
            value(&json_path("t", "$.items[*]"), &r),
            Err("2 matches: 1, 2".into())
        );
        assert!(
            value(&json_path("t", "items"), &r)
                .unwrap_err()
                .starts_with("Invalid JSON path: ")
        );
        assert_eq!(
            value(&json_path("t", "$.a"), &response(200, &[], "<html>")),
            Err("Body isn't JSON".into())
        );
    }

    #[test]
    fn headers() {
        let r = response(
            200,
            &[
                ("ETag", "\"v1\""),
                ("Set-Cookie", "a=1"),
                ("set-cookie", "b=2"),
            ],
            "",
        );
        assert_eq!(
            value(&header("etag", " etag "), &r).as_deref(),
            Ok("\"v1\"")
        );
        assert_eq!(
            value(&header("cookies", "SET-COOKIE"), &r).as_deref(),
            Ok("a=1, b=2")
        );
        assert_eq!(
            value(&header("x", "X-Missing"), &r),
            Err("Header X-Missing not found".into())
        );
    }

    #[test]
    fn status() {
        let extraction = Extraction::new("code", ExtractSource::Status);
        assert_eq!(
            value(&extraction, &response(201, &[], "")).as_deref(),
            Ok("201")
        );
    }

    #[test]
    fn invalid_names_fail() {
        let r = response(200, &[], "");
        for name in ["", "  ", "a{b", "a}}b", "a\nb"] {
            let extraction = Extraction::new(name, ExtractSource::Status);
            assert_eq!(extraction.variable_name(), None, "{name:?}");
            assert!(
                extraction
                    .extract(&r)
                    .unwrap_err()
                    .starts_with("Invalid variable name"),
                "{name:?}"
            );
        }
        assert_eq!(
            Extraction::new(" user id ", ExtractSource::Status).variable_name(),
            Some("user id")
        );
    }

    #[test]
    fn extract_all_keeps_the_order() {
        let r = response(200, &[("X-Id", "7")], r#"{"token": "abc"}"#);
        let extractions = [
            json_path("token", "$.token"),
            header("id", "X-Id"),
            json_path("missing", "$.missing"),
        ];
        assert_eq!(
            extract_all(&extractions, &r),
            [
                Ok(("token", "abc".to_owned())),
                Ok(("id", "7".to_owned())),
                Err("$.missing not found".to_owned()),
            ]
        );
    }

    #[test]
    fn labels() {
        assert_eq!(
            json_path("token", "$.data.token").label(),
            "token ← $.data.token"
        );
        assert_eq!(header("etag", "ETag").label(), "etag ← header ETag");
        assert_eq!(
            Extraction::new("code", ExtractSource::Status).label(),
            "code ← status"
        );
        assert_eq!(
            Extraction::new("x", ExtractSource::Unknown(json!({"type": "cookie"}))).label(),
            "x ← unknown source (cookie)"
        );
    }

    #[test]
    fn serialized_shape() {
        assert_eq!(
            serde_json::to_value([
                json_path("token", "$.token"),
                header("etag", "ETag"),
                Extraction::new("code", ExtractSource::Status),
            ])
            .unwrap(),
            json!([
                {"name": "token", "source": {"type": "json_path", "path": "$.token"}},
                {"name": "etag", "source": {"type": "header", "name": "ETag"}},
                {"name": "code", "source": {"type": "status"}},
            ])
        );
    }

    #[test]
    fn missing_fields_get_defaults() {
        let extractions: Vec<Extraction> = serde_json::from_value(json!([
            {},
            {"name": "a", "source": {"type": "header"}},
            {"name": "b", "source": {"type": "status", "extra": 1}},
        ]))
        .unwrap();
        assert_eq!(
            extractions,
            [
                Extraction::default(),
                header("a", ""),
                Extraction::new("b", ExtractSource::Status),
            ]
        );
    }

    #[test]
    fn unknown_sources_are_kept_and_fail() {
        let raw = json!({"name": "sid", "source": {"type": "cookie", "cookie": "sid"}});
        let extraction: Extraction = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(
            extraction.source,
            ExtractSource::Unknown(json!({"type": "cookie", "cookie": "sid"}))
        );
        assert_eq!(serde_json::to_value(&extraction).unwrap(), raw);
        assert_eq!(
            extraction.extract(&response(200, &[], "")),
            Err("Unknown source (cookie)".into())
        );
        let extraction: Extraction =
            serde_json::from_value(json!({"name": "x", "source": {"type": "header", "name": 5}}))
                .unwrap();
        assert!(matches!(extraction.source, ExtractSource::Unknown(_)));
    }
}
