use std::path::Path;

use domain::test_suite::{ApiOptions, DataPreview};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    scroll::ScrollableElement,
    v_flex,
};

use super::{OptionField, PreviewState};
use crate::test_suite_view::{TestSuiteView, api::ApiPage};

const CELL_WIDTH: f32 = 128.;

impl TestSuiteView {
    pub(in crate::test_suite_view) fn render_options(
        &self,
        options: &ApiOptions,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview = options.data_file.as_ref().map(|_| {
            let state = page.data_preview.as_ref().map(|p| &p.state);
            render_preview(state, options.repeat, cx)
        });
        v_flex()
            .id("test-suite-options")
            .role(Role::Group)
            .aria_label("Options")
            .px_4()
            .pb_2()
            .gap_2()
            .child(
                h_flex()
                    .items_start()
                    .flex_wrap()
                    .gap_x_6()
                    .gap_y_2()
                    .child(number_field(
                        "Repeat",
                        "times",
                        OptionField::Repeat,
                        page.options.input(OptionField::Repeat),
                        cx,
                    ))
                    .child(number_field(
                        "Delay",
                        "ms between steps",
                        OptionField::DelayMs,
                        page.options.input(OptionField::DelayMs),
                        cx,
                    ))
                    .child(self.render_data_file(
                        options.data_file.as_deref(),
                        page.picker_error.clone(),
                        cx,
                    )),
            )
            .children(preview)
    }

    fn render_data_file(
        &self,
        path: Option<&Path>,
        picker_error: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let controls = match path {
            None => h_flex()
                .gap_2()
                .child(
                    Button::new("test-suite-choose-data-file")
                        .outline()
                        .small()
                        .label("Choose file…")
                        .on_click(cx.listener(|this, _, _, cx| this.choose_data_file(cx))),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("CSV or JSON. Each row runs the suite once."),
                ),
            Some(path) => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let full = SharedString::from(path.display().to_string());
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .id("test-suite-data-file-name")
                            .max_w(px(240.))
                            .truncate()
                            .text_sm()
                            .tooltip(move |window, cx| {
                                gpui_component::tooltip::Tooltip::new(full.clone())
                                    .build(window, cx)
                            })
                            .child(name),
                    )
                    .child(
                        Button::new("test-suite-change-data-file")
                            .ghost()
                            .xsmall()
                            .label("Change…")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_data_file(cx))),
                    )
                    .child(
                        Button::new("test-suite-clear-data-file")
                            .ghost()
                            .xsmall()
                            .label("Clear")
                            .on_click(cx.listener(|this, _, _, cx| this.set_data_file(None, cx))),
                    )
            }
        };
        v_flex()
            .min_w_0()
            .gap_0p5()
            .child(label("Data file", cx))
            .child(div().h(px(28.)).flex().items_center().child(controls))
            .children(picker_error.map(|error| div().text_xs().text_color(danger).child(error)))
    }
}

fn label(text: &'static str, cx: &Context<TestSuiteView>) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

fn number_field(
    title: &'static str,
    unit: &'static str,
    field: OptionField,
    input: &Entity<InputState>,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    let theme = cx.theme();
    let problem = field.problem(&input.read(cx).value());
    v_flex()
        .gap_0p5()
        .child(label(title, cx))
        .child(
            h_flex()
                .gap_1p5()
                .child(
                    div()
                        .w(px(72.))
                        .child(Input::new(input).small().aria_label(title)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(unit),
                ),
        )
        .children(problem.map(|text| div().text_xs().text_color(theme.danger).child(text)))
}

fn render_preview(
    state: Option<&PreviewState>,
    repeat: u32,
    cx: &Context<TestSuiteView>,
) -> AnyElement {
    let theme = cx.theme();
    match state {
        None | Some(PreviewState::Reading) => div()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("Reading the data file…")
            .into_any_element(),
        Some(PreviewState::Failed(error)) => h_flex()
            .id("test-suite-data-file-error")
            .role(Role::Alert)
            .gap_1()
            .text_xs()
            .text_color(theme.danger)
            .child(Icon::new(IconName::TriangleAlert).xsmall())
            .child(error.clone())
            .into_any_element(),
        Some(PreviewState::Ready(preview)) => v_flex()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(preview_summary(preview, repeat)),
            )
            .child(preview_table(preview, cx))
            .into_any_element(),
    }
}

/// Like "12 rows, run 24 times · Columns become {{variables}}".
pub(super) fn preview_summary(preview: &DataPreview, repeat: u32) -> SharedString {
    let rows = match preview.total_rows {
        1 => "1 row".to_string(),
        n => format!("{n} rows"),
    };
    let runs = preview.total_rows.saturating_mul(repeat as usize);
    let rows = if repeat > 1 {
        format!("{rows}, run {runs} times")
    } else {
        rows
    };
    format!("{rows} · Columns become {{{{variables}}}}").into()
}

fn preview_table(preview: &DataPreview, cx: &Context<TestSuiteView>) -> impl IntoElement {
    let theme = cx.theme();
    let cell = |text: SharedString| {
        div()
            .w(px(CELL_WIDTH))
            .flex_none()
            .px_2()
            .py_1()
            .truncate()
            .child(text)
    };
    let header = h_flex()
        .bg(theme.muted)
        .font_weight(gpui::FontWeight::MEDIUM)
        .children(
            preview
                .columns
                .iter()
                .map(|column| cell(column.clone().into())),
        );
    let rows = preview.rows.iter().map(|row| {
        h_flex()
            .border_t_1()
            .border_color(theme.border)
            .children(row.iter().map(|value| cell(value.clone().into())))
    });
    div()
        .id("test-suite-data-preview")
        .role(Role::Table)
        .aria_label("Data file preview")
        .max_w_full()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .text_xs()
        .overflow_x_scrollbar()
        .child(v_flex().child(header).children(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_counts_rows_and_runs() {
        let preview = |total_rows| DataPreview {
            columns: vec!["user".into()],
            rows: Vec::new(),
            total_rows,
        };
        assert_eq!(
            preview_summary(&preview(1), 1),
            "1 row · Columns become {{variables}}"
        );
        assert_eq!(
            preview_summary(&preview(12), 2),
            "12 rows, run 24 times · Columns become {{variables}}"
        );
    }
}
