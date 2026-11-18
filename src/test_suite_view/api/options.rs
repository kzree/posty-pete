//! An API suite's run options: repeat, delay between steps and data file.

use std::path::PathBuf;

use domain::test_suite::{self, ApiOptions, DataFile, DataPreview};
use gpui::{
    AppContext as _, Context, Entity, PathPromptOptions, SharedString, Subscription, Task, Window,
};
use gpui_component::input::{InputEvent, InputState};

use crate::test_suite_view::{TestSuiteView, typed::TypedEdit};

mod render;

/// How many of the data file's rows the preview shows.
pub(in crate::test_suite_view) const PREVIEW_ROWS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum OptionField {
    Repeat,
    DelayMs,
}

impl OptionField {
    const ALL: [Self; 2] = [Self::Repeat, Self::DelayMs];

    /// The value `text` stands for, if it's one this field takes.
    pub(in crate::test_suite_view) fn parse(self, text: &str) -> Option<u32> {
        let value = text.trim().parse::<u32>().ok()?;
        match self {
            Self::Repeat => (value >= 1).then_some(value),
            Self::DelayMs => Some(value),
        }
    }

    /// What's wrong with `text`, if anything.
    pub(in crate::test_suite_view) fn problem(self, text: &str) -> Option<&'static str> {
        self.parse(text).is_none().then_some(match self {
            Self::Repeat => "Enter a whole number from 1.",
            Self::DelayMs => "Enter a whole number of milliseconds.",
        })
    }

    fn value(self, options: &ApiOptions) -> u32 {
        match self {
            Self::Repeat => options.repeat,
            Self::DelayMs => options.delay_ms,
        }
    }

    fn edit(self, value: u32) -> TypedEdit {
        match self {
            Self::Repeat => TypedEdit::Repeat(value),
            Self::DelayMs => TypedEdit::DelayMs(value),
        }
    }
}

pub(in crate::test_suite_view) struct OptionInputs {
    repeat: Entity<InputState>,
    delay: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl OptionInputs {
    pub(in crate::test_suite_view) fn new(
        window: &mut Window,
        cx: &mut Context<TestSuiteView>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        let mut input = |field: OptionField, placeholder: &'static str| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event, window, cx| match event {
                    InputEvent::Change => {
                        let text = input.read(cx).value();
                        this.option_typed(field, &text, cx)
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.finish_options(window, cx)
                    }
                    InputEvent::Focus => {}
                },
            ));
            input
        };
        let repeat = input(OptionField::Repeat, "1");
        let delay = input(OptionField::DelayMs, "0");
        Self {
            repeat,
            delay,
            _subscriptions: subscriptions,
        }
    }

    pub(in crate::test_suite_view) fn input(&self, field: OptionField) -> &Entity<InputState> {
        match field {
            OptionField::Repeat => &self.repeat,
            OptionField::DelayMs => &self.delay,
        }
    }
}

/// The data file being read, or read, for the preview.
pub(in crate::test_suite_view) struct DataFilePreview {
    path: PathBuf,
    pub(in crate::test_suite_view) state: PreviewState,
    _task: Option<Task<()>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::test_suite_view) enum PreviewState {
    Reading,
    Ready(DataPreview),
    Failed(SharedString),
}

impl TestSuiteView {
    /// Uses `path` for data-driven runs, or none for `None`, and reads it
    /// again for the preview.
    pub fn set_data_file(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(page) = self.body.api_mut() {
            page.picker_error = None;
            page.data_preview = None;
        }
        let Some(options) = self
            .draft
            .as_deref()
            .and_then(|suite| suite.api())
            .map(|api| api.options.clone())
        else {
            return;
        };
        self.commit(cx, |suite| {
            test_suite::set_options(
                suite,
                ApiOptions {
                    data_file: path,
                    ..options
                },
            )
        });
        self.sync_data_preview(cx);
        cx.notify();
    }

    fn choose_data_file(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = match paths.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    let message = format!("Couldn't open the file picker: {error:#}.");
                    this.update(cx, |this, cx| {
                        if let Some(page) = this.body.api_mut() {
                            page.picker_error = Some(message.into());
                        }
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            if let Some(path) = chosen {
                this.update(cx, |this, cx| this.set_data_file(Some(path), cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Starts reading the suite's data file, off the UI thread, unless the
    /// preview already is of that file.
    pub(in crate::test_suite_view) fn sync_data_preview(&mut self, cx: &mut Context<Self>) {
        let wanted = self
            .draft
            .as_deref()
            .and_then(|suite| suite.api()?.options.data_file.clone());
        let Some(page) = self.body.api_mut() else {
            return;
        };
        let Some(path) = wanted else {
            page.data_preview = None;
            return;
        };
        if page.data_preview.as_ref().is_some_and(|p| p.path == path) {
            return;
        }
        let read = path.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { DataFile::preview(&read, PREVIEW_ROWS) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(preview) = this
                    .body
                    .api_mut()
                    .and_then(|page| page.data_preview.as_mut())
                {
                    preview.state = match result {
                        Ok(preview) => PreviewState::Ready(preview),
                        Err(error) => PreviewState::Failed(format!("{error}.").into()),
                    };
                    preview._task = None;
                    cx.notify();
                }
            })
            .ok();
        });
        page.data_preview = Some(DataFilePreview {
            path,
            state: PreviewState::Reading,
            _task: Some(task),
        });
    }

    #[cfg(test)]
    pub(in crate::test_suite_view) fn preview_state(&self) -> Option<&PreviewState> {
        self.body.api()?.data_preview.as_ref().map(|p| &p.state)
    }

    #[cfg(test)]
    pub(in crate::test_suite_view) fn option_input(
        &self,
        field: OptionField,
    ) -> Option<Entity<InputState>> {
        Some(self.body.api()?.options.input(field).clone())
    }

    fn option_typed(&mut self, field: OptionField, text: &str, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(value) = field.parse(text) {
            self.type_edit(field.edit(value), cx);
        }
    }

    /// Saves typed options now and puts the stored value back in fields left
    /// with text that isn't one.
    pub(in crate::test_suite_view) fn finish_options(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.emit_pending(cx);
        let Some(options) = self
            .draft
            .as_deref()
            .and_then(|suite| suite.api())
            .map(|api| api.options.clone())
        else {
            return;
        };
        let Some(page) = self.body.api() else {
            return;
        };
        for field in OptionField::ALL {
            let input = page.options.input(field);
            let value = field.value(&options);
            if field.parse(&input.read(cx).value()) != Some(value) {
                input.update(cx, |input, cx| {
                    input.set_value(value.to_string(), window, cx)
                });
            }
        }
        cx.notify();
    }

    /// Shows the draft's options in their inputs. `previous`, the options
    /// shown before for the same suite, keeps text being typed: an input
    /// only changes while it still shows its previous value.
    pub(in crate::test_suite_view) fn sync_option_inputs(
        &mut self,
        previous: Option<ApiOptions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(options) = self
            .draft
            .as_deref()
            .and_then(|suite| suite.api())
            .map(|api| api.options.clone())
        else {
            return;
        };
        let Some(page) = self.body.api() else {
            return;
        };
        for field in OptionField::ALL {
            let input = page.options.input(field);
            let value = field.value(&options);
            let shown = field.parse(&input.read(cx).value());
            let replace = match &previous {
                None => shown != Some(value),
                Some(previous) => shown == Some(field.value(previous)) && shown != Some(value),
            };
            if replace {
                input.update(cx, |input, cx| {
                    input.set_value(value.to_string(), window, cx)
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_is_at_least_one_and_delay_any_whole_number() {
        assert_eq!(OptionField::Repeat.parse(" 3 "), Some(3));
        assert_eq!(OptionField::Repeat.parse("0"), None);
        assert_eq!(OptionField::Repeat.parse("1.5"), None);
        assert_eq!(OptionField::DelayMs.parse("0"), Some(0));
        assert_eq!(OptionField::DelayMs.parse("-1"), None);
        assert_eq!(OptionField::DelayMs.parse(""), None);
        assert!(OptionField::Repeat.problem("0").is_some());
        assert_eq!(OptionField::DelayMs.problem("250"), None);
    }
}
