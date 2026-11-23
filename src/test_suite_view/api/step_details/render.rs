use domain::test_suite::{Check, Extraction, Step, TestSuite};
use gpui::{
    AnyElement, App, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, WeakEntity, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    v_flex,
};
use uuid::Uuid;

use super::FieldRow;
use crate::{
    test_suite_view::{
        TestSuiteView,
        api::ApiPage,
        api::fields::{
            CHECK_KINDS, Field, JSON_TYPES, SOURCE_KINDS, STATUS_CLASSES, SourceKind,
            check_problem, json_type_name, status_class_name, variable_problem,
        },
        api::step_result::DetailsTab,
    },
    ui::context_menu::update_item,
};

impl TestSuiteView {
    pub(in crate::test_suite_view) fn render_details(
        &self,
        suite: &TestSuite,
        page: &ApiPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let pane = details_pane(cx);
        let selected = page.selected_step.and_then(|id| suite.api()?.step(id)).zip(
            page.details
                .as_ref()
                .filter(|d| Some(d.step_id) == page.selected_step),
        );
        let Some((step, details)) = selected else {
            return pane.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(muted)
                    .child("Select a step to edit it or see its result."),
            );
        };
        let name = self
            .row(step.id)
            .map(|row| row.columns.name)
            .unwrap_or_default();
        let view = cx.weak_entity();
        let checks = step
            .checks
            .iter()
            .zip(&details.checks)
            .enumerate()
            .map(|(index, (check, row))| render_check(step.id, index, check, row, &view, cx))
            .collect::<Vec<_>>();
        let extractions = step
            .extract
            .iter()
            .zip(&details.extractions)
            .enumerate()
            .map(|(index, (extraction, row))| {
                render_extraction(step, index, extraction, row, &view, cx)
            })
            .collect::<Vec<_>>();
        let setup = v_flex()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .px_4()
                        .pt_3()
                        .pb_4()
                        .gap_3()
                        .child(section(
                            "Checks",
                            add_check_button(step.id, &view),
                            None,
                            checks,
                            "No checks yet. Without checks, the step passes when its request gets a response.",
                            cx,
                        ))
                        .child(section(
                            "Extractions",
                            Button::new("test-suite-add-extraction")
                                .outline()
                                .xsmall()
                                .icon(IconName::Plus)
                                .label("Add extraction")
                                .on_click({
                                    let step_id = step.id;
                                    cx.listener(move |this, _, window, cx| {
                                        this.add_extraction(step_id, window, cx)
                                    })
                                })
                                .into_any_element(),
                            Some("Extracted values become {{variables}} for later steps."),
                            extractions,
                            "No extractions yet.",
                            cx,
                        )),
                );
        let content = match page.result.tab {
            DetailsTab::Setup => setup.into_any_element(),
            DetailsTab::Result => self.render_result(step.id, page.shown_run(), page, cx),
        };
        pane.child(self.render_details_header(step.id, name, false, page, cx))
            .child(content)
    }
}

/// The pane right of the steps list.
pub(in crate::test_suite_view) fn details_pane(cx: &App) -> Stateful<Div> {
    v_flex()
        .id("test-suite-step-details")
        .role(Role::Group)
        .aria_label("Step details")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .border_l_1()
        .border_color(cx.theme().border)
}

fn section(
    title: &'static str,
    action: AnyElement,
    description: Option<&'static str>,
    rows: Vec<AnyElement>,
    empty: &'static str,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let body = if rows.is_empty() {
        div()
            .text_sm()
            .text_color(muted)
            .child(empty)
            .into_any_element()
    } else {
        v_flex()
            .id(SharedString::from(format!("test-suite-{title}")))
            .role(Role::List)
            .aria_label(title)
            .gap_2()
            .children(rows)
            .into_any_element()
    };
    v_flex()
        .gap_1p5()
        .child(
            h_flex()
                .gap_2()
                .child(
                    div()
                        .id(SharedString::from(format!("test-suite-{title}-heading")))
                        .role(Role::Heading)
                        .aria_level(3)
                        .text_sm()
                        .font_semibold()
                        .child(title),
                )
                .child(div().flex_1())
                .child(action),
        )
        .children(description.map(|text| div().text_xs().text_color(muted).child(text)))
        .child(body)
}

fn add_check_button(step_id: Uuid, view: &WeakEntity<TestSuiteView>) -> AnyElement {
    let view = view.clone();
    Button::new("test-suite-add-check")
        .outline()
        .xsmall()
        .icon(IconName::Plus)
        .label("Add check")
        .dropdown_caret(true)
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            let mut menu = menu.max_w(px(280.)).scrollable(true);
            let mut group = "";
            for kind in CHECK_KINDS {
                if kind.group != group {
                    if !group.is_empty() {
                        menu = menu.item(PopupMenuItem::separator());
                    }
                    group = kind.group;
                    menu = menu.item(PopupMenuItem::label(group));
                }
                let make = kind.check;
                menu = menu.item(update_item(kind.name, &view, move |view, window, cx| {
                    view.add_check(step_id, make(), window, cx)
                }));
            }
            menu
        })
        .into_any_element()
}

fn row_frame(
    id: SharedString,
    label: SharedString,
    cx: &Context<TestSuiteView>,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .role(Role::ListItem)
        .aria_label(label)
        .gap_1p5()
        .p_2()
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
}

fn remove_button(
    id: SharedString,
    tooltip: &'static str,
    on_click: impl Fn(&mut TestSuiteView, &mut gpui::Window, &mut Context<TestSuiteView>) + 'static,
    cx: &mut Context<TestSuiteView>,
) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .icon(IconName::Close)
        .tooltip(tooltip)
        .accessibility_label(tooltip)
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
}

fn render_check(
    step_id: Uuid,
    index: usize,
    check: &Check,
    row: &FieldRow<Check>,
    view: &WeakEntity<TestSuiteView>,
    cx: &mut Context<TestSuiteView>,
) -> AnyElement {
    let label = SharedString::from(check.label());
    let mut fields = row
        .inputs
        .iter()
        .map(|(field, input)| {
            let problem = field.problem(&input.read(cx).value());
            field_column(*field, input, problem, cx).into_any_element()
        })
        .collect::<Vec<_>>();
    match check {
        Check::StatusClass { class } => fields.push(
            choice_column(
                "Class",
                ("test-suite-check-class", index),
                status_class_name(*class),
                {
                    let (view, class) = (view.clone(), *class);
                    move || {
                        STATUS_CLASSES
                            .iter()
                            .map(|&(choice, name)| {
                                update_item(name, &view, move |view, window, cx| {
                                    let check = Check::StatusClass { class: choice };
                                    view.set_check(step_id, index, check, window, cx)
                                })
                                .checked(choice == class)
                            })
                            .collect()
                    }
                },
                cx,
            )
            .into_any_element(),
        ),
        Check::JsonType { path, value_type } => fields.push(
            choice_column(
                "Type",
                ("test-suite-check-type", index),
                json_type_name(*value_type),
                {
                    let (view, path, value_type) = (view.clone(), path.clone(), *value_type);
                    move || {
                        JSON_TYPES
                            .iter()
                            .map(|&(choice, name)| {
                                let path = path.clone();
                                update_item(name, &view, move |view, window, cx| {
                                    let check = Check::JsonType {
                                        path: path.clone(),
                                        value_type: choice,
                                    };
                                    view.set_check(step_id, index, check, window, cx)
                                })
                                .checked(choice == value_type)
                            })
                            .collect()
                    }
                },
                cx,
            )
            .into_any_element(),
        ),
        _ => {}
    }
    let problem = check_problem(check);
    let unknown = matches!(check, Check::Unknown(_));
    row_frame(
        SharedString::from(format!("test-suite-check-{index}")),
        label.clone(),
        cx,
    )
    .child(
        h_flex()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
            .child(remove_button(
                SharedString::from(format!("test-suite-remove-check-{index}")),
                "Remove check",
                move |this, window, cx| this.remove_check(step_id, index, window, cx),
                cx,
            )),
    )
    .when(!fields.is_empty(), |this| {
        this.child(h_flex().items_start().gap_2().children(fields))
    })
    .children(problem.map(|text| {
        let color = if unknown {
            cx.theme().muted_foreground
        } else {
            cx.theme().danger
        };
        div().text_xs().text_color(color).child(text)
    }))
    .into_any_element()
}

fn render_extraction(
    step: &Step,
    index: usize,
    extraction: &Extraction,
    row: &FieldRow<Extraction>,
    view: &WeakEntity<TestSuiteView>,
    cx: &mut Context<TestSuiteView>,
) -> AnyElement {
    let step_id = step.id;
    let label = SharedString::from(extraction.label());
    let remove = remove_button(
        SharedString::from(format!("test-suite-remove-extraction-{index}")),
        "Remove extraction",
        move |this, window, cx| this.remove_extraction(step_id, index, window, cx),
        cx,
    );
    let frame = row_frame(
        SharedString::from(format!("test-suite-extraction-{index}")),
        label.clone(),
        cx,
    );
    let Some(kind) = SourceKind::of(&extraction.source) else {
        return frame
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
                    .child(remove),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "This source isn’t supported in this version, so the variable isn’t set.",
                    ),
            )
            .into_any_element();
    };
    let mut columns = Vec::new();
    for (field, input) in &row.inputs {
        let problem = match field {
            Field::Variable => variable_problem(&step.extract, index),
            _ => field.problem(&input.read(cx).value()),
        };
        columns.push(field_column(*field, input, problem, cx).into_any_element());
        if *field == Field::Variable {
            columns.push(
                choice_column(
                    "From",
                    ("test-suite-extraction-source", index),
                    kind.name(),
                    {
                        let view = view.clone();
                        move || {
                            SOURCE_KINDS
                                .iter()
                                .map(|&choice| {
                                    update_item(choice.name(), &view, move |view, window, cx| {
                                        view.set_extraction_source(
                                            step_id, index, choice, window, cx,
                                        )
                                    })
                                    .checked(choice == kind)
                                })
                                .collect()
                        }
                    },
                    cx,
                )
                .into_any_element(),
            );
        }
    }
    frame
        .child(
            h_flex()
                .items_start()
                .gap_2()
                .children(columns)
                .child(div().pt_5().child(remove)),
        )
        .into_any_element()
}

fn field_column(
    field: Field,
    input: &Entity<InputState>,
    problem: Option<String>,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(field.label()),
        )
        .child(Input::new(input).small().aria_label(field.label()))
        .children(problem.map(|text| div().text_xs().text_color(theme.danger).child(text)))
}

fn choice_column(
    label: &'static str,
    id: (&'static str, usize),
    current: &'static str,
    items: impl Fn() -> Vec<PopupMenuItem> + 'static,
    cx: &Context<TestSuiteView>,
) -> impl IntoElement {
    v_flex()
        .flex_none()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            Button::new(id)
                .outline()
                .small()
                .label(current)
                .dropdown_caret(true)
                .accessibility_label(format!("{label}: {current}"))
                .dropdown_menu(move |menu: PopupMenu, _, _| {
                    items().into_iter().fold(menu, PopupMenu::item)
                }),
        )
}
