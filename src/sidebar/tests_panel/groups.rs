use std::{collections::HashSet, sync::Arc};

use domain::{
    collection::Collection,
    test_suite::{SuiteType, TestSuite},
};
use gpui::SharedString;
use uuid::Uuid;

pub(super) const STANDALONE: &str = "Standalone";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum GroupId {
    Collection(Uuid),
    Standalone,
}

impl GroupId {
    /// The collection new suites in this group belong to.
    pub(super) fn collection_id(self) -> Option<Uuid> {
        match self {
            Self::Collection(id) => Some(id),
            Self::Standalone => None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Group<'a> {
    pub(super) id: GroupId,
    pub(super) name: &'a str,
    pub(super) suites: Vec<&'a TestSuite>,
}

/// Suites under their collection, in `collections` order, then standalone
/// ones. Collections without suites are left out, and suites of a collection
/// that isn't in `collections` count as standalone. Suites keep their order.
pub(super) fn group<'a>(
    suites: &'a [Arc<TestSuite>],
    collections: &'a [Arc<Collection>],
) -> Vec<Group<'a>> {
    let in_collection = |suite: &TestSuite, id: Uuid| suite.collection_id == Some(id);
    let mut groups: Vec<Group> = collections
        .iter()
        .map(|collection| Group {
            id: GroupId::Collection(collection.id),
            name: &collection.name,
            suites: suites
                .iter()
                .map(|suite| &**suite)
                .filter(|suite| in_collection(suite, collection.id))
                .collect(),
        })
        .filter(|group| !group.suites.is_empty())
        .collect();
    let standalone: Vec<&TestSuite> = suites
        .iter()
        .map(|suite| &**suite)
        .filter(|suite| {
            !collections
                .iter()
                .any(|collection| in_collection(suite, collection.id))
        })
        .collect();
    if !standalone.is_empty() {
        groups.push(Group {
            id: GroupId::Standalone,
            name: STANDALONE,
            suites: standalone,
        });
    }
    groups
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Row {
    Group {
        id: GroupId,
        name: SharedString,
        count: usize,
        expanded: bool,
    },
    Suite {
        id: Uuid,
        name: SharedString,
        suite_type: SuiteType,
        group: GroupId,
    },
}

/// What a row shows, to find it again after the rows change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowKey {
    Group(GroupId),
    Suite(Uuid),
}

impl Row {
    pub(super) fn key(&self) -> RowKey {
        match self {
            Self::Group { id, .. } => RowKey::Group(*id),
            Self::Suite { id, .. } => RowKey::Suite(*id),
        }
    }
}

/// A row per group, followed by its suites unless it's collapsed.
pub(super) fn rows(groups: &[Group], collapsed: &HashSet<GroupId>) -> Vec<Row> {
    let mut rows = Vec::new();
    for group in groups {
        let expanded = !collapsed.contains(&group.id);
        rows.push(Row::Group {
            id: group.id,
            name: group.name.to_string().into(),
            count: group.suites.len(),
            expanded,
        });
        if expanded {
            rows.extend(group.suites.iter().map(|suite| Row::Suite {
                id: suite.id,
                name: suite.name.clone().into(),
                suite_type: suite.suite_type(),
                group: group.id,
            }));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use domain::test_suite::SuiteKind;

    use super::*;

    fn suite(name: &str, collection_id: Option<Uuid>, suite_type: SuiteType) -> Arc<TestSuite> {
        Arc::new(TestSuite::new(
            name,
            collection_id,
            SuiteKind::new(suite_type),
        ))
    }

    /// Each group as "<name>: <suite>, <suite>".
    fn outline(groups: &[Group]) -> Vec<String> {
        groups
            .iter()
            .map(|group| {
                let names: Vec<&str> = group.suites.iter().map(|s| s.name.as_str()).collect();
                format!("{}: {}", group.name, names.join(", "))
            })
            .collect()
    }

    fn fixture() -> (Vec<Arc<TestSuite>>, Vec<Arc<Collection>>) {
        let (pets, empty, store) = (
            Collection::new("Pets"),
            Collection::new("Empty"),
            Collection::new("Store"),
        );
        let suites = vec![
            suite("Auth", Some(store.id), SuiteType::Api),
            suite("Checkout", None, SuiteType::Load),
            suite("Orphan", Some(Uuid::new_v4()), SuiteType::Api),
            suite("Smoke", Some(pets.id), SuiteType::Api),
            suite("Spike", Some(store.id), SuiteType::Load),
        ];
        let collections = [pets, empty, store].map(Arc::new).to_vec();
        (suites, collections)
    }

    #[test]
    fn groups_by_collection_then_standalone() {
        let (suites, collections) = fixture();
        assert_eq!(
            outline(&group(&suites, &collections)),
            [
                "Pets: Smoke",
                "Store: Auth, Spike",
                "Standalone: Checkout, Orphan"
            ]
        );
    }

    #[test]
    fn standalone_is_left_out_when_empty() {
        let (suites, collections) = fixture();
        let in_collections: Vec<_> = suites
            .into_iter()
            .filter(|suite| suite.name != "Checkout" && suite.name != "Orphan")
            .collect();
        assert_eq!(
            outline(&group(&in_collections, &collections)),
            ["Pets: Smoke", "Store: Auth, Spike"]
        );
        assert_eq!(group(&[], &collections), []);
    }

    #[test]
    fn collapsed_groups_hide_their_suites() {
        let (suites, collections) = fixture();
        let groups = group(&suites, &collections);
        let store = collections[2].id;
        let collapsed = HashSet::from([GroupId::Collection(store)]);
        let rows = rows(&groups, &collapsed);
        let labels: Vec<String> = rows
            .iter()
            .map(|row| match row {
                Row::Group {
                    name,
                    count,
                    expanded,
                    ..
                } => format!("{name} ({count}){}", if *expanded { "" } else { " +" }),
                Row::Suite {
                    name, suite_type, ..
                } => format!("  {name} {suite_type:?}"),
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Pets (1)",
                "  Smoke Api",
                "Store (2) +",
                "Standalone (2)",
                "  Checkout Load",
                "  Orphan Api"
            ]
        );
        assert_eq!(rows[1].key(), RowKey::Suite(suites[3].id));
        assert_eq!(rows[2].key(), RowKey::Group(GroupId::Collection(store)));
    }
}
