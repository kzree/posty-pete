use std::{collections::HashMap, sync::Arc};

use uuid::Uuid;

use super::{Collection, modify};
use crate::{
    environment::{Environment, NEW_ENVIRONMENT_NAME, copy_of, unique_name},
    request::{Auth, KeyValue},
};

/// Adds an environment named [`NEW_ENVIRONMENT_NAME`], numbered if that's
/// taken. Returns its id, or `None` if there's no such collection.
pub fn add_environment(collections: &mut [Arc<Collection>], collection_id: Uuid) -> Option<Uuid> {
    let mut id = None;
    modify(collections, collection_id, |collection| {
        let names = collection.environments.iter().map(|env| env.name.as_str());
        let environment = Environment::new(unique_name(NEW_ENVIRONMENT_NAME, names));
        id = Some(environment.id);
        collection.environments.push(environment);
        true
    });
    id
}

/// Returns `false`, changing (and copying) nothing, if there's no such
/// environment or the name is the same.
pub fn rename_environment(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
    name: impl Into<String>,
) -> bool {
    let name = name.into();
    find_environment(collections, collection_id, environment_id)
        .is_some_and(|environment| environment.name != name)
        && modify_environment(collections, collection_id, environment_id, |environment| {
            environment.name = name;
        })
}

/// Inserts a copy of the environment after it, in the same collection (see
/// [`copy_of`]). Returns the copy's id, or `None`, changing (and
/// copying) nothing, if there's no such environment.
pub fn duplicate_environment(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
) -> Option<Uuid> {
    find_environment(collections, collection_id, environment_id)?;
    let mut id = None;
    modify(collections, collection_id, |collection| {
        let environments = &mut collection.environments;
        let Some(index) = environments.iter().position(|env| env.id == environment_id) else {
            return false;
        };
        let names = environments.iter().map(|env| env.name.as_str());
        let copy = copy_of(&environments[index], names);
        id = Some(copy.id);
        environments.insert(index + 1, copy);
        true
    });
    id
}

/// Returns `false` if there's no such environment.
pub fn delete_environment(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
) -> bool {
    find_environment(collections, collection_id, environment_id).is_some()
        && modify(collections, collection_id, |collection| {
            collection
                .environments
                .retain(|env| env.id != environment_id);
            true
        })
}

/// Replaces the environment's variables. Returns `false`, changing (and
/// copying) nothing, if there's no such environment or they're the same.
pub fn set_environment_variables(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
    variables: Vec<KeyValue>,
) -> bool {
    find_environment(collections, collection_id, environment_id)
        .is_some_and(|environment| environment.variables != variables)
        && modify_environment(collections, collection_id, environment_id, |environment| {
            environment.variables = variables;
        })
}

/// Replaces the environment's auth; Inherit means not set. Returns `false`,
/// changing (and copying) nothing, if there's no such environment or it's the
/// same.
pub fn set_environment_auth(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
    auth: Auth,
) -> bool {
    find_environment(collections, collection_id, environment_id)
        .is_some_and(|environment| environment.auth != auth)
        && modify_environment(collections, collection_id, environment_id, |environment| {
            environment.auth = auth;
        })
}

fn find_environment(
    collections: &[Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
) -> Option<&Environment> {
    collections
        .iter()
        .find(|collection| collection.id == collection_id)?
        .environment(environment_id)
}

fn modify_environment(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
    f: impl FnOnce(&mut Environment),
) -> bool {
    modify(collections, collection_id, |collection| {
        collection
            .environments
            .iter_mut()
            .find(|env| env.id == environment_id)
            .map(f)
            .is_some()
    })
}

/// Bases the environment on shared environment `base`, or unlinks it for
/// `None`. Returns `false`, changing (and copying) nothing, if there's no such
/// environment or the base is the same.
pub fn set_environment_base(
    collections: &mut [Arc<Collection>],
    collection_id: Uuid,
    environment_id: Uuid,
    base: Option<Uuid>,
) -> bool {
    find_environment(collections, collection_id, environment_id)
        .is_some_and(|environment| environment.base != base)
        && modify_environment(collections, collection_id, environment_id, |environment| {
            environment.base = base;
        })
}

/// Unlinks every environment based on shared environment `base`, copying only
/// the collections that have one. Returns their ids.
pub fn unlink_base(collections: &mut [Arc<Collection>], base: Uuid) -> Vec<Uuid> {
    let is_based = |environment: &Environment| environment.base == Some(base);
    collections
        .iter_mut()
        .filter(|collection| collection.environments.iter().any(is_based))
        .map(|collection| {
            let collection = Arc::make_mut(collection);
            for environment in &mut collection.environments {
                if is_based(environment) {
                    environment.base = None;
                }
            }
            collection.id
        })
        .collect()
}

/// How many collection environments are based on each shared environment,
/// by its id.
pub fn base_counts(collections: &[Arc<Collection>]) -> HashMap<Uuid, usize> {
    let mut counts = HashMap::new();
    let bases = collections
        .iter()
        .flat_map(|collection| &collection.environments)
        .filter_map(|environment| environment.base);
    for base in bases {
        *counts.entry(base).or_insert(0) += 1;
    }
    counts
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collection::{set_variables, test_support::*},
        environment,
    };

    fn with_environment(variables: Vec<KeyValue>) -> (Vec<Arc<Collection>>, Uuid, Uuid) {
        let mut collections = vec![Arc::new(Collection::new("API"))];
        let collection_id = collections[0].id;
        let environment_id = add_environment(&mut collections, collection_id).unwrap();
        set_environment_variables(&mut collections, collection_id, environment_id, variables);
        (collections, collection_id, environment_id)
    }

    #[test]
    fn json_without_environments_loads_and_environments_round_trip() {
        let json = r#"{"id": "6f1c1f9e-4a5b-4c3d-9e8f-0a1b2c3d4e5f", "name": "Old", "items": []}"#;
        let loaded: Collection = serde_json::from_str(json).unwrap();
        assert!(loaded.environments.is_empty());

        let (collections, _, environment_id) =
            with_environment(vec![variable("host", "staging.example.com")]);
        let value = serde_json::to_value(&*collections[0]).unwrap();
        assert_eq!(value["environments"][0]["name"], NEW_ENVIRONMENT_NAME);
        let reloaded: Collection = serde_json::from_value(value).unwrap();
        assert_eq!(reloaded.environments, collections[0].environments);
        assert_eq!(reloaded.environments[0].id, environment_id);
    }

    #[test]
    fn variables_with_an_environment_put_its_rows_first() {
        let mut disabled = variable("token", "env-token");
        disabled.enabled = false;
        let (mut collections, collection_id, environment_id) =
            with_environment(vec![variable("host", "staging"), disabled]);
        assert!(set_variables(
            &mut collections,
            collection_id,
            vec![variable("host", "local"), variable("token", "t")]
        ));
        let collection = &collections[0];

        let variables = collection.layers(Some(environment_id), &[]).variables();
        assert_eq!(variables.get("host"), Some("staging"));
        assert_eq!(variables.get("token"), Some("t"));

        let variables = collection.layers(None, &[]).variables();
        assert_eq!(variables.get("host"), Some("local"));
        assert_eq!(
            collection.layers(Some(Uuid::new_v4()), &[]).variables(),
            collection.layers(None, &[]).variables()
        );
    }

    /// A shared environment with `host`, `token` and `region`.
    fn shared_base() -> Vec<Arc<Environment>> {
        let mut shared = Vec::new();
        let id = environment::add(&mut shared);
        environment::set_variables(
            &mut shared,
            id,
            vec![
                variable("host", "shared-host"),
                variable("token", "shared-token"),
                variable("region", "eu"),
            ],
        );
        shared
    }

    #[test]
    fn variables_with_a_based_environment_layer_environment_base_collection() {
        let shared = shared_base();
        let mut disabled = variable("token", "own-token");
        disabled.enabled = false;
        let (mut collections, collection_id, environment_id) =
            with_environment(vec![variable("host", "own-host"), disabled]);
        set_variables(
            &mut collections,
            collection_id,
            vec![
                variable("region", "us"),
                variable("token", "collection-token"),
                variable("user", "me"),
            ],
        );
        assert!(set_environment_base(
            &mut collections,
            collection_id,
            environment_id,
            Some(shared[0].id)
        ));

        let variables = collections[0]
            .layers(Some(environment_id), &shared)
            .variables();
        assert_eq!(variables.get("host"), Some("own-host"));
        assert_eq!(variables.get("token"), Some("shared-token"));
        assert_eq!(variables.get("region"), Some("eu"));
        assert_eq!(variables.get("user"), Some("me"));

        let without_environment = collections[0].layers(None, &shared).variables();
        assert_eq!(without_environment.get("region"), Some("us"));
    }

    #[test]
    fn variables_with_a_missing_base_ignore_it() {
        let (mut collections, collection_id, environment_id) =
            with_environment(vec![variable("host", "own-host")]);
        set_variables(
            &mut collections,
            collection_id,
            vec![variable("region", "us")],
        );
        set_environment_base(
            &mut collections,
            collection_id,
            environment_id,
            Some(Uuid::new_v4()),
        );

        let shared = shared_base();
        let variables = collections[0]
            .layers(Some(environment_id), &shared)
            .variables();
        assert_eq!(variables.get("host"), Some("own-host"));
        assert_eq!(variables.get("region"), Some("us"));
        assert_eq!(variables.get("token"), None);
    }

    #[test]
    fn set_environment_base_only_when_it_changes() {
        let (mut collections, collection_id, environment_id) = with_environment(Vec::new());
        let base = Uuid::new_v4();
        let held = collections.clone();

        assert!(!set_environment_base(
            &mut collections,
            collection_id,
            environment_id,
            None
        ));
        assert!(!set_environment_base(
            &mut collections,
            collection_id,
            Uuid::new_v4(),
            Some(base)
        ));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));

        assert!(set_environment_base(
            &mut collections,
            collection_id,
            environment_id,
            Some(base)
        ));
        assert_eq!(collections[0].environments[0].base, Some(base));
        assert_eq!(held[0].environments[0].base, None);
        assert!(set_environment_base(
            &mut collections,
            collection_id,
            environment_id,
            None
        ));
        assert_eq!(collections[0].environments[0].base, None);
    }

    #[test]
    fn unlink_base_touches_only_referencing_collections() {
        let deleted = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut collections = Vec::new();
        for base in [Some(deleted), Some(other), None] {
            let (mut one, collection_id, environment_id) = with_environment(Vec::new());
            set_environment_base(&mut one, collection_id, environment_id, base);
            collections.append(&mut one);
        }
        let second = collections[1].id;
        let also_based = add_environment(&mut collections, second).unwrap();
        set_environment_base(&mut collections, second, also_based, Some(deleted));
        let held = collections.clone();

        let changed = unlink_base(&mut collections, deleted);
        assert_eq!(changed, [collections[0].id, collections[1].id]);
        assert_eq!(collections[0].environments[0].base, None);
        assert_eq!(collections[1].environments[0].base, Some(other));
        assert_eq!(collections[1].environment(also_based).unwrap().base, None);
        assert!(Arc::ptr_eq(&collections[2], &held[2]));
        assert_eq!(held[0].environments[0].base, Some(deleted));

        assert!(unlink_base(&mut collections, deleted).is_empty());
    }

    #[test]
    fn base_counts_count_environments_per_base() {
        let (base, other) = (Uuid::new_v4(), Uuid::new_v4());
        let mut collections = Vec::new();
        for base in [Some(base), Some(other), None] {
            let (mut one, collection_id, environment_id) = with_environment(Vec::new());
            set_environment_base(&mut one, collection_id, environment_id, base);
            collections.append(&mut one);
        }
        let second = collections[1].id;
        let also_based = add_environment(&mut collections, second).unwrap();
        set_environment_base(&mut collections, second, also_based, Some(base));

        let counts = base_counts(&collections);
        assert_eq!(counts.len(), 2);
        assert_eq!(counts[&base], 2);
        assert_eq!(counts[&other], 1);
    }

    #[test]
    fn json_with_unbased_environments_writes_no_base() {
        let (collections, _, _) = with_environment(Vec::new());
        let value = serde_json::to_value(&*collections[0]).unwrap();
        assert!(value["environments"][0].get("base").is_none());
    }

    #[test]
    fn add_environment_numbers_taken_default_names() {
        let mut collections = vec![Arc::new(Collection::new("API"))];
        let id = collections[0].id;
        let first = add_environment(&mut collections, id).unwrap();
        let second = add_environment(&mut collections, id).unwrap();
        assert!(rename_environment(&mut collections, id, first, "Local"));
        let third = add_environment(&mut collections, id).unwrap();
        add_environment(&mut collections, id).unwrap();

        let names: Vec<_> = collections[0]
            .environments
            .iter()
            .map(|env| env.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "Local",
                "New environment 2",
                "New environment",
                "New environment 3"
            ]
        );
        assert_ne!(second, third);
        assert!(add_environment(&mut collections, Uuid::new_v4()).is_none());
    }

    #[test]
    fn rename_environment_only_when_it_changes() {
        let (mut collections, collection_id, environment_id) = with_environment(Vec::new());
        let held = collections.clone();

        assert!(!rename_environment(
            &mut collections,
            collection_id,
            environment_id,
            NEW_ENVIRONMENT_NAME
        ));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
        assert!(!rename_environment(
            &mut collections,
            collection_id,
            Uuid::new_v4(),
            "Prod"
        ));
        assert!(!rename_environment(
            &mut collections,
            Uuid::new_v4(),
            environment_id,
            "Prod"
        ));

        assert!(rename_environment(
            &mut collections,
            collection_id,
            environment_id,
            "Prod"
        ));
        assert_eq!(
            collections[0].environment(environment_id).unwrap().name,
            "Prod"
        );
        assert_eq!(held[0].environments[0].name, NEW_ENVIRONMENT_NAME);
    }

    #[test]
    fn duplicate_environment_inserts_a_copy_after_it_with_the_same_base() {
        let mut disabled = variable("token", "t");
        disabled.enabled = false;
        let rows = vec![variable("host", "staging"), disabled];
        let (mut collections, collection_id, original) = with_environment(rows.clone());
        let base = Uuid::new_v4();
        set_environment_base(&mut collections, collection_id, original, Some(base));
        let last = add_environment(&mut collections, collection_id).unwrap();
        let held = collections.clone();

        let copy = duplicate_environment(&mut collections, collection_id, original).unwrap();
        let environments = &collections[0].environments;
        let ids: Vec<_> = environments.iter().map(|env| env.id).collect();
        assert_eq!(ids, [original, copy, last]);
        let copied = &environments[1];
        assert_eq!(copied.name, "New environment copy");
        assert_eq!(copied.variables, rows);
        assert_eq!(copied.base, Some(base));
        assert_eq!(base_counts(&collections)[&base], 2);
        assert_eq!(held[0].environments.len(), 2);

        let again = duplicate_environment(&mut collections, collection_id, original).unwrap();
        assert_eq!(
            collections[0].environment(again).unwrap().name,
            "New environment copy 2"
        );

        let held = collections.clone();
        assert!(duplicate_environment(&mut collections, collection_id, Uuid::new_v4()).is_none());
        assert!(duplicate_environment(&mut collections, Uuid::new_v4(), original).is_none());
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
    }

    #[test]
    fn delete_environment_removes_only_it() {
        let (mut collections, collection_id, deleted) = with_environment(Vec::new());
        let kept = add_environment(&mut collections, collection_id).unwrap();

        assert!(delete_environment(&mut collections, collection_id, deleted));
        assert!(collections[0].environment(deleted).is_none());
        assert!(collections[0].environment(kept).is_some());

        let held = collections.clone();
        assert!(!delete_environment(
            &mut collections,
            collection_id,
            deleted
        ));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
    }

    #[test]
    fn set_environment_variables_only_when_they_change() {
        let rows = vec![variable("host", "staging")];
        let (mut collections, collection_id, environment_id) = with_environment(rows.clone());
        assert_eq!(collections[0].environments[0].variables, rows);
        let held = collections.clone();

        assert!(!set_environment_variables(
            &mut collections,
            collection_id,
            environment_id,
            rows.clone()
        ));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));
        assert!(!set_environment_variables(
            &mut collections,
            collection_id,
            Uuid::new_v4(),
            Vec::new()
        ));

        assert!(set_environment_variables(
            &mut collections,
            collection_id,
            environment_id,
            Vec::new()
        ));
        assert!(collections[0].environments[0].variables.is_empty());
        assert_eq!(held[0].environments[0].variables, rows);
        assert!(collections[0].variables.is_empty());
    }

    #[test]
    fn set_environment_auth_only_when_it_changes_and_copies_on_write() {
        let (mut collections, collection_id, environment_id) = with_environment(Vec::new());
        let held = collections.clone();
        let bearer = Auth::Bearer { token: "t".into() };

        assert!(!set_environment_auth(
            &mut collections,
            collection_id,
            environment_id,
            Auth::Inherit
        ));
        assert!(!set_environment_auth(
            &mut collections,
            collection_id,
            Uuid::new_v4(),
            bearer.clone()
        ));
        assert!(!set_environment_auth(
            &mut collections,
            Uuid::new_v4(),
            environment_id,
            bearer.clone()
        ));
        assert!(Arc::ptr_eq(&collections[0], &held[0]));

        assert!(set_environment_auth(
            &mut collections,
            collection_id,
            environment_id,
            bearer.clone()
        ));
        assert_eq!(collections[0].environments[0].auth, bearer);
        assert_eq!(held[0].environments[0].auth, Auth::Inherit);
        assert_eq!(collections[0].auth, Auth::None);

        let changed = collections.clone();
        assert!(!set_environment_auth(
            &mut collections,
            collection_id,
            environment_id,
            bearer
        ));
        assert!(Arc::ptr_eq(&collections[0], &changed[0]));

        assert!(set_environment_auth(
            &mut collections,
            collection_id,
            environment_id,
            Auth::Inherit
        ));
        assert_eq!(collections[0].environments[0].auth, Auth::Inherit);
    }

    #[test]
    fn duplicate_environment_copies_auth() {
        let (mut collections, collection_id, environment_id) = with_environment(Vec::new());
        let bearer = Auth::Bearer { token: "t".into() };
        set_environment_auth(
            &mut collections,
            collection_id,
            environment_id,
            bearer.clone(),
        );

        let copy = duplicate_environment(&mut collections, collection_id, environment_id).unwrap();
        assert_eq!(collections[0].environment(copy).unwrap().auth, bearer);
    }
}
