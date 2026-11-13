use std::{borrow::Cow, sync::Arc};

use gpui::{Context, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};
use gpui_component::{ActiveTheme, h_flex, tooltip::Tooltip, v_flex};

use domain::environment::{self, Environment};

use super::{BaseOptions, EnvironmentsEditor};

/// Accessible names stop after this many characters of a name or value.
const LABEL_MAX_CHARS: usize = 100;
/// Shown text stops after this many characters; it's truncated to the
/// width well before that.
const DISPLAY_MAX_CHARS: usize = 500;

/// A base's variables ready to show, built once per base snapshot.
pub(super) struct InheritedRows {
    base: Arc<Environment>,
    title: SharedString,
    rows: Vec<InheritedRow>,
}

#[derive(Clone, Debug, PartialEq)]
struct InheritedRow {
    name: SharedString,
    shown_name: SharedString,
    value: SharedString,
    label: SharedString,
    overridden_label: SharedString,
}

impl InheritedRows {
    fn new(base: Arc<Environment>, options: BaseOptions) -> Self {
        let title = format!("From {} › {}", options.group, base.name).into();
        let rows = environment::inherited_variables(&base.variables)
            .into_iter()
            .map(|row| {
                let label = format!(
                    "{}: {}",
                    capped(row.name, LABEL_MAX_CHARS),
                    capped(row.value, LABEL_MAX_CHARS)
                );
                let name = SharedString::from(row.name.to_string());
                let shown_name = match capped(row.name, DISPLAY_MAX_CHARS) {
                    Cow::Borrowed(_) => name.clone(),
                    Cow::Owned(shown) => shown.into(),
                };
                InheritedRow {
                    name,
                    shown_name,
                    value: capped(row.value, DISPLAY_MAX_CHARS).into_owned().into(),
                    overridden_label: format!("{label}, overridden").into(),
                    label: label.into(),
                }
            })
            .collect();
        Self { base, title, rows }
    }
}

/// `text` up to `max_chars` characters, with an ellipsis if it's longer.
fn capped(text: &str, max_chars: usize) -> Cow<'_, str> {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => Cow::Owned(format!("{}…", &text[..end])),
        None => Cow::Borrowed(text),
    }
}

impl EnvironmentsEditor {
    /// Rebuilds the inherited rows only when the selected environment's base
    /// snapshot changed.
    pub(super) fn refresh_inherited(&mut self) {
        let base = self
            .selected
            .and_then(|id| self.environments.find(id))
            .and_then(|environment| self.base_snapshot(environment));
        self.inherited = match base {
            None => None,
            Some((_, base))
                if self
                    .inherited
                    .as_ref()
                    .is_some_and(|inherited| Arc::ptr_eq(&inherited.base, base)) =>
            {
                return;
            }
            Some((options, base)) => Some(InheritedRows::new(base.clone(), options)),
        };
    }

    /// Whether each inherited row is overridden by an enabled own variable.
    fn overridden_rows(&self, inherited: &InheritedRows, cx: &gpui::App) -> Vec<bool> {
        let own: Vec<_> = self.variables.editor().read(cx).keys(cx).collect();
        let overridden =
            environment::overridden_names(own.iter().map(|(enabled, key)| (*enabled, &**key)));
        inherited
            .rows
            .iter()
            .map(|row| overridden.contains(&*row.name))
            .collect()
    }

    pub(super) fn render_inherited(
        &self,
        inherited: &InheritedRows,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows: Vec<_> = inherited
            .rows
            .iter()
            .zip(self.overridden_rows(inherited, cx))
            .enumerate()
            .map(|(ix, (row, overridden))| inherited_row(ix, row, overridden))
            .collect();
        let muted = cx.theme().muted_foreground;
        let body = if rows.is_empty() {
            div().child("No variables.").into_any_element()
        } else {
            v_flex().gap_1().children(rows).into_any_element()
        };
        v_flex()
            .id("environment-inherited")
            .role(gpui::Role::Group)
            .aria_label(inherited.title.clone())
            .pt_4()
            .gap_2()
            .text_sm()
            .text_color(muted)
            .child(div().text_xs().truncate().child(inherited.title.clone()))
            .child(body)
    }
}

fn inherited_row(ix: usize, row: &InheritedRow, overridden: bool) -> impl IntoElement {
    let label = if overridden {
        &row.overridden_label
    } else {
        &row.label
    };
    h_flex()
        .id(("environment-inherited-row", ix))
        .aria_label(label.clone())
        .gap_4()
        .when(overridden, |row| {
            row.line_through().tooltip(|window, cx| {
                Tooltip::new("Overridden by this environment").build(window, cx)
            })
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(row.shown_name.clone()),
        )
        .child(div().flex_1().min_w_0().truncate().child(row.value.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ui::environments_editor::tests::{BASES, variable};

    #[test]
    fn inherited_rows_are_named_once_and_labelled() {
        let mut base = Environment::new("Staging");
        let mut disabled = variable("token", "t");
        disabled.enabled = false;
        base.variables = vec![
            variable(" host ", "staging"),
            disabled,
            variable("host", "duplicate"),
        ];
        let inherited = InheritedRows::new(Arc::new(base), BASES);
        assert_eq!(inherited.title, "From Shared › Staging");
        assert_eq!(
            inherited.rows,
            [InheritedRow {
                name: "host".into(),
                shown_name: "host".into(),
                value: "staging".into(),
                label: "host: staging".into(),
                overridden_label: "host: staging, overridden".into(),
            }]
        );
    }

    #[test]
    fn long_inherited_values_are_capped() {
        let mut base = Environment::new("Staging");
        let long = "é".repeat(DISPLAY_MAX_CHARS * 2);
        base.variables = vec![variable("token", &long)];
        let inherited = InheritedRows::new(Arc::new(base), BASES);
        let row = &inherited.rows[0];
        let label_value = format!("{}…", "é".repeat(LABEL_MAX_CHARS));
        assert_eq!(row.label, format!("token: {label_value}"));
        assert_eq!(
            row.overridden_label,
            format!("token: {label_value}, overridden")
        );
        assert_eq!(row.value.chars().count(), DISPLAY_MAX_CHARS + 1);
        assert!(row.value.ends_with('…'));

        let mut base = Environment::new("Staging");
        base.variables = vec![variable(&long, "v")];
        let inherited = InheritedRows::new(Arc::new(base), BASES);
        let row = &inherited.rows[0];
        assert_eq!(row.name, long);
        assert_eq!(row.shown_name.chars().count(), DISPLAY_MAX_CHARS + 1);
    }

    #[test]
    fn capped_keeps_short_text() {
        assert!(matches!(capped("host", 4), Cow::Borrowed("host")));
        assert_eq!(capped("hosts", 4), "host…");
    }

    mod views {
        use gpui::TestAppContext;

        use super::*;
        use crate::ui::environments_editor::{EnvironmentList, tests::views::Harness};

        impl Harness<'_> {
            /// The cached inherited rows' storage and base, as of the last render.
            fn inherited(&mut self) -> Option<(*const InheritedRow, Arc<Environment>)> {
                self.editor.read_with(self.cx, |editor, _| {
                    let inherited = editor.inherited.as_ref()?;
                    Some((inherited.rows.as_ptr(), inherited.base.clone()))
                })
            }

            fn inherited_names(&mut self) -> Vec<String> {
                self.editor.read_with(self.cx, |editor, _| {
                    editor.inherited.as_ref().map_or(Vec::new(), |inherited| {
                        inherited
                            .rows
                            .iter()
                            .map(|row| row.name.to_string())
                            .collect()
                    })
                })
            }

            fn overridden(&mut self) -> Vec<bool> {
                self.editor.read_with(self.cx, |editor, cx| {
                    let inherited = editor.inherited.as_ref().expect("inherited rows");
                    editor.overridden_rows(inherited, cx)
                })
            }
        }

        fn based_environment() -> (EnvironmentList, Vec<Arc<Environment>>) {
            let mut base = Environment::new("Shared staging");
            base.variables = vec![variable("host", "staging"), variable("token", "t")];
            let mut environment = Environment::new("Staging");
            environment.base = Some(base.id);
            (
                EnvironmentList::Shared(vec![Arc::new(environment)]),
                vec![Arc::new(base)],
            )
        }

        #[gpui::test]
        fn typing_an_own_value_keeps_the_inherited_rows(cx: &mut TestAppContext) {
            let mut h = Harness::open(cx);
            let (list, bases) = based_environment();
            h.show(list, bases.clone());
            let (rows, base) = h.inherited().expect("inherited rows");
            assert!(Arc::ptr_eq(&base, &bases[0]));
            assert_eq!(h.inherited_names(), ["host", "token"]);

            let (key, value) = h.variable_inputs(0);
            h.type_into(&key, "host");
            h.type_into(&value, "localhost");
            assert!(h.notifications() > 0);
            assert_eq!(h.inherited().map(|(rows, _)| rows), Some(rows));
        }

        #[gpui::test]
        fn own_keys_matching_a_base_name_override_it(cx: &mut TestAppContext) {
            let mut h = Harness::open(cx);
            let (list, bases) = based_environment();
            h.show(list, bases);
            assert_eq!(h.overridden(), [false, false]);

            let (key, _) = h.variable_inputs(0);
            h.type_into(&key, "token");
            assert_eq!(h.overridden(), [false, true]);

            let variables = h.variables();
            variables.update(h.cx, |variables, cx| variables.toggle_row(0, false, cx));
            assert_eq!(h.overridden(), [false, false]);
            variables.update(h.cx, |variables, cx| variables.toggle_row(0, true, cx));
            assert_eq!(h.overridden(), [false, true]);

            let (key, _) = h.variable_inputs(1);
            h.type_into(&key, "host");
            assert_eq!(h.overridden(), [true, true]);
        }

        #[gpui::test]
        fn a_new_base_snapshot_rebuilds_the_rows(cx: &mut TestAppContext) {
            let mut h = Harness::open(cx);
            let (list, mut bases) = based_environment();
            h.show(list.clone(), bases.clone());
            let (rows, _) = h.inherited().expect("inherited rows");

            let base_id = bases[0].id;
            assert!(environment::set_variables(
                &mut bases,
                base_id,
                vec![variable("region", "eu")],
            ));
            h.show(list, bases.clone());
            let (new_rows, base) = h.inherited().expect("inherited rows");
            assert!(Arc::ptr_eq(&base, &bases[0]));
            assert_ne!(new_rows, rows);
            assert_eq!(h.inherited_names(), ["region"]);
        }
    }
}
