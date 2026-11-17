use gpui::Context;

use super::super::Workspace;

impl Workspace {
    /// Loads the saved runs of the suite page's suite, once it shows them.
    pub(in crate::app) fn load_test_runs(&mut self, cx: &mut Context<Self>) {
        let Some(suite_id) = self.test_suite_view.read(cx).runs_shown_for() else {
            return;
        };
        let runs = self
            .history
            .update(cx, |history, cx| history.test_runs(suite_id, cx));
        cx.spawn(async move |this, cx| {
            let runs = runs.await;
            this.update(cx, |this, cx| {
                this.test_suite_view
                    .update(cx, |view, cx| view.set_runs(suite_id, runs, cx));
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::app) fn open_test_run(&mut self, id: i64, cx: &mut Context<Self>) {
        let record = self
            .history
            .update(cx, |history, cx| history.test_run(id, cx));
        cx.spawn(async move |this, cx| {
            let record = record.await;
            this.update(cx, |this, cx| {
                this.test_suite_view
                    .update(cx, |view, cx| view.set_past_run(id, record, cx));
            })
            .ok();
        })
        .detach();
    }
}
