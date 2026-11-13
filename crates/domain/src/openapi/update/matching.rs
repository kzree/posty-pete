//! Matching the current collection's imported requests with the spec's, by
//! origin key, and classifying what changed on each side.

use std::collections::{HashMap, HashSet};

use crate::collection::{Collection, Item, SavedRequest};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Neither side changed it.
    Unchanged,
    /// Only the spec changed it.
    Updated,
    /// Only the user changed it.
    Kept,
    Conflict,
    /// Both changed it the same way.
    Converged,
}

pub(super) struct Matched<'a> {
    pub(super) current: &'a SavedRequest,
    pub(super) fresh: &'a SavedRequest,
    pub(super) fresh_tag: Option<&'a str>,
    pub(super) kind: Kind,
    /// Unedited, in an import-created place, and the spec gives it another tag.
    pub(super) moves: bool,
}

pub(super) enum Entry<'a> {
    Matched(Matched<'a>),
    Added {
        fresh: &'a SavedRequest,
        tag: Option<&'a str>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Placement<'a> {
    Root,
    ImportFolder(&'a str),
    UserFolder,
}

pub(super) type Placed<'a> = (&'a SavedRequest, Placement<'a>);
pub(super) type Tagged<'a> = (&'a SavedRequest, Option<&'a str>);

pub(super) fn imported_requests(current: &Collection) -> Vec<Placed<'_>> {
    let mut placed = Vec::new();
    collect_current(&current.items, Placement::Root, &mut placed);
    placed
}

pub(super) fn spec_requests(fresh: &Collection) -> Vec<Tagged<'_>> {
    let mut requests = Vec::new();
    collect_fresh(&fresh.items, None, &mut requests);
    requests
}

/// One entry per spec request, in the spec's order. A key the current
/// collection has more than once matches its first request.
pub(super) fn entries<'a>(placed: &[Placed<'a>], fresh_requests: &[Tagged<'a>]) -> Vec<Entry<'a>> {
    let mut by_key: HashMap<&str, Placed<'a>> = HashMap::new();
    for &(saved, placement) in placed {
        by_key
            .entry(origin_key(saved))
            .or_insert((saved, placement));
    }
    fresh_requests
        .iter()
        .map(|&(fresh, fresh_tag)| match by_key.get(origin_key(fresh)) {
            Some(&(current, placement)) => {
                Entry::Matched(matched(current, placement, fresh, fresh_tag))
            }
            None => Entry::Added {
                fresh,
                tag: fresh_tag,
            },
        })
        .collect()
}

fn matched<'a>(
    current: &'a SavedRequest,
    placement: Placement<'a>,
    fresh: &'a SavedRequest,
    fresh_tag: Option<&'a str>,
) -> Matched<'a> {
    let stored = stored_hash(current);
    let now = current.content_hash();
    let spec = stored_hash(fresh);
    let edited = now != stored;
    let kind = match (edited, spec != stored) {
        (false, false) => Kind::Unchanged,
        (false, true) => Kind::Updated,
        (true, false) => Kind::Kept,
        (true, true) if now == spec => Kind::Converged,
        (true, true) => Kind::Conflict,
    };
    let moves = !edited && current_tag(current, placement).is_some_and(|tag| tag != fresh_tag);
    Matched {
        current,
        fresh,
        fresh_tag,
        kind,
        moves,
    }
}

/// The tag of the import-created place a request sits in, or `None` when it
/// sits somewhere the user chose.
fn current_tag<'a>(saved: &SavedRequest, placement: Placement<'a>) -> Option<Option<&'a str>> {
    let untagged = saved.origin.as_ref().is_some_and(|origin| origin.untagged);
    match placement {
        Placement::Root if untagged => Some(None),
        Placement::Root => None,
        Placement::ImportFolder(tag) => Some(Some(tag)),
        Placement::UserFolder => None,
    }
}

/// Imported requests whose operation is gone from the spec, each with
/// whether the user edited it.
pub(super) fn removed<'a>(
    placed: &[Placed<'a>],
    fresh_requests: &[Tagged<'a>],
) -> Vec<(&'a SavedRequest, bool)> {
    let fresh_keys: HashSet<&str> = fresh_requests
        .iter()
        .map(|(saved, _)| origin_key(saved))
        .collect();
    let mut seen = HashSet::new();
    placed
        .iter()
        .map(|(saved, _)| *saved)
        .filter(|saved| seen.insert(origin_key(saved)))
        .filter(|saved| !fresh_keys.contains(origin_key(saved)))
        .map(|saved| (saved, saved.content_hash() != stored_hash(saved)))
        .collect()
}

pub(super) fn origin_key(saved: &SavedRequest) -> &str {
    saved
        .origin
        .as_ref()
        .map_or("", |origin| origin.key.as_str())
}

fn stored_hash(saved: &SavedRequest) -> &str {
    saved
        .origin
        .as_ref()
        .map_or("", |origin| origin.hash.as_str())
}

/// The imported requests, each with where it sits.
fn collect_current<'a>(items: &'a [Item], placement: Placement<'a>, out: &mut Vec<Placed<'a>>) {
    for item in items {
        match item {
            Item::Request(saved) if saved.origin.is_some() => out.push((saved, placement)),
            Item::Request(_) => {}
            Item::Folder(folder) => {
                let inner = match &folder.origin {
                    Some(origin) => Placement::ImportFolder(&origin.key),
                    None => Placement::UserFolder,
                };
                collect_current(&folder.items, inner, out);
            }
        }
    }
}

/// The spec's requests, each with its tag.
fn collect_fresh<'a>(items: &'a [Item], tag: Option<&'a str>, out: &mut Vec<Tagged<'a>>) {
    for item in items {
        match item {
            Item::Request(saved) if saved.origin.is_some() => out.push((saved, tag)),
            Item::Request(_) => {}
            Item::Folder(folder) => {
                let inner = folder.origin.as_ref().map(|origin| origin.key.as_str());
                collect_fresh(&folder.items, inner.or(tag), out);
            }
        }
    }
}
