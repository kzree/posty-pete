//! Updating an imported collection from a fresh import of its spec, keeping
//! the user's edits. Requests and folders match by their origin key, and the
//! hash stored with it tells whether the user or the spec changed one since.

mod matching;

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::{
    collection::{
        Collection, CollectionSource, Folder, Item, Origin, SavedRequest, auth_hash, value_hash,
    },
    request::{HttpMethod, KeyValue},
};
use matching::{Entry, Kind, Matched, origin_key};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestChange {
    /// The request's id, or for an added one the id it's added with.
    pub id: Uuid,
    pub name: String,
    pub method: HttpMethod,
    /// Where an updated request moves, like "Moves to “pets”".
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub id: Uuid,
    pub name: String,
    pub method: HttpMethod,
    /// Changed by the user since the import, so kept by default.
    pub edited: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthChange {
    Unchanged,
    /// The user hadn't changed it, so it takes the spec's.
    Updated,
    /// The spec changed it, but so did the user, whose auth stays.
    KeptYours,
}

/// What updating a collection from its spec does, for the preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePlan {
    pub added: Vec<RequestChange>,
    /// Unedited requests that take the spec's new version or move to its tag.
    pub updated: Vec<RequestChange>,
    /// Changed by both; the user's version stays unless chosen otherwise.
    pub conflicts: Vec<RequestChange>,
    /// Operations gone from the spec.
    pub removed: Vec<Removal>,
    /// Edited by the user while the spec didn't change them.
    pub kept: Vec<RequestChange>,
    pub variables_added: Vec<String>,
    /// Import-added variables the user hadn't changed, taking the spec's value.
    pub variables_updated: Vec<String>,
    /// Import-added variables the spec no longer needs. Kept by default.
    pub variables_unused: Vec<String>,
    pub auth: AuthChange,
    /// The spec's version before and after, when it changed.
    pub version: Option<(String, String)>,
    /// The new source's label, when the spec comes from somewhere else now.
    pub source: Option<String>,
}

/// The preview's choices. Start from [`UpdatePlan::default_choices`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// Conflicts that take the spec's version.
    pub use_spec: HashSet<Uuid>,
    /// Removed operations whose requests are deleted. The rest stay as the
    /// user's own requests.
    pub remove: HashSet<Uuid>,
    /// Unused variables that are deleted.
    pub remove_variables: HashSet<String>,
    /// Removed requests that were edited when previewed. One edited since
    /// isn't deleted unless it was edited then too and checked anyway.
    pub edited: HashSet<Uuid>,
}

impl UpdatePlan {
    /// Whether updating changes anything. Requests that keep the user's
    /// edits of an unchanged operation don't count.
    pub fn has_changes(&self) -> bool {
        !(self.added.is_empty()
            && self.updated.is_empty()
            && self.conflicts.is_empty()
            && self.removed.is_empty()
            && self.variables_added.is_empty()
            && self.variables_updated.is_empty()
            && self.variables_unused.is_empty()
            && self.auth == AuthChange::Unchanged
            && self.version.is_none()
            && self.source.is_none())
    }

    /// Unedited removed requests are deleted; everything else keeps the
    /// user's version.
    pub fn default_choices(&self) -> Choices {
        Choices {
            remove: self
                .removed
                .iter()
                .filter(|removal| !removal.edited)
                .map(|removal| removal.id)
                .collect(),
            edited: self
                .removed
                .iter()
                .filter(|removal| removal.edited)
                .map(|removal| removal.id)
                .collect(),
            ..Choices::default()
        }
    }
}

/// Compares `current` with `fresh`, a new import of its spec.
pub fn plan(current: &Collection, fresh: &Collection) -> UpdatePlan {
    let analysis = Analysis::new(current, fresh);
    UpdatePlan {
        added: analysis.added(),
        updated: analysis.updated(fresh),
        conflicts: analysis.with_kind(Kind::Conflict),
        removed: analysis.removals(),
        kept: analysis.with_kind(Kind::Kept),
        variables_added: analysis.variables.added_keys(),
        variables_updated: analysis.variables.updated_keys(),
        variables_unused: analysis.variables.unused.clone(),
        auth: analysis.auth,
        version: analysis.version.clone(),
        source: analysis.source.clone(),
    }
}

/// Applies the update with `choices` and returns the updated collection.
/// Matched requests and folders keep their ids. Planning again with the same
/// `fresh` afterwards finds no changes.
pub fn apply(current: &Collection, fresh: &Collection, choices: &Choices) -> Collection {
    let analysis = Analysis::new(current, fresh);
    let mut updated = current.clone();
    let filled_import_folders = import_folders(&current.items, |folder| !folder.items.is_empty());
    apply_removals(&mut updated, &analysis.removed, choices);
    apply_entries(&mut updated, &analysis.entries, fresh, choices);
    remove_emptied_folders(&mut updated, fresh, &filled_import_folders);
    apply_variables(&mut updated, &analysis.variables, choices);
    if analysis.auth == AuthChange::Updated {
        updated.auth = fresh.auth.clone();
    }
    updated.source = updated_source(current, fresh, &analysis.variables);
    updated
}

fn request_change(saved: &SavedRequest, note: Option<String>) -> RequestChange {
    RequestChange {
        id: saved.id,
        name: saved.name.clone(),
        method: saved.request.method,
        note,
    }
}

fn apply_removals(updated: &mut Collection, removed: &[(&SavedRequest, bool)], choices: &Choices) {
    for (saved, edited) in removed {
        let checked = choices.remove.contains(&saved.id);
        if checked && (!edited || choices.edited.contains(&saved.id)) {
            updated.remove(saved.id);
        } else if let Some(kept) = updated.find_request_mut(saved.id) {
            kept.origin = None;
        }
    }
}

fn apply_entries(
    updated: &mut Collection,
    entries: &[Entry],
    fresh: &Collection,
    choices: &Choices,
) {
    let orders = sibling_orders(fresh);
    for entry in entries {
        match entry {
            Entry::Added { fresh: saved, tag } => {
                let key = ItemKey::Request(origin_key(saved));
                let item = Item::Request((*saved).clone());
                insert(updated, item, &key, *tag, fresh, &orders);
            }
            Entry::Matched(matched) => apply_matched(updated, matched, fresh, choices, &orders),
        }
    }
}

fn apply_matched(
    updated: &mut Collection,
    matched: &Matched,
    fresh: &Collection,
    choices: &Choices,
    orders: &HashMap<Option<&str>, Vec<ItemKey>>,
) {
    let id = matched.current.id;
    let take_spec = match matched.kind {
        Kind::Updated => true,
        Kind::Conflict => choices.use_spec.contains(&id),
        Kind::Unchanged | Kind::Kept | Kind::Converged => false,
    };
    let Some(saved) = updated.find_request_mut(id) else {
        return;
    };
    if take_spec {
        saved.name = matched.fresh.name.clone();
        saved.request = matched.fresh.request.clone();
    }
    saved.origin = matched.fresh.origin.clone();
    if matched.moves
        && let Some(item) = updated.remove(id)
    {
        let key = ItemKey::Request(origin_key(matched.fresh));
        insert(updated, item, &key, matched.fresh_tag, fresh, orders);
    }
}

/// Removes import folders the update emptied, unless the spec still has
/// their tag or the user changed them.
fn remove_emptied_folders(updated: &mut Collection, fresh: &Collection, filled: &[Uuid]) {
    let fresh_tags: HashSet<&str> = fresh_folder_tags(&fresh.items);
    let emptied = import_folders(&updated.items, |folder| {
        folder.items.is_empty()
            && filled.contains(&folder.id)
            && folder.origin.as_ref().is_some_and(|origin| {
                !fresh_tags.contains(origin.key.as_str()) && origin.hash == folder.content_hash()
            })
    });
    for id in emptied {
        updated.remove(id);
    }
}

fn apply_variables(updated: &mut Collection, variables: &VariableChanges, choices: &Choices) {
    for (key, value) in &variables.updated {
        if let Some(row) = updated.variables.iter_mut().find(|row| &row.key == key) {
            row.value = value.clone();
        }
    }
    updated.variables.extend(variables.added.iter().cloned());
    updated.variables.retain(|row| {
        !(choices.remove_variables.contains(&row.key) && variables.unused.contains(&row.key))
    });
}

fn updated_source(
    current: &Collection,
    fresh: &Collection,
    variables: &VariableChanges,
) -> Option<CollectionSource> {
    fresh
        .source
        .clone()
        .or_else(|| current.source.clone())
        .map(|source| CollectionSource {
            variables: variables.owned.clone(),
            auth_hash: auth_hash(&fresh.auth),
            ..source
        })
}

#[derive(Default)]
struct VariableChanges {
    added: Vec<KeyValue>,
    updated: Vec<(String, String)>,
    unused: Vec<String>,
    /// What the import owns afterwards.
    owned: Vec<Origin>,
}

impl VariableChanges {
    fn added_keys(&self) -> Vec<String> {
        self.added.iter().map(|row| row.key.clone()).collect()
    }

    fn updated_keys(&self) -> Vec<String> {
        self.updated.iter().map(|(key, _)| key.clone()).collect()
    }
}

struct Analysis<'a> {
    /// In the spec's order.
    entries: Vec<Entry<'a>>,
    removed: Vec<(&'a SavedRequest, bool)>,
    variables: VariableChanges,
    auth: AuthChange,
    version: Option<(String, String)>,
    source: Option<String>,
}

impl<'a> Analysis<'a> {
    fn new(current: &'a Collection, fresh: &'a Collection) -> Self {
        let placed = matching::imported_requests(current);
        let fresh_requests = matching::spec_requests(fresh);
        Self {
            entries: matching::entries(&placed, &fresh_requests),
            removed: matching::removed(&placed, &fresh_requests),
            variables: variable_changes(current, fresh),
            auth: auth_change(current, fresh),
            version: version_change(current, fresh),
            source: source_change(current, fresh),
        }
    }

    fn matched(&self) -> impl Iterator<Item = &Matched<'a>> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Matched(matched) => Some(matched),
            Entry::Added { .. } => None,
        })
    }

    fn added(&self) -> Vec<RequestChange> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Added { fresh, .. } => Some(request_change(fresh, None)),
                Entry::Matched(_) => None,
            })
            .collect()
    }

    /// Requests that take the spec's version, and unchanged ones that move.
    fn updated(&self, fresh: &Collection) -> Vec<RequestChange> {
        self.matched()
            .filter_map(|matched| {
                let note = matched.moves.then(|| moves_to(matched.fresh_tag, fresh));
                match matched.kind {
                    Kind::Updated => Some(RequestChange {
                        id: matched.current.id,
                        ..request_change(matched.fresh, note)
                    }),
                    Kind::Unchanged if matched.moves => Some(request_change(matched.current, note)),
                    _ => None,
                }
            })
            .collect()
    }

    fn with_kind(&self, kind: Kind) -> Vec<RequestChange> {
        self.matched()
            .filter(|matched| matched.kind == kind)
            .map(|matched| request_change(matched.current, None))
            .collect()
    }

    fn removals(&self) -> Vec<Removal> {
        self.removed
            .iter()
            .map(|(saved, edited)| Removal {
                id: saved.id,
                name: saved.name.clone(),
                method: saved.request.method,
                edited: *edited,
            })
            .collect()
    }
}

fn auth_change(current: &Collection, fresh: &Collection) -> AuthChange {
    let stored = current
        .source
        .as_ref()
        .map(|source| source.auth_hash.as_str());
    let new = auth_hash(&fresh.auth);
    let now = auth_hash(&current.auth);
    if Some(new.as_str()) == stored || now == new {
        AuthChange::Unchanged
    } else if Some(now.as_str()) == stored {
        AuthChange::Updated
    } else {
        AuthChange::KeptYours
    }
}

fn version_change(current: &Collection, fresh: &Collection) -> Option<(String, String)> {
    match (current.source.as_ref(), fresh.source.as_ref()) {
        (Some(old), Some(new)) if old.version != new.version => {
            Some((old.version.clone(), new.version.clone()))
        }
        _ => None,
    }
}

fn source_change(current: &Collection, fresh: &Collection) -> Option<String> {
    match (current.source.as_ref(), fresh.source.as_ref()) {
        (Some(old), Some(new)) if (old.kind, &old.location) != (new.kind, &new.location) => {
            Some(new.location.label())
        }
        (None, Some(new)) => Some(new.location.label()),
        _ => None,
    }
}

fn variable_changes(current: &Collection, fresh: &Collection) -> VariableChanges {
    let old_owned: HashMap<&str, &str> = current
        .source
        .iter()
        .flat_map(|source| &source.variables)
        .map(|origin| (origin.key.as_str(), origin.hash.as_str()))
        .collect();
    let spec_needs: HashSet<&str> = fresh
        .source
        .iter()
        .flat_map(|source| &source.variables)
        .map(|origin| origin.key.as_str())
        .collect();
    let mut changes = VariableChanges::default();
    let mut handled = HashSet::new();
    for row in &fresh.variables {
        if !spec_needs.contains(row.key.as_str()) || !handled.insert(row.key.as_str()) {
            continue;
        }
        let owned = Origin {
            key: row.key.clone(),
            hash: value_hash(&row.value),
            untagged: false,
        };
        match current.variables.iter().find(|have| have.key == row.key) {
            None => {
                changes.added.push(row.clone());
                changes.owned.push(owned);
            }
            Some(have) => {
                let Some(&stored) = old_owned.get(row.key.as_str()) else {
                    continue;
                };
                if value_hash(&have.value) == stored && have.value != row.value {
                    changes.updated.push((row.key.clone(), row.value.clone()));
                }
                changes.owned.push(owned);
            }
        }
    }
    let mut unused_seen = HashSet::new();
    changes.unused = current
        .source
        .iter()
        .flat_map(|source| &source.variables)
        .map(|origin| origin.key.as_str())
        .filter(|key| !spec_needs.contains(key) && unused_seen.insert(*key))
        .filter(|key| current.variables.iter().any(|row| row.key == *key))
        .map(str::to_owned)
        .collect();
    changes
}

fn fresh_folder_tags(items: &[Item]) -> HashSet<&str> {
    let mut tags = HashSet::new();
    for item in items {
        if let Item::Folder(folder) = item {
            if let Some(origin) = &folder.origin {
                tags.insert(origin.key.as_str());
            }
            tags.extend(fresh_folder_tags(&folder.items));
        }
    }
    tags
}

fn import_folders(items: &[Item], keep: impl Fn(&Folder) -> bool) -> Vec<Uuid> {
    fn walk(items: &[Item], keep: &dyn Fn(&Folder) -> bool, out: &mut Vec<Uuid>) {
        for item in items {
            if let Item::Folder(folder) = item {
                if folder.origin.is_some() && keep(folder) {
                    out.push(folder.id);
                }
                walk(&folder.items, keep, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(items, &keep, &mut out);
    out
}

fn moves_to(tag: Option<&str>, fresh: &Collection) -> String {
    let name = tag.map(|tag| {
        find_import_folder(&fresh.items, tag)
            .map_or(tag, |folder| folder.name.as_str())
            .to_owned()
    });
    match name {
        Some(name) => format!("Moves to “{name}”"),
        None => "Moves to the top level".to_owned(),
    }
}

/// An imported request or folder, by what it came from in the spec.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ItemKey<'a> {
    Request(&'a str),
    Folder(&'a str),
}

fn item_key(item: &Item) -> Option<ItemKey<'_>> {
    match item {
        Item::Request(saved) => saved
            .origin
            .as_ref()
            .map(|origin| ItemKey::Request(&origin.key)),
        Item::Folder(folder) => folder
            .origin
            .as_ref()
            .map(|origin| ItemKey::Folder(&origin.key)),
    }
}

/// The order of each container's imported items in the spec: the top level
/// under `None`, a tag folder under its tag.
fn sibling_orders(fresh: &Collection) -> HashMap<Option<&str>, Vec<ItemKey<'_>>> {
    fn walk<'a>(
        items: &'a [Item],
        container: Option<&'a str>,
        orders: &mut HashMap<Option<&'a str>, Vec<ItemKey<'a>>>,
    ) {
        orders.insert(container, items.iter().filter_map(item_key).collect());
        for item in items {
            if let Item::Folder(folder) = item {
                let inner = folder.origin.as_ref().map(|origin| origin.key.as_str());
                walk(&folder.items, inner.or(container), orders);
            }
        }
    }
    let mut orders = HashMap::new();
    walk(&fresh.items, None, &mut orders);
    orders
}

fn find_import_folder<'a>(items: &'a [Item], tag: &str) -> Option<&'a Folder> {
    items.iter().find_map(|item| match item {
        Item::Folder(folder)
            if folder
                .origin
                .as_ref()
                .is_some_and(|origin| origin.key == tag) =>
        {
            Some(folder)
        }
        Item::Folder(folder) => find_import_folder(&folder.items, tag),
        Item::Request(_) => None,
    })
}

/// Puts `item` in its tag's folder, creating the folder if there's none,
/// next to its neighbours in the spec.
fn insert(
    collection: &mut Collection,
    item: Item,
    key: &ItemKey,
    tag: Option<&str>,
    fresh: &Collection,
    orders: &HashMap<Option<&str>, Vec<ItemKey>>,
) {
    let order = |container| sibling_order(orders, container);
    let Some(tag) = tag else {
        insert_ordered(&mut collection.items, item, key, order(None));
        return;
    };
    let folder_id = match find_import_folder(&collection.items, tag) {
        Some(folder) => folder.id,
        None => {
            let Some(template) = find_import_folder(&fresh.items, tag) else {
                insert_ordered(&mut collection.items, item, key, order(None));
                return;
            };
            let folder = Folder {
                id: template.id,
                name: template.name.clone(),
                items: Vec::new(),
                origin: template.origin.clone(),
            };
            let id = folder.id;
            let folder_key = ItemKey::Folder(tag);
            insert_ordered(
                &mut collection.items,
                Item::Folder(folder),
                &folder_key,
                order(None),
            );
            id
        }
    };
    match collection.find_folder_mut(folder_id) {
        Some(folder) => insert_ordered(&mut folder.items, item, key, order(Some(tag))),
        None => collection.items.push(item),
    }
}

fn sibling_order<'o>(
    orders: &'o HashMap<Option<&'o str>, Vec<ItemKey<'o>>>,
    container: Option<&'o str>,
) -> &'o [ItemKey<'o>] {
    orders.get(&container).map_or(&[], Vec::as_slice)
}

/// Inserts after the nearest earlier spec sibling present, else before the
/// nearest later one, else at the end.
fn insert_ordered(items: &mut Vec<Item>, item: Item, key: &ItemKey, order: &[ItemKey]) {
    let index_of = |wanted: &ItemKey| {
        items
            .iter()
            .position(|item| item_key(item) == Some(*wanted))
    };
    let position = order
        .iter()
        .position(|sibling| sibling == key)
        .and_then(|at| {
            order[..at]
                .iter()
                .rev()
                .find_map(|earlier| index_of(earlier).map(|index| index + 1))
                .or_else(|| order[at + 1..].iter().find_map(index_of))
        })
        .unwrap_or(items.len());
    items.insert(position, item);
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
