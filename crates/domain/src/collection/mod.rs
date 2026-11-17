use std::sync::Arc;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    environment::Environment,
    layers::Layers,
    request::{Auth, KeyValue, Request},
};

mod edit;
mod environments;
mod moves;
mod origin;
#[cfg(test)]
mod test_support;

pub use edit::{add_request_at, duplicate_request, save_as_defaults, set_auth, set_variables};
pub use environments::{
    add_environment, base_counts, delete_environment, duplicate_environment, rename_environment,
    set_environment_auth, set_environment_base, set_environment_variables, unlink_base,
};
pub use moves::{Destination, MovedItems, move_folder, move_request};
pub use origin::{
    CollectionSource, Origin, SourceKind, SourceLocation, auth_hash, fnv1a, value_hash,
};

/// A named tree of folders and saved requests, stored as one JSON file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Collection {
    pub id: Uuid,
    pub name: String,
    pub items: Vec<Item>,
    #[serde(default)]
    pub variables: Vec<KeyValue>,
    #[serde(default)]
    pub environments: Vec<Environment>,
    /// Inherit means the same as `None` here: there's nothing to inherit from.
    #[serde(default = "no_auth", skip_serializing_if = "sets_no_auth")]
    pub auth: Auth,
    /// The spec the collection was imported from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<CollectionSource>,
}

fn no_auth() -> Auth {
    Auth::None
}

fn sets_no_auth(auth: &Auth) -> bool {
    matches!(auth, Auth::None | Auth::Inherit)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Item {
    Folder(Folder),
    Request(SavedRequest),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
    pub items: Vec<Item>,
    /// Set on a folder an import created: the tag as key, and
    /// [`Folder::content_hash`] as imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedRequest {
    pub id: Uuid,
    pub name: String,
    pub request: Request,
    /// Set on a request an import created: the operation key, and
    /// [`SavedRequest::content_hash`] as imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

pub const NEW_COLLECTION_NAME: &str = "New Collection";
pub const NEW_REQUEST_NAME: &str = "New Request";

/// Where a new request goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    /// A collection created for it, named [`NEW_COLLECTION_NAME`].
    NewCollection,
    /// The folder, or the collection's root when `folder_id` is `None`.
    Folder {
        collection_id: Uuid,
        folder_id: Option<Uuid>,
    },
}
/// Runs `f` on the collection, copying it first if it's shared. Returns what
/// `f` returns, or `false` if there's no such collection.
pub fn modify(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    f: impl FnOnce(&mut Collection) -> bool,
) -> bool {
    collections
        .iter_mut()
        .find(|collection| collection.id == collection_id)
        .is_some_and(|collection| f(Arc::make_mut(collection)))
}
impl Collection {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            items: Vec::new(),
            variables: Vec::new(),
            environments: Vec::new(),
            auth: Auth::None,
            source: None,
        }
    }

    pub fn environment(&self, id: Uuid) -> Option<&Environment> {
        self.environments.iter().find(|env| env.id == id)
    }

    /// What a request in this collection resolves against with
    /// `environment_id` active; see [`Layers::collection`].
    pub fn layers<'a>(
        &'a self,
        environment_id: Option<Uuid>,
        shared: &'a [Arc<Environment>],
    ) -> Layers<'a> {
        Layers::collection(self, environment_id, shared)
    }

    pub fn find_request(&self, id: Uuid) -> Option<&SavedRequest> {
        find_request_in(&self.items, id)
    }

    pub fn find_folder(&self, id: Uuid) -> Option<&Folder> {
        find_folder_in(&self.items, id)
    }

    pub fn find_request_mut(&mut self, id: Uuid) -> Option<&mut SavedRequest> {
        let (items, index) = locate(&mut self.items, id)?;
        match &mut items[index] {
            Item::Request(request) => Some(request),
            Item::Folder(_) => None,
        }
    }

    pub fn find_folder_mut(&mut self, id: Uuid) -> Option<&mut Folder> {
        let (items, index) = locate(&mut self.items, id)?;
        match &mut items[index] {
            Item::Folder(folder) => Some(folder),
            Item::Request(_) => None,
        }
    }

    /// Forgets the spec the collection was imported from: clears `source`
    /// and every origin. Returns `false` if there was nothing to clear.
    pub fn stop_syncing(&mut self) -> bool {
        fn clear(items: &mut [Item]) -> bool {
            let mut cleared = false;
            for item in items {
                match item {
                    Item::Request(saved) => cleared |= saved.origin.take().is_some(),
                    Item::Folder(folder) => {
                        cleared |= folder.origin.take().is_some();
                        cleared |= clear(&mut folder.items);
                    }
                }
            }
            cleared
        }
        let had_source = self.source.take().is_some();
        clear(&mut self.items) || had_source
    }

    /// Adds `item` to the folder `parent`, or to the root when `parent` is `None`.
    /// Returns false if `parent` isn't a folder in this collection.
    pub fn add_item(&mut self, parent: Option<Uuid>, item: Item) -> bool {
        let Some(parent) = parent else {
            self.items.push(item);
            return true;
        };
        let Some((items, index)) = locate(&mut self.items, parent) else {
            return false;
        };
        match &mut items[index] {
            Item::Folder(folder) => {
                folder.items.push(item);
                true
            }
            Item::Request(_) => false,
        }
    }

    /// The root and every folder, depth-first, with paths like "API / Users / Admin".
    pub fn folder_paths(&self) -> Vec<(Option<Uuid>, String)> {
        let mut paths = vec![(None, self.name.clone())];
        collect_folder_paths(&self.items, &self.name, &mut paths);
        paths
    }

    /// Every saved request in tree order, with the path of the collection or
    /// folder holding it, like "API / Users".
    pub fn request_paths(&self) -> Vec<(&SavedRequest, String)> {
        let mut paths = Vec::new();
        collect_request_paths(&self.items, &self.name, &mut paths);
        paths
    }

    /// The folders from the root down to the one holding `id`; empty if `id`
    /// is at the root, `None` if it isn't in this collection.
    pub fn ancestors(&self, id: Uuid) -> Option<Vec<Uuid>> {
        let mut path = Vec::new();
        ancestors_in(&self.items, id, &mut path).then_some(path)
    }

    pub fn rename(&mut self, id: Uuid, name: impl Into<String>) -> bool {
        let Some((items, index)) = locate(&mut self.items, id) else {
            return false;
        };
        match &mut items[index] {
            Item::Folder(folder) => folder.name = name.into(),
            Item::Request(request) => request.name = name.into(),
        }
        true
    }

    pub fn remove(&mut self, id: Uuid) -> Option<Item> {
        let (items, index) = locate(&mut self.items, id)?;
        Some(items.remove(index))
    }
}

impl Item {
    pub fn id(&self) -> Uuid {
        match self {
            Self::Folder(folder) => folder.id,
            Self::Request(request) => request.id,
        }
    }
}

impl Folder {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            items: Vec::new(),
            origin: None,
        }
    }

    /// A hash of the name, for [`Origin::hash`].
    pub fn content_hash(&self) -> String {
        fnv1a(self.name.as_bytes())
    }
}

impl SavedRequest {
    pub fn new(name: impl Into<String>, request: Request) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            request,
            origin: None,
        }
    }

    /// A hash of the name and request, for [`Origin::hash`]. Ids and the
    /// origin aren't part of it.
    pub fn content_hash(&self) -> String {
        let canonical =
            serde_json::to_vec(&(&self.name, &self.request)).expect("request serializes");
        fnv1a(&canonical)
    }
}

/// The list holding the item with `id`, at any depth, and the item's index in it.
fn locate(items: &mut Vec<Item>, id: Uuid) -> Option<(&mut Vec<Item>, usize)> {
    if let Some(index) = items.iter().position(|item| item.id() == id) {
        return Some((items, index));
    }
    items.iter_mut().find_map(|item| match item {
        Item::Folder(folder) => locate(&mut folder.items, id),
        Item::Request(_) => None,
    })
}

fn collect_folder_paths(items: &[Item], prefix: &str, paths: &mut Vec<(Option<Uuid>, String)>) {
    for item in items {
        if let Item::Folder(folder) = item {
            let path = format!("{prefix} / {}", folder.name);
            paths.push((Some(folder.id), path.clone()));
            collect_folder_paths(&folder.items, &path, paths);
        }
    }
}

fn collect_request_paths<'a>(
    items: &'a [Item],
    prefix: &str,
    paths: &mut Vec<(&'a SavedRequest, String)>,
) {
    for item in items {
        match item {
            Item::Request(saved) => paths.push((saved, prefix.to_string())),
            Item::Folder(folder) => {
                collect_request_paths(&folder.items, &format!("{prefix} / {}", folder.name), paths)
            }
        }
    }
}

fn ancestors_in(items: &[Item], id: Uuid, path: &mut Vec<Uuid>) -> bool {
    items.iter().any(|item| {
        if item.id() == id {
            return true;
        }
        let Item::Folder(folder) = item else {
            return false;
        };
        path.push(folder.id);
        if ancestors_in(&folder.items, id, path) {
            return true;
        }
        path.pop();
        false
    })
}

fn find_folder_in(items: &[Item], id: Uuid) -> Option<&Folder> {
    items.iter().find_map(|item| match item {
        Item::Folder(folder) if folder.id == id => Some(folder),
        Item::Folder(folder) => find_folder_in(&folder.items, id),
        Item::Request(_) => None,
    })
}

fn find_request_in(items: &[Item], id: Uuid) -> Option<&SavedRequest> {
    items.iter().find_map(|item| match item {
        Item::Request(request) if request.id == id => Some(request),
        Item::Request(_) => None,
        Item::Folder(folder) => find_request_in(&folder.items, id),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collection::test_support::*,
        request::{Body, HttpMethod, RawKind, RawText},
    };

    #[test]
    fn a_small_edit_shares_large_bodies_with_a_held_snapshot() {
        let mut collections = Vec::new();
        let request = Request {
            body: Body::Raw {
                kind: RawKind::Json,
                text: RawText::from("x".repeat(1 << 20)),
            },
            ..Request::default()
        };
        let (collection_id, request_id) =
            add_request_at(&mut collections, Location::NewCollection, "Big", request).unwrap();
        let snapshot = collections.clone();

        assert!(modify(&mut collections, collection_id, |collection| {
            collection.name = "Renamed".into();
            true
        }));

        assert!(!Arc::ptr_eq(&collections[0], &snapshot[0]));
        assert_eq!(snapshot[0].name, NEW_COLLECTION_NAME);
        assert!(RawText::ptr_eq(
            raw_text(&collections[0], request_id),
            raw_text(&snapshot[0], request_id),
        ));
    }

    fn folder(collection: &Collection, path: &[usize]) -> Folder {
        let mut items = &collection.items;
        let mut found = None;
        for &index in path {
            let Item::Folder(folder) = &items[index] else {
                panic!("expected a folder at {path:?}");
            };
            items = &folder.items;
            found = Some(folder);
        }
        found.expect("empty path").clone()
    }

    #[test]
    fn json_round_trip_keeps_nested_tree() {
        let f = fixture();
        let json = serde_json::to_string_pretty(&f.collection).unwrap();
        let loaded: Collection = serde_json::from_str(&json).unwrap();

        assert_eq!(loaded.id, f.collection.id);
        assert_eq!(loaded.name, "API");
        assert_eq!(loaded.find_request(f.root_request).unwrap().name, "Root");
        let deep = loaded.find_request(f.deep_request).unwrap();
        assert_eq!(deep.name, "Deep");
        assert_eq!(deep.request.url, "example.com/deep");
        assert_eq!(deep.request.method, HttpMethod::Post);
        assert_eq!(folder(&loaded, &[1]).id, f.outer);
        assert_eq!(folder(&loaded, &[1, 0]).id, f.inner);

        assert_eq!(
            serde_json::to_value(&loaded).unwrap(),
            serde_json::to_value(&f.collection).unwrap()
        );
    }

    #[test]
    fn json_without_variables_loads_and_saving_writes_them() {
        let json = r#"{
            "id": "6f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f",
            "name": "Old",
            "items": [{"type": "request", "id": "7f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f",
                       "name": "R", "request": {"method": "Get", "url": "x", "params": [],
                       "headers": [], "body": "None", "auth": "None"}}]
        }"#;
        let mut loaded: Collection = serde_json::from_str(json).unwrap();
        assert!(loaded.variables.is_empty());
        assert_eq!(loaded.items.len(), 1);

        loaded.variables.push(KeyValue {
            enabled: true,
            key: "host".into(),
            value: "example.com".into(),
        });
        let value = serde_json::to_value(&loaded).unwrap();
        assert_eq!(value["variables"][0]["key"], "host");
        let reloaded: Collection = serde_json::from_value(value).unwrap();
        assert_eq!(reloaded.variables, loaded.variables);
    }

    #[test]
    fn json_without_auth_loads_as_none_and_saves_without_it() {
        let json = r#"{
            "id": "6f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f",
            "name": "Old",
            "items": [{"type": "request", "id": "7f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f",
                       "name": "R", "request": {"method": "Get", "url": "x", "params": [],
                       "headers": [], "body": "None", "auth": "None"}}],
            "variables": [],
            "environments": [{"id": "8f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f", "name": "Dev",
                              "variables": []}]
        }"#;
        let mut loaded: Collection = serde_json::from_str(json).unwrap();
        assert_eq!(loaded.auth, Auth::None);
        assert_eq!(loaded.environments[0].auth, Auth::Inherit);
        let Item::Request(saved) = &loaded.items[0] else {
            panic!("expected a request");
        };
        assert_eq!(saved.request.auth, Auth::None);
        let expected: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_value(&loaded).unwrap(), expected);

        loaded.auth = Auth::Inherit;
        assert_eq!(serde_json::to_value(&loaded).unwrap(), expected);

        loaded.auth = Auth::Basic {
            username: "u".into(),
            password: "p".into(),
        };
        let value = serde_json::to_value(&loaded).unwrap();
        let reloaded: Collection = serde_json::from_value(value).unwrap();
        assert_eq!(reloaded.auth, loaded.auth);
    }

    #[test]
    fn old_json_saves_back_byte_identical() {
        let json = r#"{
  "id": "6f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f",
  "name": "Old",
  "items": [
    {
      "type": "folder",
      "id": "9f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f",
      "name": "F",
      "items": [
        {
          "type": "request",
          "id": "7f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f",
          "name": "R",
          "request": {
            "method": "Get",
            "url": "x",
            "params": [],
            "headers": [],
            "body": "None",
            "auth": "Inherit"
          }
        }
      ]
    }
  ],
  "variables": [],
  "environments": []
}"#;
        let loaded: Collection = serde_json::from_str(json).unwrap();
        assert!(loaded.source.is_none());
        assert!(folder(&loaded, &[0]).origin.is_none());
        assert_eq!(serde_json::to_string_pretty(&loaded).unwrap(), json);
    }

    #[test]
    fn stop_syncing_clears_the_source_and_every_origin() {
        let mut collection = imported_fixture();
        let folder_id = folder(&collection, &[0]).id;
        assert!(collection.stop_syncing());
        assert!(collection.source.is_none());
        let folder = collection.find_folder(folder_id).unwrap();
        assert!(folder.origin.is_none());
        let Item::Request(saved) = &folder.items[0] else {
            panic!("expected a request");
        };
        assert!(saved.origin.is_none());
        assert!(!collection.stop_syncing());
    }

    #[test]
    fn new_collection_writes_empty_variables() {
        let value = serde_json::to_value(Collection::new("API")).unwrap();
        assert_eq!(value["variables"], serde_json::json!([]));
    }

    #[test]
    fn items_are_tagged_by_type() {
        let f = fixture();
        let value = serde_json::to_value(&f.collection).unwrap();
        assert_eq!(value["items"][0]["type"], "request");
        assert_eq!(value["items"][1]["type"], "folder");
        assert_eq!(value["items"][1]["items"][0]["items"][0]["name"], "Deep");
    }

    #[test]
    fn add_item_into_root_and_nested_folder() {
        let mut f = fixture();
        let extra = SavedRequest::new("Extra", request("example.com/extra"));
        let extra_id = extra.id;
        assert!(f.collection.add_item(None, Item::Request(extra)));
        assert_eq!(f.collection.items.len(), 3);

        let nested = Folder::new("Nested");
        assert!(f.collection.add_item(Some(f.inner), Item::Folder(nested)));
        assert_eq!(folder(&f.collection, &[1, 0]).items.len(), 2);
        assert!(f.collection.find_request(extra_id).is_some());
    }

    #[test]
    fn add_item_into_missing_parent_leaves_tree_unchanged() {
        let mut f = fixture();
        let before = serde_json::to_value(&f.collection).unwrap();

        let item = Item::Folder(Folder::new("Lost"));
        assert!(!f.collection.add_item(Some(Uuid::new_v4()), item));
        let item = Item::Folder(Folder::new("Under a request"));
        assert!(!f.collection.add_item(Some(f.root_request), item));

        assert_eq!(serde_json::to_value(&f.collection).unwrap(), before);
    }

    #[test]
    fn rename_nested_folder_and_request() {
        let mut f = fixture();
        assert!(f.collection.rename(f.inner, "Renamed folder"));
        assert!(f.collection.rename(f.deep_request, "Renamed request"));
        assert!(!f.collection.rename(Uuid::new_v4(), "Nobody"));

        assert_eq!(folder(&f.collection, &[1, 0]).name, "Renamed folder");
        let deep = f.collection.find_request(f.deep_request).unwrap();
        assert_eq!(deep.name, "Renamed request");
    }

    #[test]
    fn remove_folder_removes_its_children() {
        let mut f = fixture();
        let Some(Item::Folder(removed)) = f.collection.remove(f.outer) else {
            panic!("expected the outer folder");
        };
        assert_eq!(removed.id, f.outer);
        assert!(f.collection.find_request(f.deep_request).is_none());
        assert!(f.collection.find_request(f.root_request).is_some());
        assert_eq!(f.collection.items.len(), 1);
        assert!(f.collection.remove(f.outer).is_none());
    }

    #[test]
    fn find_folder_at_any_depth() {
        let f = fixture();
        assert_eq!(f.collection.find_folder(f.outer).unwrap().name, "Outer");
        assert_eq!(f.collection.find_folder(f.inner).unwrap().name, "Inner");
        assert!(f.collection.find_folder(f.deep_request).is_none());
        assert!(f.collection.find_folder(Uuid::new_v4()).is_none());
    }

    #[test]
    fn find_request_two_folders_deep() {
        let mut f = fixture();
        assert_eq!(
            f.collection.find_request(f.deep_request).unwrap().name,
            "Deep"
        );
        assert!(f.collection.find_request(f.inner).is_none());

        let deep = f.collection.find_request_mut(f.deep_request).unwrap();
        deep.request.url = "example.com/changed".into();
        assert_eq!(
            f.collection
                .find_request(f.deep_request)
                .unwrap()
                .request
                .url,
            "example.com/changed"
        );
        assert!(f.collection.find_request_mut(f.outer).is_none());
    }

    #[test]
    fn request_paths_list_requests_in_tree_order() {
        let mut f = fixture();
        let last = SavedRequest::new("Last", Request::default());
        let last_id = last.id;
        assert!(f.collection.add_item(None, Item::Request(last)));

        let paths: Vec<_> = f
            .collection
            .request_paths()
            .into_iter()
            .map(|(saved, path)| (saved.id, path))
            .collect();
        assert_eq!(
            paths,
            [
                (f.root_request, "API".to_string()),
                (f.deep_request, "API / Outer / Inner".to_string()),
                (last_id, "API".to_string()),
            ]
        );
    }

    #[test]
    fn folder_paths_list_root_then_folders_depth_first() {
        let mut f = fixture();
        let sibling = Folder::new("Sibling");
        let sibling_id = sibling.id;
        assert!(f.collection.add_item(None, Item::Folder(sibling)));

        assert_eq!(
            f.collection.folder_paths(),
            vec![
                (None, "API".to_string()),
                (Some(f.outer), "API / Outer".to_string()),
                (Some(f.inner), "API / Outer / Inner".to_string()),
                (Some(sibling_id), "API / Sibling".to_string()),
            ]
        );
    }

    #[test]
    fn ancestors_lead_down_to_the_item() {
        let f = fixture();
        assert_eq!(
            f.collection.ancestors(f.deep_request),
            Some(vec![f.outer, f.inner])
        );
        assert_eq!(f.collection.ancestors(f.inner), Some(vec![f.outer]));
        assert_eq!(f.collection.ancestors(f.root_request), Some(vec![]));
        assert_eq!(f.collection.ancestors(Uuid::new_v4()), None);
    }

    #[test]
    fn modify_copies_a_shared_collection_and_keeps_the_others_shared() {
        let f = fixture();
        let changed_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection), Arc::new(Collection::new("Other"))];
        let held = collections.clone();

        assert!(modify(&mut collections, changed_id, |collection| {
            collection.rename(f.root_request, "Renamed")
        }));

        assert_eq!(
            collections[0].find_request(f.root_request).unwrap().name,
            "Renamed"
        );
        assert_eq!(held[0].find_request(f.root_request).unwrap().name, "Root");
        assert!(!Arc::ptr_eq(&collections[0], &held[0]));
        assert!(Arc::ptr_eq(&collections[1], &held[1]));
    }

    #[test]
    fn modify_an_unshared_collection_in_place() {
        let mut collections = vec![Arc::new(fixture().collection)];
        let id = collections[0].id;
        let before = Arc::as_ptr(&collections[0]);

        assert!(modify(&mut collections, id, |collection| {
            collection.name = "Renamed".into();
            true
        }));

        assert_eq!(Arc::as_ptr(&collections[0]), before);
        assert_eq!(collections[0].name, "Renamed");
    }

    #[test]
    fn modify_a_missing_collection_does_nothing() {
        let mut collections = vec![Arc::new(Collection::new("API"))];
        assert!(!modify(&mut collections, Uuid::new_v4(), |_| true));
    }
}
