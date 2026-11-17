use std::sync::Arc;

use uuid::Uuid;

use super::{RequestRef, TestSuite};
use crate::collection::Collection;

/// A step or endpoint whose request can't be used as is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrokenReference {
    /// The step's or endpoint's id.
    pub id: Uuid,
    pub request: RequestRef,
    pub problem: ReferenceProblem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceProblem {
    /// The request, or its whole collection, was deleted.
    Missing,
    /// A collection suite's step or endpoint uses a request from another
    /// collection.
    OtherCollection,
}

/// The suite's steps or endpoints whose request is missing or, for a
/// collection suite, in another collection, in order.
pub fn references(suite: &TestSuite, collections: &[Arc<Collection>]) -> Vec<BrokenReference> {
    suite
        .requests()
        .into_iter()
        .filter_map(|(id, request)| {
            let problem = if request.find(collections).is_none() {
                ReferenceProblem::Missing
            } else if suite
                .collection_id
                .is_some_and(|own| own != request.collection_id)
            {
                ReferenceProblem::OtherCollection
            } else {
                return None;
            };
            Some(BrokenReference {
                id,
                request,
                problem,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collection::{Item, SavedRequest},
        test_suite::{ApiSuite, LoadEndpoint, LoadTest, Step, SuiteKind},
    };

    struct Fixture {
        collections: Vec<Arc<Collection>>,
        own: RequestRef,
        other: RequestRef,
        deleted_request: RequestRef,
        deleted_collection: RequestRef,
    }

    fn collection_with_request(name: &str) -> (Collection, RequestRef) {
        let mut collection = Collection::new(name);
        let saved = SavedRequest::new("Get", Default::default());
        let reference = RequestRef {
            collection_id: collection.id,
            request_id: saved.id,
        };
        collection.items.push(Item::Request(saved));
        (collection, reference)
    }

    fn fixture() -> Fixture {
        let (own_collection, own) = collection_with_request("Own");
        let (other_collection, other) = collection_with_request("Other");
        Fixture {
            deleted_request: RequestRef {
                request_id: Uuid::new_v4(),
                ..own
            },
            deleted_collection: RequestRef {
                collection_id: Uuid::new_v4(),
                request_id: Uuid::new_v4(),
            },
            collections: vec![Arc::new(own_collection), Arc::new(other_collection)],
            own,
            other,
        }
    }

    fn api_suite(collection_id: Option<Uuid>, requests: &[RequestRef]) -> TestSuite {
        let steps = requests.iter().copied().map(Step::new).collect();
        TestSuite::new(
            "API",
            collection_id,
            SuiteKind::Api(ApiSuite {
                steps,
                ..ApiSuite::default()
            }),
        )
    }

    fn problems(
        suite: &TestSuite,
        collections: &[Arc<Collection>],
    ) -> Vec<(Uuid, ReferenceProblem)> {
        references(suite, collections)
            .into_iter()
            .map(|broken| (broken.request.request_id, broken.problem))
            .collect()
    }

    #[test]
    fn collection_suite_reports_missing_and_other_collection() {
        let f = fixture();
        let suite = api_suite(
            Some(f.own.collection_id),
            &[f.own, f.other, f.deleted_request, f.deleted_collection],
        );
        assert_eq!(
            problems(&suite, &f.collections),
            vec![
                (f.other.request_id, ReferenceProblem::OtherCollection),
                (f.deleted_request.request_id, ReferenceProblem::Missing),
                (f.deleted_collection.request_id, ReferenceProblem::Missing),
            ]
        );
    }

    #[test]
    fn standalone_suite_reports_only_missing() {
        let f = fixture();
        let suite = api_suite(None, &[f.own, f.other, f.deleted_request]);
        assert_eq!(
            problems(&suite, &f.collections),
            vec![(f.deleted_request.request_id, ReferenceProblem::Missing)]
        );
    }

    #[test]
    fn reports_the_step_or_endpoint_id() {
        let f = fixture();
        let suite = api_suite(None, &[f.own, f.deleted_request]);
        let SuiteKind::Api(api) = &suite.kind else {
            unreachable!()
        };
        assert_eq!(
            references(&suite, &f.collections),
            vec![BrokenReference {
                id: api.steps[1].id,
                request: f.deleted_request,
                problem: ReferenceProblem::Missing,
            }]
        );
    }

    #[test]
    fn load_test_endpoints_are_checked() {
        let f = fixture();
        let endpoints = vec![
            LoadEndpoint::new(f.own),
            LoadEndpoint::new(f.other),
            LoadEndpoint::new(f.deleted_collection),
        ];
        let suite = TestSuite::new(
            "Load",
            Some(f.own.collection_id),
            SuiteKind::Load(LoadTest {
                endpoints,
                ..LoadTest::default()
            }),
        );
        assert_eq!(
            problems(&suite, &f.collections),
            vec![
                (f.other.request_id, ReferenceProblem::OtherCollection),
                (f.deleted_collection.request_id, ReferenceProblem::Missing),
            ]
        );
    }

    #[test]
    fn nothing_broken_is_empty() {
        let f = fixture();
        assert!(
            problems(
                &api_suite(Some(f.own.collection_id), &[f.own]),
                &f.collections
            )
            .is_empty()
        );
        assert!(problems(&api_suite(None, &[]), &f.collections).is_empty());
    }
}
