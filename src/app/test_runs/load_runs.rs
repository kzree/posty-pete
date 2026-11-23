use std::{cell::RefCell, rc::Rc, sync::Arc};

use domain::test_suite::{
    Clamped, LoadLimits, LoadPlan, LoadRunInfo, TestSuite, length_text, load_text,
};
use gpui::{Context, ParentElement, SharedString, Styled, Window, div};
use gpui_component::{ActiveTheme as _, WindowExt as _, notification::Notification, v_flex};
use uuid::Uuid;

use super::{PreparedRun, Workspace, show_error};
use crate::{settings::AppSettings, test_suite_view::SuiteTab};

const NOT_STARTED: &str = "Couldn't run the load test";

impl Workspace {
    /// Prepares the shown load test and asks before sending its load.
    pub(super) fn confirm_load_run(
        &mut self,
        run: PreparedRun,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(test) = run.suite.load() else {
            return;
        };
        if self.warn_if_load_running(window, cx) {
            return;
        }
        let limits = LoadLimits::from_settings(&AppSettings::get(cx).requests);
        let plan = match LoadPlan::prepare(run.client, test, &run.context, limits) {
            Ok(plan) => plan,
            Err(error) => return show_error(NOT_STARTED, &anyhow::Error::new(error), window, cx),
        };
        let lines = confirmation_lines(&LoadRunInfo::new(&plan, test), plan.clamped());
        let (suite_id, suite) = (run.suite_id, run.suite.clone());
        let plan = Rc::new(RefCell::new(Some(plan)));
        let this = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let (this, plan, suite) = (this.clone(), plan.clone(), suite.clone());
            let muted = cx.theme().muted_foreground;
            alert
                .title("Start load test?")
                .description(
                    v_flex().gap_1().children(lines.iter().cloned()).child(
                        div()
                            .pt_1()
                            .text_color(muted)
                            .child("Only send load to servers you're allowed to test."),
                    ),
                )
                .show_cancel(true)
                .ok_text("Start")
                .on_ok(move |_, window, cx| {
                    if let Some(plan) = plan.borrow_mut().take() {
                        let suite = suite.clone();
                        this.update(cx, |this, cx| {
                            this.start_load_run(suite_id, &suite, plan, window, cx)
                        })
                        .ok();
                    }
                    true
                })
        });
    }

    fn start_load_run(
        &mut self,
        suite_id: Uuid,
        suite: &Arc<TestSuite>,
        plan: LoadPlan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(test) = suite.load() else {
            return;
        };
        if self.test_suites.read(cx).get(suite_id).is_none()
            || self.warn_if_load_running(window, cx)
        {
            return;
        }
        let started = self
            .test_runs
            .update(cx, |runs, cx| runs.run_load(suite_id, plan, test, cx));
        if started {
            self.test_suite_view
                .update(cx, |view, cx| view.show_tab(SuiteTab::Steps, cx));
            cx.notify();
        }
    }

    /// Says so if a load test is running, as only one runs at a time.
    fn warn_if_load_running(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(running) = self.test_runs.read(cx).running_load() else {
            return false;
        };
        let name = self
            .test_suites
            .read(cx)
            .get(running)
            .map(|suite| suite.name.clone());
        window.push_notification(
            Notification::warning(another_running_text(name.as_deref()))
                .title("A load test is already running"),
            cx,
        );
        true
    }
}

fn another_running_text(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("Only one load test runs at a time. Stop “{name}” first."),
        None => "Only one load test runs at a time. Stop it first.".into(),
    }
}

/// What the start confirmation lists: load, duration and hosts.
fn confirmation_lines(info: &LoadRunInfo, clamped: Option<Clamped>) -> Vec<SharedString> {
    let mut load = format!("Load: {}", load_text(info.load));
    if let Some(Clamped { requested, cap }) = clamped {
        load.push_str(&format!(
            " (asked for {requested}, capped at {cap} in Settings › Requests)"
        ));
    }
    let duration = match info.duration {
        Some(duration) => format!("Duration: {}", length_text(duration)),
        None => "Duration: until you stop it".into(),
    };
    let hosts = info.hosts();
    let hosts = format!(
        "{}: {}",
        if hosts.len() == 1 { "Host" } else { "Hosts" },
        hosts.join(", ")
    );
    vec![load.into(), duration.into(), hosts.into()]
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use domain::test_suite::{
        LoadModel,
        test_support::{load_endpoint, load_progress, load_test, request_ref},
    };

    use super::*;

    #[test]
    fn the_confirmation_lists_load_duration_and_hosts() {
        let suite = load_test(
            None,
            vec![
                load_endpoint(request_ref(), 1),
                load_endpoint(request_ref(), 1),
            ],
        );
        let progress = load_progress(suite.load().unwrap());
        let mut info = (*progress.info).clone();
        info.load = LoadModel::VirtualUsers(500);
        info.duration = Some(Duration::from_secs(90));
        info.endpoints[1].host = "api.example.com".into();
        let clamped = Some(Clamped {
            requested: 900,
            cap: 500,
        });
        assert_eq!(
            confirmation_lines(&info, clamped),
            [
                "Load: 500 virtual users (asked for 900, capped at 500 in Settings › Requests)",
                "Duration: 1 min 30 s",
                "Hosts: 127.0.0.1, api.example.com",
            ]
        );

        info.load = LoadModel::RequestsPerSecond(20);
        info.duration = None;
        info.endpoints[1].host = "127.0.0.1".into();
        assert_eq!(
            confirmation_lines(&info, None),
            [
                "Load: 20 requests per second",
                "Duration: until you stop it",
                "Host: 127.0.0.1",
            ]
        );
    }

    #[test]
    fn another_run_is_named() {
        assert_eq!(
            another_running_text(Some("Spike")),
            "Only one load test runs at a time. Stop “Spike” first."
        );
    }
}
