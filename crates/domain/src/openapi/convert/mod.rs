//! Mapping a parsed spec to a collection.

mod auth;
mod body;
mod params;

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde_json::Value;

use self::params::{
    fill_server_variables, is_absolute, path_template_names, path_with_variables, row, value_text,
};
use super::{
    DEFAULT_NAME, ImportResult, document::Version, example, refs::Spec, warnings::Counted,
};
use crate::{
    collection::{
        Collection, CollectionSource, Folder, Item, Origin, SavedRequest, SourceKind,
        SourceLocation, auth_hash, value_hash,
    },
    request::{Auth, HttpMethod, KeyValue, Request},
};

const METHODS: [(&str, HttpMethod); 7] = [
    ("get", HttpMethod::Get),
    ("put", HttpMethod::Put),
    ("post", HttpMethod::Post),
    ("delete", HttpMethod::Delete),
    ("options", HttpMethod::Options),
    ("head", HttpMethod::Head),
    ("patch", HttpMethod::Patch),
];
const UNSUPPORTED_METHODS: [&str; 2] = ["trace", "query"];
/// OpenAPI says header parameters with these names are ignored.
const IGNORED_HEADERS: [&str; 3] = ["accept", "content-type", "authorization"];

pub(super) fn convert(root: &Value, version: Version, location: SourceLocation) -> ImportResult {
    let mut converter = Converter::new(root, version, &location);
    let (title, spec_version) = info(root);

    let base_url = converter.base_url();
    let global_security = root.get("security");
    let auth = converter.collection_auth(global_security);
    let operations = converter.operations();
    let unique_ids = unique_operation_ids(&operations);
    let requests: Vec<_> = operations
        .iter()
        .map(|operation| {
            let saved = converter.saved_request(operation, global_security, &unique_ids);
            (operation.tag(), saved)
        })
        .collect();
    let items = tag_folders(root, requests);
    let variables = converter.variables(base_url);

    let collection = assemble(title, spec_version, location, auth, variables, items);
    ImportResult {
        collection,
        warnings: converter.spec.warnings.into_messages(),
    }
}

/// The spec's title and version, trimmed.
fn info(root: &Value) -> (String, String) {
    let info = root.get("info");
    let text = |key| {
        info.and_then(|info| info.get(key))
            .map(value_text)
            .map(|text| text.trim().to_string())
            .unwrap_or_default()
    };
    (text("title"), text("version"))
}

/// The operation ids that only one operation uses.
fn unique_operation_ids<'a>(operations: &[Operation<'a>]) -> HashSet<&'a str> {
    let mut id_counts: HashMap<&str, usize> = HashMap::new();
    for id in operations.iter().filter_map(Operation::id) {
        *id_counts.entry(id).or_default() += 1;
    }
    id_counts
        .into_iter()
        .filter(|&(_, count)| count == 1)
        .map(|(id, _)| id)
        .collect()
}

/// A folder per tag, in declared order and then first use, with untagged
/// requests after them at the root.
fn tag_folders(root: &Value, requests: Vec<(Option<&str>, SavedRequest)>) -> Vec<Item> {
    let mut groups: Vec<(String, Vec<Item>)> = root
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tag| tag.get("name")?.as_str())
        .map(|name| (name.to_string(), Vec::new()))
        .collect();
    let mut root_items = Vec::new();
    for (tag, saved) in requests {
        let item = Item::Request(saved);
        match tag {
            Some(tag) => match groups.iter_mut().find(|(name, _)| name == tag) {
                Some((_, items)) => items.push(item),
                None => groups.push((tag.to_string(), vec![item])),
            },
            None => root_items.push(item),
        }
    }
    groups
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(tag, items)| {
            let mut folder = Folder::new(tag.clone());
            folder.items = items;
            folder.origin = Some(Origin {
                key: tag,
                hash: folder.content_hash(),
                untagged: false,
            });
            Item::Folder(folder)
        })
        .chain(root_items)
        .collect()
}

fn assemble(
    title: String,
    spec_version: String,
    location: SourceLocation,
    auth: Auth,
    variables: Vec<KeyValue>,
    items: Vec<Item>,
) -> Collection {
    let mut collection = Collection::new(if title.is_empty() {
        DEFAULT_NAME
    } else {
        &title
    });
    collection.items = items;
    collection.auth = auth;
    collection.variables = variables;
    collection.source = Some(CollectionSource {
        kind: SourceKind::OpenApi,
        location,
        title,
        version: spec_version,
        imported_at: Utc::now(),
        variables: collection
            .variables
            .iter()
            .map(|variable| Origin {
                key: variable.key.clone(),
                hash: value_hash(&variable.value),
                untagged: false,
            })
            .collect(),
        auth_hash: auth_hash(&collection.auth),
    });
    collection
}

struct Operation<'a> {
    method: HttpMethod,
    path: &'a str,
    item: &'a Value,
    op: &'a Value,
}

impl<'a> Operation<'a> {
    fn label(&self) -> String {
        format!("{} {}", self.method.as_str(), self.path)
    }

    fn id(&self) -> Option<&'a str> {
        self.text("operationId")
    }

    fn text(&self, key: &str) -> Option<&'a str> {
        let text = self.op.get(key)?.as_str()?.trim();
        (!text.is_empty()).then_some(text)
    }

    fn name(&self) -> String {
        self.text("summary")
            .or(self.id())
            .map_or_else(|| self.label(), str::to_string)
    }

    fn tag(&self) -> Option<&'a str> {
        let tag = self.op.get("tags")?.as_array()?.first()?.as_str()?;
        (!tag.trim().is_empty()).then_some(tag)
    }
}

struct Converter<'a> {
    spec: Spec<'a>,
    version: Version,
    source_url: Option<url::Url>,
    auth_variables: Vec<&'static str>,
    path_variables: Vec<KeyValue>,
    /// What's left of the current operation's budget for parameter and form
    /// field values.
    cell_bytes: usize,
}

impl<'a> Converter<'a> {
    fn new(root: &'a Value, version: Version, location: &SourceLocation) -> Self {
        let source_url = match location {
            SourceLocation::Url(url) => url::Url::parse(url).ok(),
            SourceLocation::File(_) => None,
        };
        let mut converter = Converter {
            spec: Spec::new(root),
            version,
            source_url,
            auth_variables: Vec::new(),
            path_variables: Vec::new(),
            cell_bytes: example::MAX_BODY_BYTES,
        };
        if let Version::OpenApi3 { minor } = version
            && minor > 1
        {
            converter.spec.warnings.note(format!(
                "OpenAPI 3.{minor} is newer than 3.1; parts of it may not import."
            ));
        }
        converter
    }

    fn base_url(&mut self) -> String {
        let root = self.spec.root;
        let raw = match self.version {
            Version::OpenApi3 { .. } => {
                let server = root
                    .get("servers")
                    .and_then(Value::as_array)
                    .and_then(|servers| servers.first());
                match server.and_then(|server| server.get("url")?.as_str()) {
                    Some(url) => {
                        fill_server_variables(url, server.and_then(|s| s.get("variables")))
                    }
                    None => "/".to_string(),
                }
            }
            Version::Swagger2 => {
                let base_path = root.get("basePath").and_then(Value::as_str).unwrap_or("");
                let source_host = self
                    .source_url
                    .as_ref()
                    .filter(|url| url.has_host())
                    .map(|url| &url[url::Position::BeforeHost..url::Position::AfterPort]);
                let host = root.get("host").and_then(Value::as_str).or(source_host);
                let scheme = root
                    .get("schemes")
                    .and_then(Value::as_array)
                    .and_then(|schemes| schemes.first()?.as_str())
                    .or(self.source_url.as_ref().map(url::Url::scheme))
                    .unwrap_or("https");
                match host {
                    Some(host) => format!("{scheme}://{host}{base_path}"),
                    None => base_path.to_string(),
                }
            }
        };
        let resolved = if is_absolute(&raw) {
            raw
        } else if let Some(joined) = self
            .source_url
            .as_ref()
            .and_then(|base| base.join(&raw).ok())
        {
            joined.to_string()
        } else {
            if raw.trim_matches('/').is_empty() {
                self.spec
                    .warnings
                    .note("The spec doesn't say where the API is; set baseUrl.");
            } else {
                self.spec.warnings.note(format!(
                    "The server URL \"{raw}\" is relative; set baseUrl to the full URL."
                ));
            }
            raw
        };
        resolved.trim_end_matches('/').to_string()
    }

    fn operations(&mut self) -> Vec<Operation<'a>> {
        let mut operations = Vec::new();
        let Some(paths) = self.spec.root.get("paths").and_then(Value::as_object) else {
            return operations;
        };
        for (path, item) in paths {
            if !path.starts_with('/') {
                continue;
            }
            let Some(item) = self.spec.resolve(item) else {
                continue;
            };
            for (key, op) in item.as_object().into_iter().flatten() {
                if let Some((_, method)) = METHODS.iter().find(|(name, _)| name == key) {
                    if op.is_object() {
                        operations.push(Operation {
                            method: *method,
                            path,
                            item,
                            op,
                        });
                    }
                } else if UNSUPPORTED_METHODS.contains(&key.as_str()) {
                    let method = key.to_ascii_uppercase();
                    let label = format!("{method} {path}");
                    self.spec
                        .warnings
                        .count(Counted::SkippedMethod(method), label);
                }
            }
        }
        operations
    }

    /// The operation's request, with an origin keyed by its operation id when
    /// that's unique, else by method and path.
    fn saved_request(
        &mut self,
        operation: &Operation<'a>,
        global_security: Option<&Value>,
        unique_ids: &HashSet<&str>,
    ) -> SavedRequest {
        let mut saved =
            SavedRequest::new(operation.name(), self.request(operation, global_security));
        let key = match operation.id() {
            Some(id) if unique_ids.contains(id) => id.to_string(),
            _ => operation.label(),
        };
        saved.origin = Some(Origin {
            key,
            hash: saved.content_hash(),
            untagged: operation.tag().is_none(),
        });
        saved
    }

    fn request(&mut self, operation: &Operation<'a>, global_security: Option<&Value>) -> Request {
        let label = operation.label();
        self.cell_bytes = example::MAX_BODY_BYTES;
        let mut request = Request {
            method: operation.method,
            url: format!("{{{{baseUrl}}}}{}", path_with_variables(operation.path)),
            ..Request::default()
        };
        let mut path_values = HashMap::new();
        let mut body_param = None;
        let mut form_params = Vec::new();
        for param in self.parameters(operation) {
            let Some(name) = param.get("name").and_then(Value::as_str) else {
                continue;
            };
            let required = param.get("required").and_then(Value::as_bool) == Some(true);
            match param.get("in").and_then(Value::as_str) {
                Some("path") => {
                    path_values.insert(name, self.param_value(param, &label));
                }
                Some("query") => {
                    let value = self.param_value(param, &label);
                    request.params.push(row(required, name, value));
                }
                Some("header")
                    if !IGNORED_HEADERS.contains(&name.to_ascii_lowercase().as_str()) =>
                {
                    let value = self.param_value(param, &label);
                    request.headers.push(row(required, name, value));
                }
                Some("cookie") => self
                    .spec
                    .warnings
                    .count(Counted::CookieParam, format!("{label} {name}")),
                Some("body") => body_param = Some(param),
                Some("formData") => form_params.push(param),
                _ => {}
            }
        }
        for name in path_template_names(operation.path) {
            let value = path_values.get(name).cloned().unwrap_or_default();
            self.add_path_variable(name, value);
        }

        let (body, content_type) = match self.version {
            Version::OpenApi3 { .. } => self.body_v3(operation.op, &label),
            Version::Swagger2 => self.body_v2(operation.op, body_param, &form_params, &label),
        };
        request.body = body;
        let has_content_type = request
            .headers
            .iter()
            .any(|header| header.key.eq_ignore_ascii_case("content-type"));
        if let Some(header) = content_type.filter(|_| !has_content_type) {
            request.headers.push(header);
        }

        request.auth = match operation.op.get("security") {
            None => Auth::Inherit,
            Some(security) if Some(security) == global_security => Auth::Inherit,
            Some(security) => match self.requirement(security, Some(&label)) {
                Ok(auth) => auth,
                Err(scheme) => {
                    self.spec
                        .warnings
                        .count(Counted::UnsupportedOperationAuth(scheme), label);
                    Auth::Inherit
                }
            },
        };
        request
    }

    /// `baseUrl`, then the auth variables (empty), then the path variables.
    fn variables(&mut self, base_url: String) -> Vec<KeyValue> {
        let mut variables = vec![row(true, super::BASE_URL_VARIABLE, base_url)];
        let auth = self
            .auth_variables
            .iter()
            .map(|name| row(true, name, String::new()));
        for variable in auth.chain(self.path_variables.drain(..)) {
            if !variables.iter().any(|seen| seen.key == variable.key) {
                variables.push(variable);
            }
        }
        variables
    }
}
