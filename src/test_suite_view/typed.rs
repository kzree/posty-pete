//! Typed edits waiting for their save delay, kept over a reload of the
//! stored suite.

use std::sync::Arc;

use domain::test_suite::{self, ApiOptions, Check, Extraction, Step, SuiteKind, TestSuite};
use uuid::Uuid;

use super::fields::{same_check_shape, same_extraction_shape};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum TypedEdit {
    Name(String),
    Repeat(u32),
    DelayMs(u32),
    Check {
        step_id: Uuid,
        index: usize,
        check: Check,
    },
    Extraction {
        step_id: Uuid,
        index: usize,
        extraction: Extraction,
    },
}

impl TypedEdit {
    fn same_field(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Name(_), Self::Name(_))
            | (Self::Repeat(_), Self::Repeat(_))
            | (Self::DelayMs(_), Self::DelayMs(_)) => true,
            (
                Self::Check { step_id, index, .. },
                Self::Check {
                    step_id: s,
                    index: i,
                    ..
                },
            )
            | (
                Self::Extraction { step_id, index, .. },
                Self::Extraction {
                    step_id: s,
                    index: i,
                    ..
                },
            ) => step_id == s && index == i,
            _ => false,
        }
    }

    /// `suite` with this edit. A check or extraction edit only applies while
    /// the step still has one of the same kind at its index, so it never
    /// brings back one that was removed or replaced.
    pub(super) fn apply(&self, mut suite: Arc<TestSuite>) -> Arc<TestSuite> {
        let id = suite.id;
        let suites = std::slice::from_mut(&mut suite);
        match self {
            Self::Name(name) => {
                test_suite::rename(suites, id, name.clone());
            }
            Self::Repeat(repeat) => set_option(suites, id, |options| options.repeat = *repeat),
            Self::DelayMs(ms) => set_option(suites, id, |options| options.delay_ms = *ms),
            Self::Check {
                step_id,
                index,
                check,
            } => {
                let fits = step(&suites[0], *step_id)
                    .and_then(|step| step.checks.get(*index))
                    .is_some_and(|stored| same_check_shape(stored, check));
                if fits {
                    test_suite::set_check(suites, id, *step_id, *index, check.clone());
                }
            }
            Self::Extraction {
                step_id,
                index,
                extraction,
            } => {
                let fits = step(&suites[0], *step_id)
                    .and_then(|step| step.extract.get(*index))
                    .is_some_and(|stored| same_extraction_shape(stored, extraction));
                if fits {
                    test_suite::set_extraction(suites, id, *step_id, *index, extraction.clone());
                }
            }
        }
        suite
    }
}

/// The typed edits made since the draft was last emitted, newest value per
/// field.
#[derive(Default, Debug)]
pub(super) struct TypedEdits(Vec<TypedEdit>);

impl TypedEdits {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn insert(&mut self, edit: TypedEdit) {
        self.0.retain(|e| !e.same_field(&edit));
        self.0.push(edit);
    }

    /// `stored` with the typed edits on top; its other fields are kept.
    pub(super) fn apply(&self, stored: Arc<TestSuite>) -> Arc<TestSuite> {
        self.0.iter().fold(stored, |suite, edit| edit.apply(suite))
    }
}

fn set_option(suites: &mut [Arc<TestSuite>], id: Uuid, f: impl FnOnce(&mut ApiOptions)) {
    if let Some(mut options) = suites.first().and_then(|s| api_options(s)).cloned() {
        f(&mut options);
        test_suite::set_options(suites, id, options);
    }
}

pub(super) fn api_options(suite: &TestSuite) -> Option<&ApiOptions> {
    match &suite.kind {
        SuiteKind::Api(api) => Some(&api.options),
        SuiteKind::Load(_) => None,
    }
}

pub(super) fn step(suite: &TestSuite, step_id: Uuid) -> Option<&Step> {
    match &suite.kind {
        SuiteKind::Api(api) => api.steps.iter().find(|s| s.id == step_id),
        SuiteKind::Load(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use domain::test_suite::{ApiSuite, ExtractSource, RequestRef};

    use super::*;

    fn suite() -> (TestSuite, Uuid) {
        let mut step = Step::new(RequestRef {
            collection_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        });
        step.checks = vec![
            Check::StatusEquals { status: 200 },
            Check::HeaderExists { name: "A".into() },
        ];
        step.extract = vec![Extraction::new("token", ExtractSource::Status)];
        let id = step.id;
        let suite = TestSuite::new(
            "Smoke",
            None,
            SuiteKind::Api(ApiSuite {
                steps: vec![step],
                ..ApiSuite::default()
            }),
        );
        (suite, id)
    }

    #[test]
    fn typed_fields_go_over_the_stored_suite() {
        let (stored, step_id) = suite();
        let mut typed = TypedEdits::default();
        typed.insert(TypedEdit::Name("Old".into()));
        typed.insert(TypedEdit::Name("Checkout".into()));
        typed.insert(TypedEdit::Repeat(3));
        typed.insert(TypedEdit::DelayMs(10));
        typed.insert(TypedEdit::DelayMs(250));
        typed.insert(TypedEdit::Check {
            step_id,
            index: 1,
            check: Check::HeaderExists { name: "B".into() },
        });
        typed.insert(TypedEdit::Extraction {
            step_id,
            index: 0,
            extraction: Extraction::new("code", ExtractSource::Status),
        });
        let mut changed = stored.clone();
        changed.collection_id = Some(Uuid::new_v4());
        let SuiteKind::Api(api) = &mut changed.kind else {
            unreachable!()
        };
        api.options.data_file = Some("users.csv".into());

        let merged = typed.apply(Arc::new(changed.clone()));
        let step = step(&merged, step_id).unwrap();
        assert_eq!(merged.name, "Checkout");
        assert_eq!(merged.collection_id, changed.collection_id);
        assert_eq!(
            api_options(&merged),
            Some(&ApiOptions {
                repeat: 3,
                delay_ms: 250,
                data_file: Some("users.csv".into()),
            })
        );
        assert_eq!(
            step.checks,
            [
                Check::StatusEquals { status: 200 },
                Check::HeaderExists { name: "B".into() }
            ]
        );
        assert_eq!(step.extract[0].name, "code");
    }

    #[test]
    fn typed_fields_dont_bring_back_removed_or_replaced_ones() {
        let (stored, step_id) = suite();
        let mut typed = TypedEdits::default();
        typed.insert(TypedEdit::Check {
            step_id,
            index: 0,
            check: Check::StatusEquals { status: 201 },
        });
        typed.insert(TypedEdit::Check {
            step_id,
            index: 1,
            check: Check::HeaderExists { name: "B".into() },
        });
        typed.insert(TypedEdit::Extraction {
            step_id,
            index: 0,
            extraction: Extraction::new("code", ExtractSource::Status),
        });
        let mut reloaded = stored.clone();
        let SuiteKind::Api(api) = &mut reloaded.kind else {
            unreachable!()
        };
        api.steps[0].checks = vec![Check::TimeBelow { ms: 5 }];
        api.steps[0].extract.clear();

        let merged = typed.apply(Arc::new(reloaded.clone()));
        assert_eq!(*merged, reloaded);
    }
}
