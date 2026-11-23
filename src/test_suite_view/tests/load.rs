use domain::test_suite::{
    LoadEndpoint, Thresholds,
    test_support::{load_endpoint, load_test},
};

use super::*;
use crate::test_suite_view::{
    load::{EndpointField, endpoints::endpoint_rows},
    number_field::NumberField,
    row_drag::{Place, drop_index},
};

fn endpoints(suite: &TestSuite) -> &[LoadEndpoint] {
    &suite.load().unwrap().endpoints
}

#[test]
fn endpoint_rows_show_shares_overrides_and_broken_references() {
    let f = fixture();
    let deleted = RequestRef {
        request_id: Uuid::new_v4(),
        ..f.health
    };
    let mut overridden = load_endpoint(f.health, 2);
    overridden.thresholds = Some(Thresholds {
        warning_ms: Some(900),
        danger_ms: None,
    });
    let mut suite = load_test(
        Some(f.collection.id),
        vec![
            load_endpoint(f.get_user, 1),
            overridden,
            load_endpoint(f.ping, 1),
            load_endpoint(deleted, 4),
        ],
    );
    suite.load_mut().unwrap().thresholds.danger_ms = Some(500);
    let rows = endpoint_rows(&suite, &[f.collection.clone(), f.other.clone()]);
    let summary: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.columns.name.to_string(),
                row.columns.method,
                row.columns.location.as_ref().map(|l| l.to_string()),
                row.share,
                (row.overridden, row.out_of_order),
                row.columns.problem,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "Get user".into(),
                Some(HttpMethod::Post),
                Some("API / Users".into()),
                13,
                (false, false),
                None
            ),
            (
                "Health".into(),
                Some(HttpMethod::Get),
                Some("API".into()),
                25,
                (true, true),
                None
            ),
            (
                "Ping".into(),
                Some(HttpMethod::Get),
                Some("Other".into()),
                12,
                (false, false),
                Some(ReferenceProblem::OtherCollection)
            ),
            (
                "Deleted request".into(),
                None,
                None,
                50,
                (false, false),
                Some(ReferenceProblem::Missing)
            ),
        ]
    );
}

#[gpui::test]
fn endpoint_edits_are_emitted_right_away(cx: &mut TestAppContext) {
    let f = fixture();
    let suite = load_test(None, Vec::new());
    let (view, events, cx) = open(&f, &suite, cx);

    view.update_in(cx, |view, window, cx| {
        view.add_endpoint(f.health, window, cx);
        view.add_endpoint(f.get_user, window, cx);
    });
    assert_eq!(events.borrow().len(), 2);
    let added = last_emitted(&events);
    let ids: Vec<_> = endpoints(&added).iter().map(|e| e.id).collect();
    let weight = number(
        &view,
        NumberField::Endpoint(ids[1], EndpointField::Weight),
        cx,
    );
    assert_eq!(text(&weight, cx), "1");

    view.update(cx, |view, cx| {
        view.move_endpoint(ids[1], 0, cx);
        view.set_endpoint_request(ids[0], f.ping, cx);
        view.set_endpoint_request(ids[0], f.ping, cx);
    });
    assert_eq!(events.borrow().len(), 4);
    let requests: Vec<_> = endpoints(&last_emitted(&events))
        .iter()
        .map(|e| (e.id, e.request))
        .collect();
    assert_eq!(requests, [(ids[1], f.get_user), (ids[0], f.ping)]);

    view.update(cx, |view, cx| view.remove_endpoint(ids[1], cx));
    cx.run_until_parked();
    assert_eq!(endpoints(&last_emitted(&events)).len(), 1);
    assert!(
        view.read_with(cx, |view, _| view
            .number_input(NumberField::Endpoint(ids[1], EndpointField::Weight)))
            .is_none()
    );
}

#[gpui::test]
fn dropping_an_endpoint_moves_it_and_saves_at_once(cx: &mut TestAppContext) {
    let f = fixture();
    let all = [
        load_endpoint(f.health, 1),
        load_endpoint(f.get_user, 2),
        load_endpoint(f.ping, 3),
    ];
    let ids = all.each_ref().map(|e| e.id);
    let suite = load_test(Some(f.collection.id), all.into());
    let (view, events, cx) = open(&f, &suite, cx);
    let drop = |from: usize, row: usize, place: Place, cx: &mut VisualTestContext| {
        if let Some(to) = drop_index(from, row, place) {
            view.update(cx, |view, cx| view.move_endpoint(ids[from], to, cx));
        }
    };

    drop(0, 1, Place::Before, cx);
    drop(0, 0, Place::After, cx);
    assert!(events.borrow().is_empty());

    drop(0, 2, Place::After, cx);
    assert_eq!(events.borrow().len(), 1);
    let order = |events: &Events| -> Vec<(Uuid, u32)> {
        endpoints(&last_emitted(events))
            .iter()
            .map(|e| (e.id, e.weight))
            .collect()
    };
    assert_eq!(order(&events), [(ids[1], 2), (ids[2], 3), (ids[0], 1)]);
    let weight = number(
        &view,
        NumberField::Endpoint(ids[0], EndpointField::Weight),
        cx,
    );
    assert_eq!(text(&weight, cx), "1");
}

#[gpui::test]
fn weights_and_thresholds_save_after_typing_pauses(cx: &mut TestAppContext) {
    let f = fixture();
    let endpoint = load_endpoint(f.health, 1);
    let id = endpoint.id;
    let suite = load_test(Some(f.collection.id), vec![endpoint]);
    let (view, events, cx) = open(&f, &suite, cx);
    let weight = number(&view, NumberField::Endpoint(id, EndpointField::Weight), cx);
    let warning = number(
        &view,
        NumberField::Endpoint(id, EndpointField::WarningMs),
        cx,
    );
    let danger = number(
        &view,
        NumberField::Endpoint(id, EndpointField::DangerMs),
        cx,
    );
    assert_eq!(text(&warning, cx), "");

    type_into(&weight, "3", cx);
    type_into(&warning, "200", cx);
    type_into(&danger, "100", cx);
    assert!(events.borrow().is_empty());
    settle(cx);
    let saved = endpoints(&last_emitted(&events))[0].clone();
    assert_eq!(saved.weight, 3);
    assert_eq!(
        saved.thresholds,
        Some(Thresholds {
            warning_ms: Some(200),
            danger_ms: Some(100),
        })
    );
    let rows = view.read_with(cx, |view, _| {
        endpoint_rows(view.draft.as_ref().unwrap(), &view.collections)
    });
    assert!(rows[0].out_of_order);

    type_into(&weight, "0", cx);
    type_into(&danger, "", cx);
    settle(cx);
    let saved = endpoints(&last_emitted(&events))[0].clone();
    assert_eq!(saved.weight, 3);
    assert_eq!(saved.thresholds.unwrap().danger_ms, None);
    view.update_in(cx, |view, window, cx| view.finish_numbers(window, cx));
    assert_eq!(text(&weight, cx), "3");
    assert_eq!(text(&danger, cx), "");

    view.update_in(cx, |view, window, cx| {
        view.clear_endpoint_thresholds(id, window, cx)
    });
    assert_eq!(endpoints(&last_emitted(&events))[0].thresholds, None);
    assert_eq!(text(&warning, cx), "");
}

#[gpui::test]
fn a_reload_while_typing_keeps_the_typed_weight(cx: &mut TestAppContext) {
    let f = fixture();
    let (first, second) = (load_endpoint(f.health, 1), load_endpoint(f.get_user, 1));
    let (kept, removed) = (first.id, second.id);
    let suite = load_test(Some(f.collection.id), vec![first, second]);
    let (view, events, cx) = open(&f, &suite, cx);
    type_into(
        &number(
            &view,
            NumberField::Endpoint(kept, EndpointField::Weight),
            cx,
        ),
        "4",
        cx,
    );
    type_into(
        &number(
            &view,
            NumberField::Endpoint(removed, EndpointField::Weight),
            cx,
        ),
        "6",
        cx,
    );

    let mut stored = suite.clone();
    let load = stored.load_mut().unwrap();
    load.endpoints.retain(|e| e.id == kept);
    load.endpoints[0].thresholds = Some(Thresholds {
        warning_ms: Some(50),
        danger_ms: None,
    });
    let shown = shown(&f, &stored, None);
    view.update_in(cx, |view, window, cx| {
        view.show(stored.id, shown, window, cx)
    });
    settle(cx);
    let last = last_emitted(&events);
    let saved = endpoints(&last);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].weight, 4);
    assert_eq!(saved[0].thresholds.unwrap().warning_ms, Some(50));
    let warning = number(
        &view,
        NumberField::Endpoint(kept, EndpointField::WarningMs),
        cx,
    );
    assert_eq!(text(&warning, cx), "50");
}
