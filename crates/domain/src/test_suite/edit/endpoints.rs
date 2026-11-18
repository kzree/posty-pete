//! Single-suite edits of a load test's endpoints.

use std::sync::Arc;

use uuid::Uuid;

use super::move_from;
use crate::test_suite::{LoadEndpoint, RequestRef, TestSuite, Thresholds};

/// Appends an endpoint sending `request`, with weight 1. Returns its id, or
/// `None`, changing (and copying) nothing, if it's not a load test.
pub fn add_endpoint(suite: &mut Arc<TestSuite>, request: RequestRef) -> Option<Uuid> {
    let endpoint = LoadEndpoint::new(request);
    let id = endpoint.id;
    modify_endpoints(suite, |endpoints| {
        endpoints.push(endpoint);
        true
    })
    .then_some(id)
}

/// Returns `false`, changing (and copying) nothing, if there's no such
/// endpoint.
pub fn remove_endpoint(suite: &mut Arc<TestSuite>, endpoint_id: Uuid) -> bool {
    let index =
        endpoints(suite).and_then(|endpoints| endpoints.iter().position(|e| e.id == endpoint_id));
    index.is_some_and(|index| {
        modify_endpoints(suite, |endpoints| {
            endpoints.remove(index);
            true
        })
    })
}

/// Moves the endpoint to index `to` of the reordered list; see
/// [`super::move_step`].
pub fn move_endpoint(suite: &mut Arc<TestSuite>, endpoint_id: Uuid, to: usize) -> bool {
    let from =
        endpoints(suite).and_then(|endpoints| move_from(endpoints, |e| e.id, endpoint_id, to));
    from.is_some_and(|from| {
        modify_endpoints(suite, |endpoints| {
            let endpoint = endpoints.remove(from);
            endpoints.insert(to, endpoint);
            true
        })
    })
}

/// Sets the endpoint's weight, at least 1. Returns `false`, changing (and
/// copying) nothing, if there's no such endpoint or it's the same.
pub fn set_endpoint_weight(suite: &mut Arc<TestSuite>, endpoint_id: Uuid, weight: u32) -> bool {
    let weight = weight.max(1);
    modify_endpoint(suite, endpoint_id, |endpoint| {
        (endpoint.weight != weight).then(|| endpoint.weight = weight)
    })
}

/// Sets the endpoint's threshold override; one without any threshold is
/// stored as `None`. Returns `false`, changing (and copying) nothing, if
/// there's no such endpoint or it's the same.
pub fn set_endpoint_thresholds(
    suite: &mut Arc<TestSuite>,
    endpoint_id: Uuid,
    thresholds: Option<Thresholds>,
) -> bool {
    let thresholds = thresholds.filter(|t| *t != Thresholds::default());
    modify_endpoint(suite, endpoint_id, |endpoint| {
        (endpoint.thresholds != thresholds).then(|| endpoint.thresholds = thresholds)
    })
}

/// Points the endpoint at another request, keeping its weight and
/// thresholds. Returns `false`, changing (and copying) nothing, if there's
/// no such endpoint or it already uses `request`.
pub fn set_endpoint_request(
    suite: &mut Arc<TestSuite>,
    endpoint_id: Uuid,
    request: RequestRef,
) -> bool {
    modify_endpoint(suite, endpoint_id, |endpoint| {
        (endpoint.request != request).then(|| endpoint.request = request)
    })
}

/// Runs `f` on a copy of the endpoint and stores it if `f` returns `Some`,
/// copying the suite only then.
fn modify_endpoint(
    suite: &mut Arc<TestSuite>,
    endpoint_id: Uuid,
    f: impl FnOnce(&mut LoadEndpoint) -> Option<()>,
) -> bool {
    let Some(index) =
        endpoints(suite).and_then(|endpoints| endpoints.iter().position(|e| e.id == endpoint_id))
    else {
        return false;
    };
    let mut endpoint = endpoints(suite).map(|e| e[index].clone()).unwrap();
    f(&mut endpoint).is_some()
        && modify_endpoints(suite, |endpoints| {
            endpoints[index] = endpoint;
            true
        })
}

fn endpoints(suite: &TestSuite) -> Option<&[LoadEndpoint]> {
    suite.load().map(|load| load.endpoints.as_slice())
}

fn modify_endpoints(
    suite: &mut Arc<TestSuite>,
    f: impl FnOnce(&mut Vec<LoadEndpoint>) -> bool,
) -> bool {
    suite.load().is_some()
        && Arc::make_mut(suite)
            .load_mut()
            .is_some_and(|load| f(&mut load.endpoints))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_suite::{
        SuiteType,
        test_support::{empty_suite, request_ref},
    };

    fn new_suite(suite_type: SuiteType) -> Arc<TestSuite> {
        Arc::new(empty_suite("Suite", None, suite_type))
    }

    fn endpoint_ids(suite: &TestSuite) -> Vec<Uuid> {
        endpoints(suite).unwrap().iter().map(|e| e.id).collect()
    }

    fn endpoint(suite: &TestSuite, id: Uuid) -> &LoadEndpoint {
        endpoints(suite)
            .unwrap()
            .iter()
            .find(|e| e.id == id)
            .unwrap()
    }

    /// A load test with three endpoints, and their ids.
    fn with_endpoints() -> (Arc<TestSuite>, Vec<Uuid>) {
        let mut suite = new_suite(SuiteType::Load);
        let endpoints = (0..3)
            .map(|_| add_endpoint(&mut suite, request_ref()).unwrap())
            .collect();
        (suite, endpoints)
    }

    #[test]
    fn add_endpoint_appends_with_weight_one() {
        let mut suite = new_suite(SuiteType::Load);
        let request = request_ref();
        let first = add_endpoint(&mut suite, request).unwrap();
        let second = add_endpoint(&mut suite, request_ref()).unwrap();

        assert_eq!(endpoint_ids(&suite), [first, second]);
        assert_eq!(
            *endpoint(&suite, first),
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
        let mut api = new_suite(SuiteType::Api);
        let before = api.clone();
        let id = Uuid::new_v4();

        assert_eq!(add_endpoint(&mut api, request_ref()), None);
        assert!(!remove_endpoint(&mut api, id));
        assert!(!move_endpoint(&mut api, id, 0));
        assert!(!set_endpoint_weight(&mut api, id, 2));
        assert!(!set_endpoint_thresholds(&mut api, id, None));
        assert!(!set_endpoint_request(&mut api, id, request_ref()));
        assert!(Arc::ptr_eq(&before, &api));
    }

    #[test]
    fn remove_endpoint_removes_only_it() {
        let (mut suite, e) = with_endpoints();
        assert!(remove_endpoint(&mut suite, e[0]));
        assert_eq!(endpoint_ids(&suite), [e[1], e[2]]);
        assert!(!remove_endpoint(&mut suite, e[0]));
    }

    #[test]
    fn move_endpoint_reorders_and_rejects_no_ops() {
        let (mut suite, e) = with_endpoints();
        assert!(move_endpoint(&mut suite, e[2], 0));
        assert_eq!(endpoint_ids(&suite), [e[2], e[0], e[1]]);

        let before = suite.clone();
        assert!(!move_endpoint(&mut suite, e[2], 0));
        assert!(!move_endpoint(&mut suite, e[2], 5));
        assert!(Arc::ptr_eq(&before, &suite));
    }

    #[test]
    fn weight_is_at_least_one_and_no_ops_dont_copy() {
        let (mut suite, e) = with_endpoints();
        assert!(set_endpoint_weight(&mut suite, e[1], 5));
        assert_eq!(endpoint(&suite, e[1]).weight, 5);
        assert!(set_endpoint_weight(&mut suite, e[1], 0));
        assert_eq!(endpoint(&suite, e[1]).weight, 1);

        let before = suite.clone();
        assert!(!set_endpoint_weight(&mut suite, e[1], 1));
        assert!(!set_endpoint_weight(&mut suite, e[0], 0));
        assert!(!set_endpoint_weight(&mut suite, Uuid::new_v4(), 3));
        assert!(Arc::ptr_eq(&before, &suite));
    }

    #[test]
    fn empty_threshold_overrides_are_cleared() {
        let (mut suite, e) = with_endpoints();
        let own = Thresholds {
            warning_ms: Some(100),
            danger_ms: None,
        };
        assert!(set_endpoint_thresholds(&mut suite, e[0], Some(own)));
        assert_eq!(endpoint(&suite, e[0]).thresholds, Some(own));
        assert!(!set_endpoint_thresholds(&mut suite, e[0], Some(own)));
        assert!(set_endpoint_thresholds(
            &mut suite,
            e[0],
            Some(Thresholds::default())
        ));
        assert_eq!(endpoint(&suite, e[0]).thresholds, None);

        let before = suite.clone();
        assert!(!set_endpoint_thresholds(
            &mut suite,
            e[1],
            Some(Thresholds::default())
        ));
        assert!(Arc::ptr_eq(&before, &suite));
    }

    #[test]
    fn set_endpoint_request_keeps_weight_and_thresholds() {
        let (mut suite, e) = with_endpoints();
        set_endpoint_weight(&mut suite, e[2], 4);
        let request = request_ref();
        assert!(set_endpoint_request(&mut suite, e[2], request));
        assert!(!set_endpoint_request(&mut suite, e[2], request));
        let endpoint = endpoint(&suite, e[2]);
        assert_eq!((endpoint.request, endpoint.weight), (request, 4));
    }
}
