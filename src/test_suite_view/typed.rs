//! Typed edits waiting for their save delay, kept over a reload of the
//! stored suite.

use std::sync::Arc;

use domain::test_suite::{self, Check, Extraction, TestSuite};
use uuid::Uuid;

use super::{
    api::fields::{same_check_shape, same_extraction_shape},
    number_field::NumberField,
};

/// The field a typed edit is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FieldKey {
    Name,
    Number(NumberField),
    /// An item of step `owner`'s list, by its place there.
    Item {
        list: ItemList,
        owner: Uuid,
        index: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ItemList {
    Checks,
    Extractions,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum TypedEdit {
    Name(String),
    Number(NumberField, Option<u32>),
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
    pub(super) fn key(&self) -> FieldKey {
        match self {
            Self::Name(_) => FieldKey::Name,
            Self::Number(field, _) => FieldKey::Number(*field),
            Self::Check { step_id, index, .. } => FieldKey::Item {
                list: ItemList::Checks,
                owner: *step_id,
                index: *index,
            },
            Self::Extraction { step_id, index, .. } => FieldKey::Item {
                list: ItemList::Extractions,
                owner: *step_id,
                index: *index,
            },
        }
    }

    /// `suite` with this edit. A check or extraction edit only applies while
    /// the step still has one of the same kind at its index, so it never
    /// brings back one that was removed or replaced.
    pub(super) fn apply(&self, mut suite: Arc<TestSuite>) -> Arc<TestSuite> {
        match self {
            Self::Name(name) => {
                let id = suite.id;
                test_suite::rename(std::slice::from_mut(&mut suite), id, name.clone());
            }
            Self::Number(field, value) => {
                field.set(&mut suite, *value);
            }
            Self::Check {
                step_id,
                index,
                check,
            } => {
                let fits = suite
                    .api()
                    .and_then(|api| api.step(*step_id))
                    .and_then(|step| step.checks.get(*index))
                    .is_some_and(|stored| same_check_shape(stored, check));
                if fits {
                    test_suite::set_check(&mut suite, *step_id, *index, check.clone());
                }
            }
            Self::Extraction {
                step_id,
                index,
                extraction,
            } => {
                let fits = suite
                    .api()
                    .and_then(|api| api.step(*step_id))
                    .and_then(|step| step.extract.get(*index))
                    .is_some_and(|stored| same_extraction_shape(stored, extraction));
                if fits {
                    test_suite::set_extraction(&mut suite, *step_id, *index, extraction.clone());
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
        let key = edit.key();
        self.0.retain(|e| e.key() != key);
        self.0.push(edit);
    }

    pub(super) fn is_pending(&self, key: FieldKey) -> bool {
        self.0.iter().any(|edit| edit.key() == key)
    }

    /// `stored` with the typed edits on top; its other fields are kept.
    pub(super) fn apply(&self, stored: Arc<TestSuite>) -> Arc<TestSuite> {
        self.0.iter().fold(stored, |suite, edit| edit.apply(suite))
    }

    /// Whether the input of `key`, whose text stands for `shown`, gets the
    /// draft's `value` back. It keeps an unsaved edit (a typed value waiting
    /// for its save, or text that isn't a value yet) unless `restore`.
    pub(super) fn replaces_input<T: PartialEq>(
        &self,
        key: FieldKey,
        shown: Option<T>,
        value: &T,
        restore: bool,
    ) -> bool {
        match shown {
            Some(shown) if shown == *value => false,
            Some(_) => restore || !self.is_pending(key),
            None => restore,
        }
    }
}

#[cfg(test)]
mod tests {
    use domain::test_suite::{
        ApiOptions, ExtractSource,
        test_support::{api_suite, step},
    };

    use super::*;
    use crate::test_suite_view::api::options::ApiField;

    fn suite() -> (TestSuite, Uuid) {
        let mut step = step();
        step.checks = vec![
            Check::StatusEquals { status: 200 },
            Check::HeaderExists { name: "A".into() },
        ];
        step.extract = vec![Extraction::new("token", ExtractSource::Status)];
        let id = step.id;
        (api_suite(None, vec![step]), id)
    }

    #[test]
    fn typed_fields_go_over_the_stored_suite() {
        let (stored, step_id) = suite();
        let mut typed = TypedEdits::default();
        typed.insert(TypedEdit::Name("Old".into()));
        typed.insert(TypedEdit::Name("Checkout".into()));
        typed.insert(TypedEdit::Number(
            NumberField::Api(ApiField::Repeat),
            Some(3),
        ));
        typed.insert(TypedEdit::Number(
            NumberField::Api(ApiField::DelayMs),
            Some(10),
        ));
        typed.insert(TypedEdit::Number(
            NumberField::Api(ApiField::DelayMs),
            Some(250),
        ));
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
        let api = changed.api_mut().unwrap();
        api.options.data_file = Some("users.csv".into());

        let merged = typed.apply(Arc::new(changed.clone()));
        let step = merged.api().unwrap().step(step_id).unwrap();
        assert_eq!(merged.name, "Checkout");
        assert_eq!(merged.collection_id, changed.collection_id);
        assert_eq!(
            merged.api().map(|api| &api.options),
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
        let api = reloaded.api_mut().unwrap();
        api.steps[0].checks = vec![Check::TimeBelow { ms: 5 }];
        api.steps[0].extract.clear();

        let merged = typed.apply(Arc::new(reloaded.clone()));
        assert_eq!(*merged, reloaded);
    }

    #[test]
    fn edits_merge_by_field_key_newest_last() {
        let (step_a, step_b) = (Uuid::new_v4(), Uuid::new_v4());
        let check = |step_id, index, status| TypedEdit::Check {
            step_id,
            index,
            check: Check::StatusEquals { status },
        };
        let mut typed = TypedEdits::default();
        typed.insert(TypedEdit::Number(
            NumberField::Api(ApiField::Repeat),
            Some(2),
        ));
        typed.insert(check(step_a, 0, 201));
        typed.insert(check(step_a, 1, 202));
        typed.insert(check(step_b, 0, 203));
        typed.insert(TypedEdit::Extraction {
            step_id: step_a,
            index: 0,
            extraction: Extraction::default(),
        });
        typed.insert(TypedEdit::Number(
            NumberField::Api(ApiField::DelayMs),
            Some(5),
        ));
        typed.insert(check(step_a, 0, 204));
        typed.insert(TypedEdit::Number(
            NumberField::Api(ApiField::Repeat),
            Some(3),
        ));

        assert_eq!(
            typed.0,
            [
                check(step_a, 1, 202),
                check(step_b, 0, 203),
                TypedEdit::Extraction {
                    step_id: step_a,
                    index: 0,
                    extraction: Extraction::default(),
                },
                TypedEdit::Number(NumberField::Api(ApiField::DelayMs), Some(5)),
                check(step_a, 0, 204),
                TypedEdit::Number(NumberField::Api(ApiField::Repeat), Some(3)),
            ]
        );
        assert!(typed.is_pending(FieldKey::Number(NumberField::Api(ApiField::Repeat))));
        assert!(!typed.is_pending(FieldKey::Name));
        assert!(!typed.is_pending(FieldKey::Item {
            list: ItemList::Extractions,
            owner: step_b,
            index: 0,
        }));
    }

    #[test]
    fn inputs_keep_unsaved_edits_unless_restored() {
        let mut typed = TypedEdits::default();
        typed.insert(TypedEdit::Number(
            NumberField::Api(ApiField::Repeat),
            Some(3),
        ));
        let (repeat, delay) = (
            FieldKey::Number(NumberField::Api(ApiField::Repeat)),
            FieldKey::Number(NumberField::Api(ApiField::DelayMs)),
        );

        assert!(!typed.replaces_input(delay, Some(5), &5, true));
        assert!(typed.replaces_input(delay, Some(5), &7, false));
        assert!(!typed.replaces_input(repeat, Some(4), &3, false));
        assert!(typed.replaces_input(repeat, Some(4), &3, true));
        assert!(!typed.replaces_input(delay, None, &7, false));
        assert!(typed.replaces_input(delay, None, &7, true));
    }
}
