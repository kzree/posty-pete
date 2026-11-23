use gpui::{
    Context, Div, Hsla, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder as _,
};
use gpui_component::{ActiveTheme, Sizable, h_flex, input::Input, tab::TabBar, v_flex};

use super::{
    DurationUnit, LoadField, LoadKind, NUMBER_WIDTH, cap_text, thresholds_problem, timeout_hint,
};
use crate::{
    settings::AppSettings,
    test_suite_view::{
        TestSuiteView,
        load::LoadPage,
        number_field::{NumberField, NumberInput, field_label, number_input, render_number_field},
    },
};
use domain::test_suite::{LoadTest, RunDuration, TestSuite, load_unit};

impl TestSuiteView {
    pub(in crate::test_suite_view) fn render_load_options(
        &self,
        suite: &TestSuite,
        page: &LoadPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(test) = suite.load() else {
            return div().into_any_element();
        };
        v_flex()
            .id("load-test-options")
            .role(Role::Group)
            .aria_label("Load options")
            .px_4()
            .pb_2()
            .child(
                h_flex()
                    .items_start()
                    .flex_wrap()
                    .gap_x_6()
                    .gap_y_2()
                    .child(render_load_group(test, page, cx))
                    .child(render_duration_group(test, page, cx))
                    .child(render_timeout_group(page, cx))
                    .child(render_thresholds_group(test, page, cx)),
            )
            .into_any_element()
    }
}

fn render_load_group(
    test: &LoadTest,
    page: &LoadPage,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    let theme = cx.theme();
    let (muted, warning, danger) = (theme.muted_foreground, theme.warning, theme.danger);
    let kind = LoadKind::of(test.load);
    let load_field = NumberField::Load(match kind {
        LoadKind::VirtualUsers => LoadField::VirtualUsers,
        LoadKind::RequestsPerSecond => LoadField::RequestsPerSecond,
    });
    let load_unit = load_unit(test.load, true);
    let (cap, clamped) = cap_text(test.load, &AppSettings::get(cx).requests);
    v_flex()
        .gap_0p5()
        .child(field_label("Load", cx))
        .child(
            h_flex()
                .gap_2()
                .child(
                    TabBar::new("load-test-load-kind")
                        .segmented()
                        .small()
                        .selected_index(LoadKind::ALL.iter().position(|k| *k == kind).unwrap_or(0))
                        .on_click(cx.listener(|this, ix: &usize, window, cx| {
                            this.set_load_kind(LoadKind::ALL[*ix], window, cx)
                        }))
                        .children(LoadKind::ALL.map(LoadKind::label)),
                )
                .children(
                    number_input(&page.numbers, load_field)
                        .map(|number| number_with_unit(number, kind.label(), load_unit, cx)),
                ),
        )
        .children(number_problem(&page.numbers, load_field, cx).map(|p| hint(p.into(), danger)))
        .child(hint(cap.into(), if clamped { warning } else { muted }))
}

fn render_duration_group(
    test: &LoadTest,
    page: &LoadPage,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);
    let until_stopped = test.duration == RunDuration::Indefinite;
    let unit = page.duration_unit;
    v_flex()
        .gap_0p5()
        .child(field_label("Duration", cx))
        .child(
            h_flex()
                .gap_2()
                .child(
                    TabBar::new("load-test-duration-kind")
                        .segmented()
                        .small()
                        .selected_index(usize::from(until_stopped))
                        .on_click(cx.listener(|this, ix: &usize, window, cx| {
                            this.set_run_until_stopped(*ix == 1, window, cx)
                        }))
                        .children(["Fixed time", "Until stopped"]),
                )
                .when(!until_stopped, |this| {
                    this.children(
                        number_input(&page.numbers, unit.field())
                            .map(|number| number_with_unit(number, "Duration", "", cx)),
                    )
                    .child(
                        TabBar::new("load-test-duration-unit")
                            .segmented()
                            .small()
                            .selected_index(
                                DurationUnit::ALL
                                    .iter()
                                    .position(|u| *u == unit)
                                    .unwrap_or(0),
                            )
                            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                this.set_duration_unit(DurationUnit::ALL[*ix], window, cx)
                            }))
                            .children(DurationUnit::ALL.map(DurationUnit::label)),
                    )
                }),
        )
        .when(!until_stopped, |this| {
            this.children(
                number_problem(&page.numbers, unit.field(), cx).map(|p| hint(p.into(), danger)),
            )
        })
        .when(until_stopped, |this| {
            this.child(hint("Runs until you stop it.".into(), muted))
        })
}

fn render_timeout_group(page: &LoadPage, cx: &Context<TestSuiteView>) -> impl IntoElement {
    v_flex()
        .gap_0p5()
        .children(
            number_input(&page.numbers, NumberField::Load(LoadField::TimeoutMs))
                .map(|number| render_number_field("Request timeout", "ms", number, cx)),
        )
        .child(hint(
            timeout_hint(&AppSettings::get(cx).requests).into(),
            cx.theme().muted_foreground,
        ))
}

fn render_thresholds_group(
    test: &LoadTest,
    page: &LoadPage,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    v_flex()
        .gap_0p5()
        .child(
            h_flex()
                .items_start()
                .gap_4()
                .children(
                    number_input(&page.numbers, NumberField::Load(LoadField::WarningMs))
                        .map(|number| render_number_field("Warning above", "ms", number, cx)),
                )
                .children(
                    number_input(&page.numbers, NumberField::Load(LoadField::DangerMs))
                        .map(|number| render_number_field("Danger above", "ms", number, cx)),
                ),
        )
        .children(thresholds_problem(test).map(|p| hint(p.into(), cx.theme().danger)))
}

fn hint(text: SharedString, color: Hsla) -> Div {
    div().text_xs().text_color(color).child(text)
}

fn number_problem(
    numbers: &[NumberInput],
    field: NumberField,
    cx: &Context<TestSuiteView>,
) -> Option<&'static str> {
    let number = number_input(numbers, field)?;
    field.problem(&number.input.read(cx).value())
}

fn number_with_unit(
    number: &NumberInput,
    label: &'static str,
    unit: &'static str,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    h_flex()
        .gap_1p5()
        .child(
            div()
                .w(NUMBER_WIDTH)
                .child(Input::new(&number.input).small().aria_label(label)),
        )
        .when(!unit.is_empty(), |this| {
            this.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(unit),
            )
        })
}
