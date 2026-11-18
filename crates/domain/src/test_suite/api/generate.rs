//! Steps generated from the saved requests in a collection or folder.

use std::sync::Arc;

use uuid::Uuid;

use crate::test_suite::{Check, RequestRef, Step, TestSuite, edit::modify_steps};
use crate::{
    collection::{Collection, Item},
    response::StatusClass,
};

/// A step sending `request` and checking that the status is 2xx.
pub fn generated_step(request: RequestRef) -> Step {
    let mut step = Step::new(request);
    step.checks.push(Check::StatusClass {
        class: StatusClass::Success,
    });
    step
}

/// A [`generated_step`] for every saved request in the folder, or the whole
/// collection for `None`, subfolders included, in tree order. `None` if
/// there's no such folder.
pub fn generated_steps(collection: &Collection, folder_id: Option<Uuid>) -> Option<Vec<Step>> {
    let items = match folder_id {
        Some(id) => &collection.find_folder(id)?.items,
        None => &collection.items,
    };
    let mut steps = Vec::new();
    collect(items, collection.id, &mut steps);
    Some(steps)
}

fn collect(items: &[Item], collection_id: Uuid, steps: &mut Vec<Step>) {
    for item in items {
        match item {
            Item::Request(saved) => steps.push(generated_step(RequestRef {
                collection_id,
                request_id: saved.id,
            })),
            Item::Folder(folder) => collect(&folder.items, collection_id, steps),
        }
    }
}

/// Appends `new` to the suite's steps. Returns `false`, changing (and
/// copying) nothing, if `new` is empty or there's no such API suite.
pub fn add_steps(suites: &mut [Arc<TestSuite>], suite_id: Uuid, new: Vec<Step>) -> bool {
    !new.is_empty()
        && suites
            .iter_mut()
            .find(|suite| suite.id == suite_id)
            .is_some_and(|suite| {
                modify_steps(suite, |steps| {
                    steps.extend(new);
                    true
                })
            })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collection::{Folder, SavedRequest},
        request::Request,
        test_suite::{SuiteType, create, edit::find},
    };

    struct Tree {
        collection: Collection,
        users: Uuid,
        /// Request ids in tree order.
        all: Vec<Uuid>,
        in_users: Vec<Uuid>,
    }

    /// Health, Users > (Get user, Admin > Promote), Logout.
    fn tree() -> Tree {
        let mut collection = Collection::new("API");
        let request = |name: &str| SavedRequest::new(name, Request::default());
        let (health, get_user, promote, logout) = (
            request("Health"),
            request("Get user"),
            request("Promote"),
            request("Logout"),
        );
        let ids = [health.id, get_user.id, promote.id, logout.id];
        let (users, admin) = (Folder::new("Users"), Folder::new("Admin"));
        let (users_id, admin_id) = (users.id, admin.id);
        collection.add_item(None, Item::Request(health));
        collection.add_item(None, Item::Folder(users));
        collection.add_item(Some(users_id), Item::Request(get_user));
        collection.add_item(Some(users_id), Item::Folder(admin));
        collection.add_item(Some(admin_id), Item::Request(promote));
        collection.add_item(None, Item::Request(logout));
        Tree {
            collection,
            users: users_id,
            all: ids.to_vec(),
            in_users: vec![ids[1], ids[2]],
        }
    }

    fn request_ids(steps: &[Step]) -> Vec<Uuid> {
        steps.iter().map(|s| s.request.request_id).collect()
    }

    #[test]
    fn steps_follow_tree_order_of_the_collection_or_folder() {
        let t = tree();
        let all = generated_steps(&t.collection, None).unwrap();
        assert_eq!(request_ids(&all), t.all);
        assert!(
            all.iter()
                .all(|s| s.request.collection_id == t.collection.id)
        );

        let users = generated_steps(&t.collection, Some(t.users)).unwrap();
        assert_eq!(request_ids(&users), t.in_users);

        assert_eq!(generated_steps(&t.collection, Some(Uuid::new_v4())), None);
        assert_eq!(
            generated_steps(&Collection::new("Empty"), None),
            Some(Vec::new())
        );
    }

    #[test]
    fn generated_steps_check_for_a_2xx_status() {
        let steps = generated_steps(&tree().collection, None).unwrap();
        for step in &steps {
            assert_eq!(
                step.checks,
                [Check::StatusClass {
                    class: StatusClass::Success
                }]
            );
            assert_eq!(step.checks[0].label(), "Status is 2xx");
            assert!(step.enabled && step.name.is_none() && step.extract.is_empty());
        }
    }

    #[test]
    fn add_steps_appends_to_api_suites_only() {
        let t = tree();
        let mut suites = Vec::new();
        let api = create(&mut suites, SuiteType::Api, None);
        let load = create(&mut suites, SuiteType::Load, None);
        let generated = generated_steps(&t.collection, None).unwrap();

        assert!(add_steps(&mut suites, api, generated[..1].to_vec()));
        assert!(add_steps(&mut suites, api, generated[1..].to_vec()));
        assert_eq!(
            request_ids(&find(&suites, api).unwrap().api().unwrap().steps),
            t.all
        );

        let before = suites.clone();
        assert!(!add_steps(&mut suites, api, Vec::new()));
        assert!(!add_steps(&mut suites, load, generated.clone()));
        assert!(!add_steps(&mut suites, Uuid::new_v4(), generated));
        assert_eq!(suites, before);
        assert!(Arc::ptr_eq(&suites[0], &before[0]));
        assert!(find(&suites, load).is_some());
    }
}
