use std::sync::Arc;

use uuid::Uuid;

use super::{
    ApiOptions, Check, Extraction, LoadEndpoint, RequestRef, Step, SuiteKind, SuiteType, TestSuite,
};
use crate::{collection::Collection, environment::unique_name};

pub fn find(suites: &[Arc<TestSuite>], id: Uuid) -> Option<&TestSuite> {
    suites
        .iter()
        .find(|suite| suite.id == id)
        .map(|suite| &**suite)
}

/// Runs `f` on the suite, copying it first if it's shared. Returns what `f`
/// returns, or `false` if there's no such suite.
pub fn modify(
    suites: &mut [Arc<TestSuite>],
    id: Uuid,
    f: impl FnOnce(&mut TestSuite) -> bool,
) -> bool {
    suites
        .iter_mut()
        .find(|suite| suite.id == id)
        .is_some_and(|suite| f(Arc::make_mut(suite)))
}

/// Adds an empty suite in the collection, or standalone for `None`, named
/// "New API test suite" or "New load test", numbered if another suite in the
/// same group has that name. Returns its id.
pub fn create(
    suites: &mut Vec<Arc<TestSuite>>,
    suite_type: SuiteType,
    collection_id: Option<Uuid>,
) -> Uuid {
    let names = suites
        .iter()
        .filter(|suite| suite.collection_id == collection_id)
        .map(|suite| suite.name.as_str());
    let name = unique_name(suite_type.new_name(), names);
    let suite = TestSuite::new(name, collection_id, SuiteKind::new(suite_type));
    let id = suite.id;
    suites.push(Arc::new(suite));
    id
}

/// Returns `false`, changing (and copying) nothing, if there's no such suite
/// or the name is the same.
pub fn rename(suites: &mut [Arc<TestSuite>], id: Uuid, name: impl Into<String>) -> bool {
    let name = name.into();
    find(suites, id).is_some_and(|suite| suite.name != name)
        && modify(suites, id, |suite| {
            suite.name = name;
            true
        })
}

/// Inserts a copy of the suite right after it, named "<name> (Copy)", with
/// new ids for it and its steps or endpoints. Returns the copy's id, or
/// `None` if there's no such suite.
pub fn duplicate(suites: &mut Vec<Arc<TestSuite>>, id: Uuid) -> Option<Uuid> {
    let index = suites.iter().position(|suite| suite.id == id)?;
    let original = &suites[index];
    let mut copy = TestSuite {
        name: format!("{} (Copy)", original.name),
        ..TestSuite::new("", original.collection_id, original.kind.clone())
    };
    match &mut copy.kind {
        SuiteKind::Api(api) => api.steps.iter_mut().for_each(|s| s.id = Uuid::new_v4()),
        SuiteKind::Load(load) => load
            .endpoints
            .iter_mut()
            .for_each(|e| e.id = Uuid::new_v4()),
    }
    let copy_id = copy.id;
    suites.insert(index + 1, Arc::new(copy));
    Some(copy_id)
}

/// Returns `false` if there's no such suite.
pub fn delete(suites: &mut Vec<Arc<TestSuite>>, id: Uuid) -> bool {
    let before = suites.len();
    suites.retain(|suite| suite.id != id);
    suites.len() != before
}

/// Deletes the collection's suites, for when the collection is deleted.
/// Returns their ids.
pub fn delete_for_collection(suites: &mut Vec<Arc<TestSuite>>, collection_id: Uuid) -> Vec<Uuid> {
    let mut deleted = Vec::new();
    suites.retain(|suite| {
        let keep = suite.collection_id != Some(collection_id);
        if !keep {
            deleted.push(suite.id);
        }
        keep
    });
    deleted
}

/// Makes the suites whose collection isn't in `collections` standalone.
/// Returns their ids.
pub fn detach_orphans(suites: &mut [Arc<TestSuite>], collections: &[Arc<Collection>]) -> Vec<Uuid> {
    let mut detached = Vec::new();
    for suite in suites.iter_mut() {
        let orphaned = suite
            .collection_id
            .is_some_and(|id| !collections.iter().any(|c| c.id == id));
        if orphaned {
            Arc::make_mut(suite).collection_id = None;
            detached.push(suite.id);
        }
    }
    detached
}

/// Sets an API suite's options, with `repeat` at least 1. Returns `false`,
/// changing (and copying) nothing, if there's no such API suite or they're
/// the same.
pub fn set_options(suites: &mut [Arc<TestSuite>], suite_id: Uuid, options: ApiOptions) -> bool {
    let options = ApiOptions {
        repeat: options.repeat.max(1),
        ..options
    };
    let differs = find(suites, suite_id).is_some_and(|suite| match &suite.kind {
        SuiteKind::Api(api) => api.options != options,
        SuiteKind::Load(_) => false,
    });
    differs
        && modify(suites, suite_id, |suite| match &mut suite.kind {
            SuiteKind::Api(api) => {
                api.options = options;
                true
            }
            SuiteKind::Load(_) => false,
        })
}

/// Appends a step running `request`. Returns its id, or `None`, changing
/// (and copying) nothing, if there's no such API suite.
pub fn add_step(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    request: RequestRef,
) -> Option<Uuid> {
    steps(suites, suite_id)?;
    let step = Step::new(request);
    let id = step.id;
    modify_steps(suites, suite_id, |steps| {
        steps.push(step);
        true
    })
    .then_some(id)
}

/// Returns `false`, changing (and copying) nothing, if there's no such step.
pub fn remove_step(suites: &mut [Arc<TestSuite>], suite_id: Uuid, step_id: Uuid) -> bool {
    let index =
        steps(suites, suite_id).and_then(|steps| steps.iter().position(|s| s.id == step_id));
    index.is_some_and(|index| {
        modify_steps(suites, suite_id, |steps| {
            steps.remove(index);
            true
        })
    })
}

/// Moves the step to index `to` of the reordered list. Returns `false`,
/// changing (and copying) nothing, if there's no such step, `to` is out of
/// range or it's already there.
pub fn move_step(suites: &mut [Arc<TestSuite>], suite_id: Uuid, step_id: Uuid, to: usize) -> bool {
    let from = steps(suites, suite_id).and_then(|steps| move_from(steps, |s| s.id, step_id, to));
    from.is_some_and(|from| {
        modify_steps(suites, suite_id, |steps| {
            let step = steps.remove(from);
            steps.insert(to, step);
            true
        })
    })
}

/// Runs `f` on the step, copying the suite first if it's shared. Returns
/// what `f` returns, or `false` if there's no such step.
pub fn modify_step(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    f: impl FnOnce(&mut Step) -> bool,
) -> bool {
    find_step(suites, suite_id, step_id).is_some()
        && modify_steps(suites, suite_id, |steps| {
            steps
                .iter_mut()
                .find(|step| step.id == step_id)
                .is_some_and(f)
        })
}

/// Sets the step's name; `None` shows the request's name. Returns `false`,
/// changing (and copying) nothing, if there's no such step or the name is
/// the same.
pub fn rename_step(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    name: Option<String>,
) -> bool {
    find_step(suites, suite_id, step_id).is_some_and(|step| step.name != name)
        && modify_step(suites, suite_id, step_id, |step| {
            step.name = name;
            true
        })
}

/// Returns `false`, changing (and copying) nothing, if there's no such step
/// or it already is.
pub fn set_step_enabled(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    enabled: bool,
) -> bool {
    find_step(suites, suite_id, step_id).is_some_and(|step| step.enabled != enabled)
        && modify_step(suites, suite_id, step_id, |step| {
            step.enabled = enabled;
            true
        })
}

/// Points the step at another request, keeping its checks and extractions.
/// Returns `false`, changing (and copying) nothing, if there's no such step
/// or it already uses `request`.
pub fn set_step_request(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    request: RequestRef,
) -> bool {
    find_step(suites, suite_id, step_id).is_some_and(|step| step.request != request)
        && modify_step(suites, suite_id, step_id, |step| {
            step.request = request;
            true
        })
}

/// Inserts a copy of the step right after it, with a new id. Returns the
/// copy's id, or `None` if there's no such step.
pub fn duplicate_step(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
) -> Option<Uuid> {
    let index = steps(suites, suite_id)?
        .iter()
        .position(|s| s.id == step_id)?;
    let copy = Step {
        id: Uuid::new_v4(),
        ..steps(suites, suite_id)?[index].clone()
    };
    let id = copy.id;
    modify_steps(suites, suite_id, |steps| {
        steps.insert(index + 1, copy);
        true
    })
    .then_some(id)
}

/// Appends a check to the step. Returns `false` if there's no such step.
pub fn add_check(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    check: Check,
) -> bool {
    modify_step(suites, suite_id, step_id, |step| {
        step.checks.push(check);
        true
    })
}

/// Replaces the step's check at `index`. Returns `false`, changing (and
/// copying) nothing, if there's no such check or it's the same.
pub fn set_check(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    index: usize,
    check: Check,
) -> bool {
    set_item(suites, suite_id, step_id, CHECKS, index, check)
}

/// Returns `false` if there's no such check.
pub fn remove_check(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    index: usize,
) -> bool {
    remove_item(suites, suite_id, step_id, CHECKS, index)
}

/// Appends an extraction to the step. Returns `false` if there's no such step.
pub fn add_extraction(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    extraction: Extraction,
) -> bool {
    modify_step(suites, suite_id, step_id, |step| {
        step.extract.push(extraction);
        true
    })
}

/// Replaces the step's extraction at `index`. Returns `false`, changing (and
/// copying) nothing, if there's no such extraction or it's the same.
pub fn set_extraction(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    index: usize,
    extraction: Extraction,
) -> bool {
    set_item(suites, suite_id, step_id, EXTRACTIONS, index, extraction)
}

/// Returns `false` if there's no such extraction.
pub fn remove_extraction(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    index: usize,
) -> bool {
    remove_item(suites, suite_id, step_id, EXTRACTIONS, index)
}

/// Appends an endpoint sending `request`, with weight 1. Returns its id, or
/// `None`, changing (and copying) nothing, if there's no such load test.
pub fn add_endpoint(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    request: RequestRef,
) -> Option<Uuid> {
    endpoints(suites, suite_id)?;
    let endpoint = LoadEndpoint::new(request);
    let id = endpoint.id;
    modify_endpoints(suites, suite_id, |endpoints| {
        endpoints.push(endpoint);
        true
    })
    .then_some(id)
}

/// Returns `false`, changing (and copying) nothing, if there's no such
/// endpoint.
pub fn remove_endpoint(suites: &mut [Arc<TestSuite>], suite_id: Uuid, endpoint_id: Uuid) -> bool {
    let index = endpoints(suites, suite_id)
        .and_then(|endpoints| endpoints.iter().position(|e| e.id == endpoint_id));
    index.is_some_and(|index| {
        modify_endpoints(suites, suite_id, |endpoints| {
            endpoints.remove(index);
            true
        })
    })
}

/// Moves the endpoint to index `to` of the reordered list; see [`move_step`].
pub fn move_endpoint(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    endpoint_id: Uuid,
    to: usize,
) -> bool {
    let from = endpoints(suites, suite_id)
        .and_then(|endpoints| move_from(endpoints, |e| e.id, endpoint_id, to));
    from.is_some_and(|from| {
        modify_endpoints(suites, suite_id, |endpoints| {
            let endpoint = endpoints.remove(from);
            endpoints.insert(to, endpoint);
            true
        })
    })
}

/// The current index of `id` if moving it to `to` changes something.
fn move_from<T>(items: &[T], id_of: impl Fn(&T) -> Uuid, id: Uuid, to: usize) -> Option<usize> {
    let from = items.iter().position(|item| id_of(item) == id)?;
    (to < items.len() && to != from).then_some(from)
}

pub(super) fn steps(suites: &[Arc<TestSuite>], suite_id: Uuid) -> Option<&[Step]> {
    match &find(suites, suite_id)?.kind {
        SuiteKind::Api(api) => Some(&api.steps),
        SuiteKind::Load(_) => None,
    }
}

fn find_step(suites: &[Arc<TestSuite>], suite_id: Uuid, step_id: Uuid) -> Option<&Step> {
    steps(suites, suite_id)?.iter().find(|s| s.id == step_id)
}

/// One of a step's lists: its checks or extractions.
struct StepList<T> {
    get: fn(&Step) -> &Vec<T>,
    get_mut: fn(&mut Step) -> &mut Vec<T>,
}

const CHECKS: StepList<Check> = StepList {
    get: |step| &step.checks,
    get_mut: |step| &mut step.checks,
};

const EXTRACTIONS: StepList<Extraction> = StepList {
    get: |step| &step.extract,
    get_mut: |step| &mut step.extract,
};

fn set_item<T: PartialEq>(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    list: StepList<T>,
    index: usize,
    item: T,
) -> bool {
    find_step(suites, suite_id, step_id)
        .is_some_and(|step| (list.get)(step).get(index).is_some_and(|old| *old != item))
        && modify_step(suites, suite_id, step_id, |step| {
            (list.get_mut)(step)[index] = item;
            true
        })
}

fn remove_item<T>(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    step_id: Uuid,
    list: StepList<T>,
    index: usize,
) -> bool {
    find_step(suites, suite_id, step_id).is_some_and(|step| index < (list.get)(step).len())
        && modify_step(suites, suite_id, step_id, |step| {
            (list.get_mut)(step).remove(index);
            true
        })
}

fn endpoints(suites: &[Arc<TestSuite>], suite_id: Uuid) -> Option<&[LoadEndpoint]> {
    match &find(suites, suite_id)?.kind {
        SuiteKind::Load(load) => Some(&load.endpoints),
        SuiteKind::Api(_) => None,
    }
}

pub(super) fn modify_steps(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    f: impl FnOnce(&mut Vec<Step>) -> bool,
) -> bool {
    modify(suites, suite_id, |suite| match &mut suite.kind {
        SuiteKind::Api(api) => f(&mut api.steps),
        SuiteKind::Load(_) => false,
    })
}

fn modify_endpoints(
    suites: &mut [Arc<TestSuite>],
    suite_id: Uuid,
    f: impl FnOnce(&mut Vec<LoadEndpoint>) -> bool,
) -> bool {
    modify(suites, suite_id, |suite| match &mut suite.kind {
        SuiteKind::Load(load) => f(&mut load.endpoints),
        SuiteKind::Api(_) => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_suite::{ApiSuite, LoadTest, Thresholds};

    fn request_ref() -> RequestRef {
        RequestRef {
            collection_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        }
    }

    fn names(suites: &[Arc<TestSuite>]) -> Vec<&str> {
        suites.iter().map(|suite| suite.name.as_str()).collect()
    }

    fn step_ids(suites: &[Arc<TestSuite>], suite_id: Uuid) -> Vec<Uuid> {
        steps(suites, suite_id)
            .unwrap()
            .iter()
            .map(|s| s.id)
            .collect()
    }

    fn endpoint_ids(suites: &[Arc<TestSuite>], suite_id: Uuid) -> Vec<Uuid> {
        endpoints(suites, suite_id)
            .unwrap()
            .iter()
            .map(|e| e.id)
            .collect()
    }

    /// An API suite with three steps, and their ids.
    fn with_steps() -> (Vec<Arc<TestSuite>>, Uuid, Vec<Uuid>) {
        let mut suites = Vec::new();
        let id = create(&mut suites, SuiteType::Api, None);
        let steps = (0..3)
            .map(|_| add_step(&mut suites, id, request_ref()).unwrap())
            .collect();
        (suites, id, steps)
    }

    /// A load test with three endpoints, and their ids.
    fn with_endpoints() -> (Vec<Arc<TestSuite>>, Uuid, Vec<Uuid>) {
        let mut suites = Vec::new();
        let id = create(&mut suites, SuiteType::Load, None);
        let endpoints = (0..3)
            .map(|_| add_endpoint(&mut suites, id, request_ref()).unwrap())
            .collect();
        (suites, id, endpoints)
    }

    #[test]
    fn set_options_changes_api_suites_only() {
        let mut suites = Vec::new();
        let api = create(&mut suites, SuiteType::Api, None);
        let load = create(&mut suites, SuiteType::Load, None);
        let options = ApiOptions {
            repeat: 0,
            delay_ms: 250,
            data_file: Some("users.csv".into()),
        };
        assert!(set_options(&mut suites, api, options.clone()));
        let SuiteKind::Api(stored) = &find(&suites, api).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(
            stored.options,
            ApiOptions {
                repeat: 1,
                ..options.clone()
            }
        );

        let before = suites.clone();
        assert!(!set_options(&mut suites, api, options.clone()));
        assert!(!set_options(&mut suites, load, options.clone()));
        assert!(!set_options(&mut suites, Uuid::new_v4(), options));
        assert!(suites.iter().zip(&before).all(|(a, b)| Arc::ptr_eq(a, b)));
    }

    #[test]
    fn create_names_and_numbers_per_group() {
        let mut suites = Vec::new();
        let collection = Uuid::new_v4();
        let api = create(&mut suites, SuiteType::Api, None);
        create(&mut suites, SuiteType::Api, None);
        create(&mut suites, SuiteType::Load, None);
        let in_collection = create(&mut suites, SuiteType::Api, Some(collection));
        let load_in_collection = create(&mut suites, SuiteType::Load, Some(collection));

        assert_eq!(
            names(&suites),
            [
                "New API test suite",
                "New API test suite 2",
                "New load test",
                "New API test suite",
                "New load test",
            ]
        );
        let api = find(&suites, api).unwrap();
        assert_eq!(
            (api.collection_id, api.suite_type()),
            (None, SuiteType::Api)
        );
        assert_eq!(api.kind, SuiteKind::Api(ApiSuite::default()));
        let suite = find(&suites, in_collection).unwrap();
        assert_eq!(suite.collection_id, Some(collection));
        let load = find(&suites, load_in_collection).unwrap();
        assert_eq!(load.kind, SuiteKind::Load(LoadTest::default()));
    }

    #[test]
    fn rename_only_when_it_changes() {
        let mut suites = Vec::new();
        let id = create(&mut suites, SuiteType::Api, None);
        let before = suites[0].clone();

        assert!(!rename(&mut suites, id, "New API test suite"));
        assert!(Arc::ptr_eq(&before, &suites[0]));
        assert!(rename(&mut suites, id, "Smoke"));
        assert_eq!(names(&suites), ["Smoke"]);
        assert_eq!(before.name, "New API test suite");
        assert!(!rename(&mut suites, Uuid::new_v4(), "Other"));
    }

    #[test]
    fn duplicate_inserts_a_copy_with_new_ids() {
        let (mut suites, id, steps) = with_steps();
        rename(&mut suites, id, "Smoke");
        let last = create(&mut suites, SuiteType::Load, None);

        let copy = duplicate(&mut suites, id).unwrap();
        assert_eq!(names(&suites), ["Smoke", "Smoke (Copy)", "New load test"]);
        assert_eq!(suites[1].id, copy);
        assert_eq!(suites[2].id, last);
        assert_ne!(copy, id);
        let copied = step_ids(&suites, copy);
        assert_eq!(copied.len(), 3);
        assert!(copied.iter().all(|step| !steps.contains(step)));
        let requests = |id| {
            find(&suites, id)
                .unwrap()
                .requests()
                .into_iter()
                .map(|(_, r)| r)
        };
        assert!(requests(id).eq(requests(copy)));

        assert_eq!(duplicate(&mut suites, Uuid::new_v4()), None);
    }

    #[test]
    fn duplicate_keeps_collection_and_load_settings() {
        let collection = Uuid::new_v4();
        let mut suites = Vec::new();
        let id = create(&mut suites, SuiteType::Load, Some(collection));
        let endpoint = add_endpoint(&mut suites, id, request_ref()).unwrap();
        modify(&mut suites, id, |suite| {
            let SuiteKind::Load(load) = &mut suite.kind else {
                return false;
            };
            load.timeout_ms = Some(1_000);
            load.endpoints[0].weight = 4;
            load.endpoints[0].thresholds = Some(Thresholds::default());
            true
        });

        let copy = duplicate(&mut suites, id).unwrap();
        let (original, copy) = (find(&suites, id).unwrap(), find(&suites, copy).unwrap());
        assert_eq!(copy.collection_id, Some(collection));
        let (SuiteKind::Load(original), SuiteKind::Load(copied)) = (&original.kind, &copy.kind)
        else {
            panic!("expected load tests")
        };
        assert_ne!(copied.endpoints[0].id, endpoint);
        let mut copied = copied.clone();
        copied.endpoints[0].id = endpoint;
        assert_eq!(&copied, original);
    }

    #[test]
    fn delete_removes_only_it() {
        let mut suites = Vec::new();
        let deleted = create(&mut suites, SuiteType::Api, None);
        let kept = create(&mut suites, SuiteType::Load, None);

        assert!(delete(&mut suites, deleted));
        assert!(!delete(&mut suites, deleted));
        assert!(find(&suites, deleted).is_none());
        assert!(find(&suites, kept).is_some());
    }

    #[test]
    fn delete_for_collection_removes_its_suites() {
        let (collection, other) = (Uuid::new_v4(), Uuid::new_v4());
        let mut suites = Vec::new();
        let api = create(&mut suites, SuiteType::Api, Some(collection));
        let standalone = create(&mut suites, SuiteType::Api, None);
        let load = create(&mut suites, SuiteType::Load, Some(collection));
        let elsewhere = create(&mut suites, SuiteType::Api, Some(other));

        assert_eq!(delete_for_collection(&mut suites, collection), [api, load]);
        let left: Vec<_> = suites.iter().map(|suite| suite.id).collect();
        assert_eq!(left, [standalone, elsewhere]);
        assert!(delete_for_collection(&mut suites, collection).is_empty());
    }

    #[test]
    fn detach_orphans_makes_suites_of_missing_collections_standalone() {
        let collection = Arc::new(Collection::new("Pets"));
        let mut suites = Vec::new();
        let kept = create(&mut suites, SuiteType::Api, Some(collection.id));
        let standalone = create(&mut suites, SuiteType::Api, None);
        let orphan = create(&mut suites, SuiteType::Load, Some(Uuid::new_v4()));
        let before = suites.clone();

        assert_eq!(
            detach_orphans(&mut suites, std::slice::from_ref(&collection)),
            [orphan]
        );
        assert_eq!(find(&suites, orphan).unwrap().collection_id, None);
        assert_eq!(
            find(&suites, kept).unwrap().collection_id,
            Some(collection.id)
        );
        assert!(Arc::ptr_eq(&suites[0], &before[0]));
        assert!(Arc::ptr_eq(&suites[1], &before[1]));
        assert_eq!(find(&suites, standalone).unwrap().collection_id, None);
        assert!(detach_orphans(&mut suites, &[collection]).is_empty());
    }

    #[test]
    fn add_step_appends_an_enabled_step() {
        let mut suites = Vec::new();
        let id = create(&mut suites, SuiteType::Api, None);
        let request = request_ref();
        let first = add_step(&mut suites, id, request).unwrap();
        let second = add_step(&mut suites, id, request_ref()).unwrap();

        assert_eq!(step_ids(&suites, id), [first, second]);
        let step = &steps(&suites, id).unwrap()[0];
        assert_eq!(
            *step,
            Step {
                id: first,
                ..Step::new(request)
            }
        );
        assert!(step.enabled);
    }

    #[test]
    fn steps_only_go_in_api_suites() {
        let mut suites = Vec::new();
        let load = create(&mut suites, SuiteType::Load, None);
        let before = suites[0].clone();

        assert_eq!(add_step(&mut suites, load, request_ref()), None);
        assert_eq!(add_step(&mut suites, Uuid::new_v4(), request_ref()), None);
        assert!(!remove_step(&mut suites, load, Uuid::new_v4()));
        assert!(!move_step(&mut suites, load, Uuid::new_v4(), 0));
        assert!(Arc::ptr_eq(&before, &suites[0]));
    }

    #[test]
    fn remove_step_removes_only_it() {
        let (mut suites, id, steps) = with_steps();
        assert!(remove_step(&mut suites, id, steps[1]));
        assert_eq!(step_ids(&suites, id), [steps[0], steps[2]]);

        let before = suites[0].clone();
        assert!(!remove_step(&mut suites, id, steps[1]));
        assert!(Arc::ptr_eq(&before, &suites[0]));
    }

    #[test]
    fn move_step_reorders() {
        let (mut suites, id, s) = with_steps();
        assert!(move_step(&mut suites, id, s[0], 2));
        assert_eq!(step_ids(&suites, id), [s[1], s[2], s[0]]);
        assert!(move_step(&mut suites, id, s[0], 0));
        assert_eq!(step_ids(&suites, id), [s[0], s[1], s[2]]);
        assert!(move_step(&mut suites, id, s[2], 1));
        assert_eq!(step_ids(&suites, id), [s[0], s[2], s[1]]);
    }

    #[test]
    fn move_step_rejects_no_ops() {
        let (mut suites, id, s) = with_steps();
        let before = suites[0].clone();
        assert!(!move_step(&mut suites, id, s[1], 1));
        assert!(!move_step(&mut suites, id, s[1], 3));
        assert!(!move_step(&mut suites, id, Uuid::new_v4(), 0));
        assert!(Arc::ptr_eq(&before, &suites[0]));
    }

    #[test]
    fn add_endpoint_appends_with_weight_one() {
        let mut suites = Vec::new();
        let id = create(&mut suites, SuiteType::Load, None);
        let request = request_ref();
        let first = add_endpoint(&mut suites, id, request).unwrap();
        let second = add_endpoint(&mut suites, id, request_ref()).unwrap();

        assert_eq!(endpoint_ids(&suites, id), [first, second]);
        let endpoint = &endpoints(&suites, id).unwrap()[0];
        assert_eq!(
            *endpoint,
            LoadEndpoint {
                id: first,
                request,
                weight: 1,
                thresholds: None,
            }
        );
    }

    #[test]
    fn endpoints_only_go_in_load_tests() {
        let mut suites = Vec::new();
        let api = create(&mut suites, SuiteType::Api, None);
        let before = suites[0].clone();

        assert_eq!(add_endpoint(&mut suites, api, request_ref()), None);
        assert_eq!(
            add_endpoint(&mut suites, Uuid::new_v4(), request_ref()),
            None
        );
        assert!(!remove_endpoint(&mut suites, api, Uuid::new_v4()));
        assert!(!move_endpoint(&mut suites, api, Uuid::new_v4(), 0));
        assert!(Arc::ptr_eq(&before, &suites[0]));
    }

    #[test]
    fn remove_endpoint_removes_only_it() {
        let (mut suites, id, e) = with_endpoints();
        assert!(remove_endpoint(&mut suites, id, e[0]));
        assert_eq!(endpoint_ids(&suites, id), [e[1], e[2]]);
        assert!(!remove_endpoint(&mut suites, id, e[0]));
    }

    #[test]
    fn move_endpoint_reorders_and_rejects_no_ops() {
        let (mut suites, id, e) = with_endpoints();
        assert!(move_endpoint(&mut suites, id, e[2], 0));
        assert_eq!(endpoint_ids(&suites, id), [e[2], e[0], e[1]]);

        let before = suites[0].clone();
        assert!(!move_endpoint(&mut suites, id, e[2], 0));
        assert!(!move_endpoint(&mut suites, id, e[2], 5));
        assert!(Arc::ptr_eq(&before, &suites[0]));
    }

    #[test]
    fn edits_copy_only_the_changed_suite() {
        let (mut suites, id, _) = with_steps();
        let other = create(&mut suites, SuiteType::Api, None);
        let untouched = suites[1].clone();
        let shared = suites[0].clone();

        add_step(&mut suites, id, request_ref()).unwrap();
        assert!(Arc::ptr_eq(&untouched, &suites[1]));
        assert_eq!(suites[1].id, other);
        assert_eq!(step_ids(&[shared], id).len(), 3);
        assert_eq!(step_ids(&suites, id).len(), 4);
    }

    #[test]
    fn rename_step_sets_or_clears_the_name() {
        let (mut suites, id, steps) = with_steps();
        assert!(rename_step(&mut suites, id, steps[1], Some("Login".into())));
        assert!(!rename_step(
            &mut suites,
            id,
            steps[1],
            Some("Login".into())
        ));
        assert_eq!(
            find_step(&suites, id, steps[1]).unwrap().name.as_deref(),
            Some("Login")
        );
        assert!(rename_step(&mut suites, id, steps[1], None));
        assert_eq!(find_step(&suites, id, steps[1]).unwrap().name, None);
        assert!(!rename_step(&mut suites, id, Uuid::new_v4(), None));
    }

    #[test]
    fn set_step_enabled_only_when_it_changes() {
        let (mut suites, id, steps) = with_steps();
        assert!(!set_step_enabled(&mut suites, id, steps[0], true));
        assert!(set_step_enabled(&mut suites, id, steps[0], false));
        assert!(!find_step(&suites, id, steps[0]).unwrap().enabled);
        assert!(find_step(&suites, id, steps[1]).unwrap().enabled);
    }

    #[test]
    fn set_step_request_repoints_and_keeps_the_rest() {
        let (mut suites, id, steps) = with_steps();
        rename_step(&mut suites, id, steps[2], Some("Kept".into()));
        let request = request_ref();
        assert!(set_step_request(&mut suites, id, steps[2], request));
        assert!(!set_step_request(&mut suites, id, steps[2], request));
        let step = find_step(&suites, id, steps[2]).unwrap();
        assert_eq!(
            (step.request, step.name.as_deref()),
            (request, Some("Kept"))
        );
    }

    #[test]
    fn duplicate_step_inserts_a_copy_after_it() {
        let (mut suites, id, steps) = with_steps();
        set_step_enabled(&mut suites, id, steps[0], false);
        let copy = duplicate_step(&mut suites, id, steps[0]).unwrap();
        assert_eq!(step_ids(&suites, id), [steps[0], copy, steps[1], steps[2]]);
        let (original, duplicate) = (
            find_step(&suites, id, steps[0]).unwrap(),
            find_step(&suites, id, copy).unwrap(),
        );
        assert_eq!(
            Step {
                id: original.id,
                ..duplicate.clone()
            },
            *original
        );
        assert_eq!(duplicate_step(&mut suites, id, Uuid::new_v4()), None);
    }

    #[test]
    fn step_edits_leave_other_suites_shared() {
        let (mut suites, id, steps) = with_steps();
        let other = create(&mut suites, SuiteType::Api, None);
        let before = suites.iter().find(|s| s.id == other).unwrap().clone();
        rename_step(&mut suites, id, steps[0], Some("A".into()));
        assert!(Arc::ptr_eq(
            &before,
            suites.iter().find(|s| s.id == other).unwrap()
        ));
        let shared = suites.iter().find(|s| s.id == id).unwrap().clone();
        assert!(!rename_step(&mut suites, id, steps[0], Some("A".into())));
        assert!(Arc::ptr_eq(
            &shared,
            suites.iter().find(|s| s.id == id).unwrap()
        ));
    }

    #[test]
    fn checks_are_added_replaced_and_removed() {
        let (mut suites, id, steps) = with_steps();
        let ok = Check::StatusEquals { status: 200 };
        let fast = Check::TimeBelow { ms: 500 };
        assert!(add_check(&mut suites, id, steps[1], ok.clone()));
        assert!(add_check(&mut suites, id, steps[1], fast.clone()));
        assert!(!add_check(&mut suites, id, Uuid::new_v4(), ok.clone()));

        let shared = suites[0].clone();
        assert!(!set_check(&mut suites, id, steps[1], 1, fast.clone()));
        assert!(!set_check(&mut suites, id, steps[1], 2, ok.clone()));
        assert!(Arc::ptr_eq(&shared, &suites[0]));
        let created = Check::StatusEquals { status: 201 };
        assert!(set_check(&mut suites, id, steps[1], 0, created.clone()));
        assert_eq!(
            find_step(&suites, id, steps[1]).unwrap().checks,
            [created, fast.clone()]
        );

        assert!(!remove_check(&mut suites, id, steps[1], 2));
        assert!(remove_check(&mut suites, id, steps[1], 0));
        assert_eq!(find_step(&suites, id, steps[1]).unwrap().checks, [fast]);
        assert!(find_step(&suites, id, steps[0]).unwrap().checks.is_empty());
    }

    #[test]
    fn extractions_are_added_replaced_and_removed() {
        use crate::test_suite::ExtractSource;

        let (mut suites, id, steps) = with_steps();
        let token = Extraction::new("token", ExtractSource::default());
        let status = Extraction::new("status", ExtractSource::Status);
        assert!(add_extraction(&mut suites, id, steps[0], token.clone()));
        assert!(add_extraction(&mut suites, id, steps[0], status.clone()));
        assert!(!set_extraction(
            &mut suites,
            id,
            steps[0],
            1,
            status.clone()
        ));
        let code = Extraction::new("code", ExtractSource::Status);
        assert!(set_extraction(&mut suites, id, steps[0], 1, code.clone()));
        assert!(remove_extraction(&mut suites, id, steps[0], 0));
        assert!(!remove_extraction(&mut suites, id, steps[0], 1));
        assert_eq!(find_step(&suites, id, steps[0]).unwrap().extract, [code]);
    }
}
