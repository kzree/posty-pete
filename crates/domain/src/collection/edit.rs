use std::sync::Arc;

use uuid::Uuid;

use super::{
    Collection, Item, Location, NEW_COLLECTION_NAME, NEW_REQUEST_NAME, SavedRequest, locate, modify,
};
use crate::request::{Auth, KeyValue, Request};

/// Adds a request at `location`, creating the collection for
/// `Location::NewCollection`. Returns the collection and request ids, or
/// `None` (changing nothing) if the collection or folder doesn't exist.
pub fn add_request_at(
    collections: &mut Vec<Arc<Collection>>,
    location: Location,
    name: impl Into<String>,
    request: Request,
) -> Option<(Uuid, Uuid)> {
    let saved = SavedRequest::new(name, request);
    let request_id = saved.id;
    let item = Item::Request(saved);
    match location {
        Location::NewCollection => {
            let mut collection = Collection::new(NEW_COLLECTION_NAME);
            collection.items.push(item);
            let collection_id = collection.id;
            collections.push(Arc::new(collection));
            Some((collection_id, request_id))
        }
        Location::Folder {
            collection_id,
            folder_id,
        } => modify(collections, collection_id, |collection| {
            collection.add_item(folder_id, item)
        })
        .then_some((collection_id, request_id)),
    }
}

/// Inserts a copy of the saved request right after it, named "<name> (Copy)".
/// The copy has no origin, so a spec update leaves it alone. Returns the
/// copy's id, or `None`, changing (and copying) nothing, if there's no such
/// request.
pub fn duplicate_request(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    request_id: Uuid,
) -> Option<Uuid> {
    collections
        .iter()
        .find(|collection| collection.id == collection_id)?
        .find_request(request_id)?;
    let mut id = None;
    modify(collections, collection_id, |collection| {
        let Some((items, index)) = locate(&mut collection.items, request_id) else {
            return false;
        };
        let Item::Request(original) = &items[index] else {
            return false;
        };
        let copy = SavedRequest {
            name: format!("{} (Copy)", original.name),
            ..SavedRequest::new("", original.request.clone())
        };
        id = Some(copy.id);
        items.insert(index + 1, Item::Request(copy));
        true
    });
    id
}

/// Replaces the collection's variables. Returns `false`, changing (and
/// copying) nothing, if there's no such collection or they're the same.
pub fn set_variables(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    variables: Vec<KeyValue>,
) -> bool {
    let unchanged = collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .is_none_or(|collection| collection.variables == variables);
    !unchanged
        && modify(collections, collection_id, |collection| {
            collection.variables = variables;
            true
        })
}

/// Replaces the collection's auth; Inherit is stored as `None`. Returns
/// `false`, changing (and copying) nothing, if there's no such collection or
/// it's the same.
pub fn set_auth(collections: &mut [Arc<Collection>], collection_id: Uuid, auth: Auth) -> bool {
    let auth = match auth {
        Auth::Inherit => Auth::None,
        auth => auth,
    };
    let unchanged = collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .is_none_or(|collection| collection.auth == auth);
    !unchanged
        && modify(collections, collection_id, |collection| {
            collection.auth = auth;
            true
        })
}

/// The name and location Save As starts with. A saved request (`linked`, as
/// collection and request ids) goes next to itself, named `typed_name` or
/// else its stored name; a draft goes to the root of `draft_collection` if
/// it exists, else of the first collection.
pub fn save_as_defaults(
    collections: &[Arc<Collection>],
    linked: Option<(Uuid, Uuid)>,
    typed_name: Option<String>,
    draft_collection: Option<Uuid>,
) -> (String, Location) {
    let (name, location) = match linked {
        Some((collection_id, request_id)) => {
            let collection = collections
                .iter()
                .find(|collection| collection.id == collection_id);
            let name = typed_name.or_else(|| {
                collection
                    .and_then(|collection| collection.find_request(request_id))
                    .map(|saved| saved.name.clone())
            });
            let folder_id = collection
                .and_then(|collection| collection.ancestors(request_id))
                .and_then(|ancestors| ancestors.last().copied());
            let location = Location::Folder {
                collection_id,
                folder_id,
            };
            (name, location)
        }
        None => {
            let location = collections
                .iter()
                .find(|collection| Some(collection.id) == draft_collection)
                .or(collections.first())
                .map_or(Location::NewCollection, |collection| Location::Folder {
                    collection_id: collection.id,
                    folder_id: None,
                });
            (None, location)
        }
    };
    (
        name.unwrap_or_else(|| NEW_REQUEST_NAME.to_string()),
        location,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collection::{Origin, test_support::*},
        request::{Body, RawKind, RawText},
    };

    #[test]
    fn new_requests_inherit_auth() {
        let mut collections = Vec::new();
        let (collection_id, request_id) = add_request_at(
            &mut collections,
            Location::NewCollection,
            NEW_REQUEST_NAME,
            Request::default(),
        )
        .unwrap();
        let collection = &collections[0];
        assert_eq!(collection.id, collection_id);
        assert_eq!(collection.auth, Auth::None);
        assert_eq!(
            collection.find_request(request_id).unwrap().request.auth,
            Auth::Inherit
        );
    }

    fn json(collections: &[Arc<Collection>]) -> Vec<serde_json::Value> {
        collections
            .iter()
            .map(|collection| serde_json::to_value(&**collection).unwrap())
            .collect()
    }

    #[test]
    fn add_request_at_a_folder() {
        let f = fixture();
        let collection_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection)];
        let location = Location::Folder {
            collection_id,
            folder_id: Some(f.inner),
        };

        let (added_to, id) = add_request_at(
            &mut collections,
            location,
            "Copy",
            request("example.com/copy"),
        )
        .unwrap();

        assert_eq!(added_to, collection_id);
        let saved = collections[0].find_request(id).unwrap();
        assert_eq!(saved.name, "Copy");
        assert_eq!(saved.request.url, "example.com/copy");
        assert_eq!(collections[0].ancestors(id), Some(vec![f.outer, f.inner]));
        assert_eq!(collections.len(), 1);
    }

    #[test]
    fn add_request_at_the_root() {
        let f = fixture();
        let collection_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection)];
        let location = Location::Folder {
            collection_id,
            folder_id: None,
        };

        let (_, id) =
            add_request_at(&mut collections, location, "Top", Request::default()).unwrap();

        assert_eq!(collections[0].items.len(), 3);
        assert_eq!(collections[0].ancestors(id), Some(vec![]));
    }

    #[test]
    fn add_request_at_a_new_collection() {
        let mut collections = vec![Arc::new(fixture().collection)];

        let (collection_id, id) = add_request_at(
            &mut collections,
            Location::NewCollection,
            "First",
            request("example.com/first"),
        )
        .unwrap();

        assert_eq!(collections.len(), 2);
        let created = &collections[1];
        assert_eq!(created.id, collection_id);
        assert_eq!(created.name, NEW_COLLECTION_NAME);
        assert_eq!(created.items.len(), 1);
        assert_eq!(created.find_request(id).unwrap().name, "First");
    }

    #[test]
    fn add_request_at_a_missing_location_changes_nothing() {
        let f = fixture();
        let collection_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection)];
        let before = json(&collections);

        let missing_folder = Location::Folder {
            collection_id,
            folder_id: Some(Uuid::new_v4()),
        };
        let missing_collection = Location::Folder {
            collection_id: Uuid::new_v4(),
            folder_id: None,
        };
        let under_request = Location::Folder {
            collection_id,
            folder_id: Some(f.root_request),
        };
        for location in [missing_folder, missing_collection, under_request] {
            assert!(
                add_request_at(&mut collections, location, "Lost", Request::default()).is_none()
            );
        }

        assert_eq!(json(&collections), before);
    }

    #[test]
    fn save_as_defaults_put_a_nested_request_in_its_folder_under_its_stored_name() {
        let f = fixture();
        let collection_id = f.collection.id;
        let (name, location) = save_as_defaults(
            &[Arc::new(f.collection)],
            Some((collection_id, f.deep_request)),
            None,
            None,
        );
        assert_eq!(name, "Deep");
        assert_eq!(
            location,
            Location::Folder {
                collection_id,
                folder_id: Some(f.inner),
            }
        );
    }

    #[test]
    fn save_as_defaults_prefer_the_typed_name_and_root_for_a_root_request() {
        let f = fixture();
        let collection_id = f.collection.id;
        let (name, location) = save_as_defaults(
            &[Arc::new(f.collection)],
            Some((collection_id, f.root_request)),
            Some("Edited".into()),
            None,
        );
        assert_eq!(name, "Edited");
        assert_eq!(
            location,
            Location::Folder {
                collection_id,
                folder_id: None,
            }
        );
    }

    #[test]
    fn save_as_defaults_put_a_draft_at_the_draft_collection_root() {
        let first = Arc::new(Collection::new("First"));
        let second = Arc::new(Collection::new("Second"));
        let second_id = second.id;
        let (_, location) = save_as_defaults(&[first, second], None, None, Some(second_id));
        assert_eq!(
            location,
            Location::Folder {
                collection_id: second_id,
                folder_id: None,
            }
        );
    }

    #[test]
    fn save_as_defaults_put_a_draft_at_the_first_collection_root() {
        let first = fixture().collection;
        let second = Collection::new("Other");
        let first_id = first.id;
        let (name, location) = save_as_defaults(
            &[Arc::new(first), Arc::new(second)],
            None,
            Some("Ignored".into()),
            Some(Uuid::new_v4()),
        );
        assert_eq!(name, NEW_REQUEST_NAME);
        assert_eq!(
            location,
            Location::Folder {
                collection_id: first_id,
                folder_id: None,
            }
        );
    }

    #[test]
    fn save_as_defaults_without_collections_offer_a_new_collection() {
        let (name, location) = save_as_defaults(&[], None, None, Some(Uuid::new_v4()));
        assert_eq!(name, NEW_REQUEST_NAME);
        assert_eq!(location, Location::NewCollection);
    }

    #[test]
    fn duplicate_request_inserts_a_copy_after_it_at_the_root() {
        let f = fixture();
        let collection_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection), Arc::new(Collection::new("Other"))];
        let held = collections.clone();

        let copy = duplicate_request(&mut collections, collection_id, f.root_request).unwrap();

        assert_eq!(
            item_ids(&collections[0].items),
            [f.root_request, copy, f.outer]
        );
        let original = collections[0].find_request(f.root_request).unwrap();
        let copied = collections[0].find_request(copy).unwrap();
        assert_ne!(copy, f.root_request);
        assert_eq!(copied.name, "Root (Copy)");
        assert_eq!(copied.request, original.request);
        assert_eq!(held[0].items.len(), 2);
        assert!(Arc::ptr_eq(&collections[1], &held[1]));
    }

    #[test]
    fn duplicate_request_inserts_a_copy_after_it_in_a_nested_folder() {
        let mut f = fixture();
        let last = SavedRequest::new("Last", request("example.com/last"));
        let last_id = last.id;
        assert!(f.collection.add_item(Some(f.inner), Item::Request(last)));
        let collection_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection)];

        let copy = duplicate_request(&mut collections, collection_id, f.deep_request).unwrap();

        let inner = collections[0].find_folder(f.inner).unwrap();
        assert_eq!(item_ids(&inner.items), [f.deep_request, copy, last_id]);
        assert_eq!(
            collections[0].find_request(copy).unwrap().name,
            "Deep (Copy)"
        );
        assert_eq!(item_ids(&collections[0].items), [f.root_request, f.outer]);
    }

    #[test]
    fn duplicating_twice_or_a_copy_isnt_numbered() {
        let f = fixture();
        let collection_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection)];

        let first = duplicate_request(&mut collections, collection_id, f.root_request).unwrap();
        let second = duplicate_request(&mut collections, collection_id, f.root_request).unwrap();
        let of_copy = duplicate_request(&mut collections, collection_id, first).unwrap();

        assert_eq!(
            item_ids(&collections[0].items),
            [f.root_request, second, first, of_copy, f.outer]
        );
        let name = |id| collections[0].find_request(id).unwrap().name.clone();
        assert_eq!(name(first), "Root (Copy)");
        assert_eq!(name(second), "Root (Copy)");
        assert_eq!(name(of_copy), "Root (Copy) (Copy)");
    }

    #[test]
    fn duplicate_request_shares_the_raw_body_and_drops_the_origin() {
        let request = Request {
            body: Body::Raw {
                kind: RawKind::Json,
                text: RawText::from("{}"),
            },
            ..Request::default()
        };
        let mut saved = SavedRequest::new("Imported", request);
        saved.origin = Some(Origin {
            key: "GET /users".into(),
            hash: saved.content_hash(),
            untagged: true,
        });
        let request_id = saved.id;
        let mut collection = Collection::new("API");
        collection.items.push(Item::Request(saved));
        let collection_id = collection.id;
        let mut collections = vec![Arc::new(collection)];

        let copy = duplicate_request(&mut collections, collection_id, request_id).unwrap();

        assert!(RawText::ptr_eq(
            raw_text(&collections[0], request_id),
            raw_text(&collections[0], copy)
        ));
        assert!(collections[0].find_request(copy).unwrap().origin.is_none());
        assert!(
            collections[0]
                .find_request(request_id)
                .unwrap()
                .origin
                .is_some()
        );
    }

    #[test]
    fn duplicate_a_missing_request_changes_nothing() {
        let f = fixture();
        let collection_id = f.collection.id;
        let mut collections = vec![Arc::new(f.collection)];
        let held = collections.clone();

        assert!(duplicate_request(&mut collections, collection_id, Uuid::new_v4()).is_none());
        assert!(duplicate_request(&mut collections, collection_id, f.outer).is_none());
        assert!(duplicate_request(&mut collections, Uuid::new_v4(), f.root_request).is_none());
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
    }

    #[test]
    fn set_variables_replaces_them() {
        let mut collections = vec![Arc::new(Collection::new("API"))];
        let id = collections[0].id;
        let held = collections.clone();
        let variables = vec![variable("host", "example.com"), variable("token", "t")];

        assert!(set_variables(&mut collections, id, variables.clone()));

        assert_eq!(collections[0].variables, variables);
        assert!(held[0].variables.is_empty());
    }

    #[test]
    fn set_variables_to_the_same_ones_changes_nothing() {
        let mut collection = Collection::new("API");
        collection.variables = vec![variable("host", "example.com")];
        let mut collections = vec![Arc::new(collection)];
        let id = collections[0].id;
        let held = collections.clone();

        assert!(!set_variables(
            &mut collections,
            id,
            vec![variable("host", "example.com")]
        ));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
    }

    #[test]
    fn set_variables_of_a_missing_collection_does_nothing() {
        let mut collections = vec![Arc::new(Collection::new("API"))];
        assert!(!set_variables(
            &mut collections,
            Uuid::new_v4(),
            vec![variable("host", "example.com")]
        ));
        assert!(collections[0].variables.is_empty());
    }

    #[test]
    fn set_auth_replaces_it_and_copies_a_shared_collection() {
        let mut collections = vec![Arc::new(Collection::new("API"))];
        let id = collections[0].id;
        let held = collections.clone();
        let auth = Auth::Bearer {
            token: "{{token}}".into(),
        };

        assert!(set_auth(&mut collections, id, auth.clone()));

        assert_eq!(collections[0].auth, auth);
        assert_eq!(held[0].auth, Auth::None);
    }

    #[test]
    fn set_auth_to_the_same_changes_nothing() {
        let mut collection = Collection::new("API");
        collection.auth = Auth::Bearer { token: "t".into() };
        let mut collections = vec![Arc::new(collection)];
        let id = collections[0].id;
        let held = collections.clone();

        assert!(!set_auth(
            &mut collections,
            id,
            Auth::Bearer { token: "t".into() }
        ));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
    }

    #[test]
    fn set_auth_stores_inherit_as_none() {
        let mut collection = Collection::new("API");
        collection.auth = Auth::Bearer { token: "t".into() };
        let mut collections = vec![Arc::new(collection)];
        let id = collections[0].id;

        assert!(set_auth(&mut collections, id, Auth::Inherit));
        assert_eq!(collections[0].auth, Auth::None);

        let held = collections.clone();
        assert!(!set_auth(&mut collections, id, Auth::Inherit));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
    }

    #[test]
    fn set_auth_of_a_missing_collection_does_nothing() {
        let mut collections = vec![Arc::new(Collection::new("API"))];
        assert!(!set_auth(
            &mut collections,
            Uuid::new_v4(),
            Auth::Bearer { token: "t".into() }
        ));
        assert_eq!(collections[0].auth, Auth::None);
    }
}
