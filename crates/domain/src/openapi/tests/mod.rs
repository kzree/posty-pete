use serde_json::json;

use super::*;
use crate::{
    collection::{Folder, Item, SavedRequest, SourceKind, auth_hash, value_hash},
    request::{ApiKeyLocation, Auth, Body, HttpMethod, KeyValue, RawKind},
};

fn file() -> SourceLocation {
    SourceLocation::File("/specs/api.json".into())
}

fn convert(spec: serde_json::Value) -> ImportResult {
    import(&spec.to_string(), file()).unwrap()
}

fn v3(paths: serde_json::Value) -> serde_json::Value {
    json!({
        "openapi": "3.0.3",
        "info": {"title": "API", "version": "1"},
        "servers": [{"url": "https://api.example.com/v1"}],
        "paths": paths,
    })
}

fn requests(items: &[Item]) -> Vec<&SavedRequest> {
    items
        .iter()
        .flat_map(|item| match item {
            Item::Request(saved) => vec![saved],
            Item::Folder(folder) => requests(&folder.items),
        })
        .collect()
}

fn only_request(result: &ImportResult) -> &SavedRequest {
    let all = requests(&result.collection.items);
    assert_eq!(all.len(), 1, "expected one request");
    all[0]
}

fn folders(items: &[Item]) -> Vec<&Folder> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Folder(folder) => Some(folder),
            Item::Request(_) => None,
        })
        .collect()
}

fn row(enabled: bool, key: &str, value: &str) -> KeyValue {
    KeyValue {
        enabled,
        key: key.into(),
        value: value.into(),
    }
}

fn variable(result: &ImportResult, key: &str) -> Option<String> {
    let variables = &result.collection.variables;
    variables
        .iter()
        .find(|row| row.key == key)
        .map(|row| row.value.clone())
}

fn raw_text(saved: &SavedRequest) -> &str {
    match &saved.request.body {
        Body::Raw { text, .. } => text,
        other => panic!("expected a raw body, got {other:?}"),
    }
}

mod auth;
mod bodies;
mod params;
mod structure;
