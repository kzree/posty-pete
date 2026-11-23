//! An API suite's run options: repeat, delay between steps and data file.

use std::{path::PathBuf, sync::Arc};

use domain::test_suite::{self, ApiOptions, DataFile, DataPreview, TestSuite};
use gpui::{AppContext as _, Context, PathPromptOptions, SharedString, Task};

use crate::test_suite_view::{TestSuiteView, number_field::NumberRule};

mod render;

/// How many of the data file's rows the preview shows.
pub(in crate::test_suite_view) const PREVIEW_ROWS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::test_suite_view) enum ApiField {
    Repeat,
    DelayMs,
}

impl ApiField {
    pub(in crate::test_suite_view) const ALL: [Self; 2] = [Self::Repeat, Self::DelayMs];

    pub(in crate::test_suite_view) fn rule(self) -> NumberRule {
        match self {
            Self::Repeat => NumberRule::FROM_ONE,
            Self::DelayMs => NumberRule {
                min: 0,
                max: u32::MAX,
                optional: false,
                problem: "Enter a whole number of milliseconds.",
                placeholder: "0",
            },
        }
    }

    /// The field's value in `suite`; `None` for a load test.
    pub(in crate::test_suite_view) fn value(self, suite: &TestSuite) -> Option<Option<u32>> {
        let options = &suite.api()?.options;
        Some(Some(match self {
            Self::Repeat => options.repeat,
            Self::DelayMs => options.delay_ms,
        }))
    }

    /// Sets the field in `suite`; false if that changed nothing or `value`
    /// is empty.
    pub(in crate::test_suite_view) fn set(
        self,
        suite: &mut Arc<TestSuite>,
        value: Option<u32>,
    ) -> bool {
        let (Some(value), Some(mut options)) = (value, suite.api().map(|api| api.options.clone()))
        else {
            return false;
        };
        match self {
            Self::Repeat => options.repeat = value,
            Self::DelayMs => options.delay_ms = value,
        }
        test_suite::set_options(suite, options)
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
}
