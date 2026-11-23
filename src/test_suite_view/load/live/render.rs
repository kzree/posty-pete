use domain::test_suite::{LoadProgress, LoadRow, ThresholdLevel};
use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, Role, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Sizable, h_flex, scroll::ScrollableElement as _, spinner::Spinner,
    tag::Tag, v_flex,
};

use super::{
    LatencyCell, LoadPhase, RowCells, level_color, notes, rate_summary, requests_text, time_text,
};
use crate::{
    test_suite_view::{TestSuiteView, run::summary_bar},
    ui::method_label::method_label,
};

const COUNT_WIDTH: Pixels = px(72.);
const LATENCY_WIDTH: Pixels = px(84.);
const NAME_MIN_WIDTH: Pixels = px(200.);
const COLUMN_GAP: Pixels = px(8.);
/// Rows beyond this height scroll.
const ROWS_MAX_HEIGHT: Pixels = px(240.);

const COLUMNS: [(&str, Pixels); 9] = [
    ("Requests", COUNT_WIDTH),
    ("Req/s", COUNT_WIDTH),
    ("Average", LATENCY_WIDTH),
    ("p95", LATENCY_WIDTH),
    ("p99", LATENCY_WIDTH),
    ("Max", LATENCY_WIDTH),
    ("Timeouts", COUNT_WIDTH),
    ("Conn. errors", px(88.)),
    ("Non-2xx", COUNT_WIDTH),
];

impl TestSuiteView {
    /// The shown load test's current or last run, above its options.
    pub(in crate::test_suite_view) fn render_load_run(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let run = self.load_run()?;
        let phase = LoadPhase::of(run, self.stopping);
        Some(render_progress(run, phase, &self.load_results_scroll(), cx))
    }
}

/// A load run's status, notes and table; a past run shows the same once
/// ended.
pub(in crate::test_suite_view) fn render_progress(
    run: &LoadProgress,
    phase: LoadPhase,
    scroll: &ScrollHandle,
    cx: &App,
) -> AnyElement {
    let status = summary_bar(
        phase_icon(phase, cx),
        phase.label().into(),
        None,
        Some(time_text(run)),
        cx,
    )
    .child(rate_summary(run))
    .child(
        div()
            .text_color(cx.theme().muted_foreground)
            .child(requests_text(run)),
    );
    v_flex()
        .id("load-test-live")
        .role(Role::Group)
        .aria_label("Load test run")
        .flex_none()
        .pb_2()
        .child(status)
        .child(render_notes(run, cx))
        .child(render_table(run, scroll, cx))
        .into_any_element()
}

fn phase_icon(phase: LoadPhase, cx: &App) -> AnyElement {
    let theme = cx.theme();
    match phase {
        LoadPhase::Running | LoadPhase::Stopping => Spinner::new()
            .xsmall()
            .color(theme.muted_foreground)
            .into_any_element(),
        LoadPhase::Finished => Icon::new(IconName::CircleCheck)
            .xsmall()
            .text_color(theme.success)
            .into_any_element(),
        LoadPhase::Stopped => Icon::new(IconName::Ban)
            .xsmall()
            .text_color(theme.muted_foreground)
            .into_any_element(),
    }
}

fn render_notes(run: &LoadProgress, cx: &App) -> impl IntoElement {
    let warning = cx.theme().warning;
    v_flex()
        .mx_4()
        .gap_1()
        .children(notes(run).into_iter().map(move |text| {
            h_flex()
                .gap_1p5()
                .text_xs()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .xsmall()
                        .text_color(warning),
                )
                .child(text)
        }))
}

/// The Endpoint column stays put while the number columns scroll sideways
/// together: each row's numbers scroll on the one shared handle.
fn render_table(run: &LoadProgress, scroll: &ScrollHandle, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let running = run.is_running();
    let rows = run.rows();
    let any_thresholds = rows
        .iter()
        .any(|row| row.thresholds.warning_ms.is_some() || row.thresholds.danger_ms.is_some());
    let header = table_row()
        .bg(theme.muted)
        .text_color(theme.muted_foreground)
        .font_weight(FontWeight::MEDIUM)
        .child(name_cell().child("Endpoint"))
        .child(
            number_strip("load-results-header", scroll).children(
                COLUMNS
                    .iter()
                    .map(|(label, width)| number_cell(*width).child(*label)),
            ),
        );
    let (total, endpoints) = rows.split_last().expect("rows end with the total");
    let endpoint_rows = endpoints.iter().enumerate().map(|(ix, row)| {
        render_row(row, ("load-results-row", ix).into(), running, scroll, cx)
            .border_t_1()
            .border_color(theme.border.opacity(0.5))
            .into_any_element()
    });
    let total_row = render_row(total, "load-results-total".into(), running, scroll, cx)
        .relative()
        .font_weight(FontWeight::SEMIBOLD)
        .border_t_1()
        .border_color(theme.border)
        .child(scrollbar_overlay(scroll));
    v_flex()
        .mx_4()
        .mt_1()
        .gap_1()
        .child(
            v_flex()
                .id("load-test-results")
                .role(Role::Table)
                .aria_label("Load test results")
                .border_1()
                .border_color(theme.border)
                .rounded(theme.radius)
                .text_xs()
                .child(header)
                .child(
                    div()
                        .max_h(ROWS_MAX_HEIGHT)
                        .overflow_y_scrollbar()
                        .child(v_flex().children(endpoint_rows)),
                )
                .child(total_row),
        )
        .when(any_thresholds, |this| this.child(legend(cx)))
}

fn render_row(row: &LoadRow, id: ElementId, running: bool, scroll: &ScrollHandle, cx: &App) -> Div {
    let cells = RowCells::new(row, running);
    let name: AnyElement = match row.endpoint {
        Some(endpoint) => h_flex()
            .gap_1()
            .min_w_0()
            .child(method_label(endpoint.method, cx))
            .child(div().min_w_0().truncate().child(endpoint.name.clone()))
            .when(cells.timing_out, |this| {
                this.child(Tag::danger().xsmall().flex_none().child("Timing out"))
            })
            .into_any_element(),
        None => div().child("Total").into_any_element(),
    };
    let count = |text: String, width: Pixels| number_cell(width).child(text);
    let RowCells {
        requests,
        rate,
        latencies,
        timeouts,
        connection_errors,
        non_success,
        ..
    } = cells;
    table_row().child(name_cell().child(name)).child(
        number_strip(id, scroll)
            .child(count(requests, COLUMNS[0].1))
            .child(count(rate, COLUMNS[1].1))
            .children(latencies.map(|cell| latency_cell(cell, cx)))
            .child(count(timeouts, COLUMNS[6].1))
            .child(count(connection_errors, COLUMNS[7].1))
            .child(count(non_success, COLUMNS[8].1)),
    )
}

fn table_row() -> Div {
    h_flex().px_2().py_1().gap(COLUMN_GAP)
}

/// Takes the space the number columns leave, down to its minimum width.
fn name_cell() -> Div {
    div().flex_1().min_w(NAME_MIN_WIDTH).overflow_hidden()
}

/// As wide as the number columns, and narrower when they don't fit.
fn numbers_area() -> Div {
    let widths = COLUMNS.iter().fold(px(0.), |sum, (_, width)| sum + *width);
    let gaps = COLUMN_GAP * (COLUMNS.len() - 1) as f32;
    div().flex_basis(widths + gaps).min_w_0()
}

fn number_strip(id: impl Into<ElementId>, scroll: &ScrollHandle) -> Stateful<Div> {
    numbers_area()
        .flex()
        .items_center()
        .gap(COLUMN_GAP)
        .id(id)
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(scroll)
}

/// Laid out like a row so the scrollbar spans just the number columns, and
/// outside the strips so it doesn't scroll with them.
fn scrollbar_overlay(scroll: &ScrollHandle) -> Div {
    table_row()
        .absolute()
        .inset_0()
        .child(name_cell())
        .child(numbers_area().h_full().horizontal_scrollbar(scroll))
}

fn number_cell(width: Pixels) -> Div {
    h_flex().w(width).flex_none().justify_end()
}

/// A rated latency shows an icon as well as its colour.
fn latency_cell(cell: LatencyCell, cx: &App) -> Div {
    let color = level_color(cell.level, cx);
    number_cell(LATENCY_WIDTH)
        .gap_1()
        .when_some(cell.level.zip(color), |this, (level, color)| {
            this.text_color(color)
                .child(Icon::new(level_icon(level)).xsmall().text_color(color))
        })
        .child(cell.text)
}

fn level_icon(level: ThresholdLevel) -> IconName {
    match level {
        ThresholdLevel::Warning => IconName::TriangleAlert,
        ThresholdLevel::Danger => IconName::CircleAlert,
    }
}

fn legend(cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let item = |level: ThresholdLevel, text: &'static str| {
        let color = level_color(Some(level), cx).unwrap_or(theme.muted_foreground);
        h_flex()
            .gap_1()
            .child(Icon::new(level_icon(level)).xsmall().text_color(color))
            .child(SharedString::from(text))
    };
    h_flex()
        .gap_3()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(item(ThresholdLevel::Warning, "Above the warning time"))
        .child(item(ThresholdLevel::Danger, "Above the danger time"))
}
