use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::*;
use crate::request::{Auth, Body, HttpMethod, KeyValue, RawText, Request};

pub(super) fn raw_text(collection: &Collection, request_id: Uuid) -> &RawText {
    match &collection.find_request(request_id).unwrap().request.body {
        Body::Raw { text, .. } => text,
        body => panic!("expected a raw body, got {body:?}"),
    }
}

pub(super) fn request(url: &str) -> Request {
    Request {
        method: HttpMethod::Post,
        url: url.into(),
        params: vec![KeyValue {
            enabled: true,
            key: "q".into(),
            value: "1".into(),
        }],
        headers: Vec::new(),
        body: Body::None,
        auth: Auth::Bearer { token: "t".into() },
    }
}

pub(super) struct Fixture {
    pub(super) collection: Collection,
    pub(super) root_request: Uuid,
    pub(super) outer: Uuid,
    pub(super) inner: Uuid,
    pub(super) deep_request: Uuid,
}

/// root request, plus outer folder > inner folder > deep request.
pub(super) fn fixture() -> Fixture {
    let mut collection = Collection::new("API");
    let root = SavedRequest::new("Root", request("example.com/root"));
    let outer = Folder::new("Outer");
    let inner = Folder::new("Inner");
    let deep = SavedRequest::new("Deep", request("example.com/deep"));
    let ids = (root.id, outer.id, inner.id, deep.id);

    assert!(collection.add_item(None, Item::Request(root)));
    assert!(collection.add_item(None, Item::Folder(outer)));
    assert!(collection.add_item(Some(ids.1), Item::Folder(inner)));
    assert!(collection.add_item(Some(ids.2), Item::Request(deep)));

    Fixture {
        collection,
        root_request: ids.0,
        outer: ids.1,
        inner: ids.2,
        deep_request: ids.3,
    }
}

pub(super) fn imported_fixture() -> Collection {
    let mut collection = Collection::new("Pets");
    let mut folder = Folder::new("pets");
    folder.origin = Some(Origin {
        key: "pets".into(),
        hash: folder.content_hash(),
        untagged: false,
    });
    let mut saved = SavedRequest::new("List pets", request("{{baseUrl}}/pets"));
    saved.origin = Some(Origin {
        key: "listPets".into(),
        hash: saved.content_hash(),
        untagged: false,
    });
    folder.items.push(Item::Request(saved));
    collection.items.push(Item::Folder(folder));
    collection.source = Some(CollectionSource {
        kind: SourceKind::OpenApi,
        location: SourceLocation::Url("https://example.com/openapi.json".into()),
        title: "Pets".into(),
        version: "1.0.0".into(),
        imported_at: DateTime::parse_from_rfc3339("2026-11-12T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc),
        variables: vec![Origin {
            key: "baseUrl".into(),
            hash: value_hash("https://example.com"),
            untagged: false,
        }],
        auth_hash: auth_hash(&Auth::None),
    });
    collection
}

pub(super) fn item_ids(items: &[Item]) -> Vec<Uuid> {
    items.iter().map(Item::id).collect()
}

pub(super) fn variable(key: &str, value: &str) -> KeyValue {
    KeyValue {
        enabled: true,
        key: key.into(),
        value: value.into(),
    }
}
