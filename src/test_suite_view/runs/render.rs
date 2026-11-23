use domain::test_suite::{RunHeadline, RunOutcome, RunRecordSummary, TestRunListing};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    tab::TabBar,
    v_flex,
};

use super::{
    Listing, LoadedRun, OpenedRun, PastProgress, PastRun, SuiteTab, listing_duration, outcome_look,
    outcome_word, started_label_now,
};
use crate::{
    settings::AppSettings,
    test_suite_view::{TestSuiteView, load::live::rate_text, run::tally_text},
};

impl TestSuiteView {
    pub(in crate::test_suite_view) fn render_suite_tabs(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let suite_type = self.body.suite_type();
        let selected = SuiteTab::ALL
            .iter()
            .position(|tab| *tab == self.runs.tab)
            .unwrap_or(0);
        TabBar::new("test-suite-tabs")
            .px_4()
            .underline()
            .small()
            .selected_index(selected)
            .on_click(cx.listener(|this, ix: &usize, _, cx| this.show_tab(SuiteTab::ALL[*ix], cx)))
            .children(SuiteTab::ALL.map(|tab| tab.label(suite_type)))
    }

    pub(in crate::test_suite_view) fn render_runs(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.runs.opened {
            Some(opened) => self.render_past_run(opened, cx),
            None => self.render_runs_list(cx),
        }
    }

    fn render_runs_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let content = match &self.runs.listing {
            Listing::NotLoaded | Listing::Loading => message("Loading runs…", cx),
            Listing::Failed => h_flex()
                .gap_2()
                .child(message("Couldn't load the runs.", cx))
                .child(
                    Button::new("test-suite-retry-runs")
                        .outline()
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.retry_runs(cx))),
                )
                .into_any_element(),
            Listing::Loaded(runs) if runs.is_empty() => {
                message("No runs yet. Finished runs of this suite show up here.", cx)
            }
            Listing::Loaded(runs) => v_flex()
                .id("test-suite-runs")
                .role(Role::List)
                .aria_label("Runs")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .children(
                    runs.iter()
                        .enumerate()
                        .map(|(index, run)| run_row(index, run, cx)),
                )
                .into_any_element(),
        };
        let days = AppSettings::get(cx).history.retention_days();
        v_flex()
            .flex_1()
            .min_h_0()
            .px_4()
            .pt_2()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(retention_note(days)),
            )
            .child(content)
            .into_any_element()
    }

    /// The opened run's body, as its suite type shows runs.
    fn render_past_body(&self, loaded: &LoadedRun, cx: &mut Context<Self>) -> AnyElement {
        match (&loaded.record.summary, &loaded.progress, self.body.api()) {
            (RunRecordSummary::Api(api), PastProgress::Api(past), Some(page)) => {
                self.render_api_past_run(&loaded.record, api, past, page, cx)
            }
            (_, PastProgress::Load(progress), _) => self.render_load_past_run(progress, cx),
            _ => message("Couldn't load the run.", cx),
        }
    }

    fn render_past_run(&self, opened: &OpenedRun, cx: &mut Context<Self>) -> AnyElement {
        let back = Button::new("test-suite-all-runs")
            .ghost()
            .small()
            .icon(IconName::ChevronLeft)
            .label("All runs")
            .on_click(cx.listener(|this, _, _, cx| this.close_run(cx)));
        let (title, content) = match &opened.run {
            PastRun::Loading => (None, message("Loading the run…", cx)),
            PastRun::Missing => (None, message("This run is no longer in history.", cx)),
            PastRun::Failed => (None, message("Couldn't load the run.", cx)),
            PastRun::Loaded(loaded) => (
                Some(SharedString::from(format!(
                    "Run from {}",
                    started_label_now(loaded.record.started_at)
                ))),
                self.render_past_body(loaded, cx),
            ),
        };
        v_flex()
            .id("test-suite-past-run")
            .role(Role::Group)
            .aria_label("Past run")
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .px_4()
                    .pt_2()
                    .pb_2()
                    .gap_2()
                    .child(back)
                    .children(title.map(|title| {
                        div()
                            .id("test-suite-past-run-heading")
                            .role(Role::Heading)
                            .aria_level(2)
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_semibold()
                            .child(title)
                    })),
            )
            .child(content)
            .into_any_element()
    }
}

fn retention_note(days: u32) -> String {
    match days {
        1 => "Runs are kept for 1 day, like history.".into(),
        days => format!("Runs are kept for {days} days, like history."),
    }
}

fn message(text: &'static str, cx: &App) -> AnyElement {
    div()
        .py_2()
        .px_4()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

fn headline_text(headline: RunHeadline, cx: &App) -> AnyElement {
    match headline {
        RunHeadline::Api(tally) => tally_text(tally, cx).into_any_element(),
        RunHeadline::Load {
            requests,
            requests_per_second,
        } => {
            let requests = match requests {
                1 => "1 request".into(),
                n => format!("{n} requests"),
            };
            div()
                .text_color(cx.theme().muted_foreground)
                .child(format!(
                    "{requests} · {} req/s",
                    rate_text(requests_per_second)
                ))
                .into_any_element()
        }
    }
}

fn run_row(index: usize, run: &TestRunListing, cx: &mut Context<TestSuiteView>) -> AnyElement {
    let (radius, hover, muted) = {
        let theme = cx.theme();
        (theme.radius, theme.list_hover, theme.muted_foreground)
    };
    let (icon, color) = outcome_look(run.outcome, cx);
    let word = outcome_word(run.outcome);
    let started = started_label_now(run.started_at);
    let id = run.id;
    h_flex()
        .id(("test-suite-run", index))
        .role(Role::ListItem)
        .aria_label(SharedString::from(format!("{word}, {started}")))
        .gap_3()
        .px_2()
        .py_1p5()
        .text_sm()
        .rounded(radius)
        .hover(move |style| style.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| this.open_run(id, cx)))
        .child(
            h_flex()
                .w(px(112.))
                .flex_none()
                .gap_1p5()
                .text_color(color)
                .child(Icon::new(icon).xsmall())
                .child(word),
        )
        .child(div().flex_1().min_w_0().truncate().child(started))
        .children(
            run.headline
                .filter(|_| run.outcome != RunOutcome::Error)
                .map(|headline| headline_text(headline, cx)),
        )
        .child(
            div()
                .w(px(80.))
                .flex_none()
                .text_right()
                .text_color(muted)
                .child(listing_duration(run)),
        )
        .into_any_element()
}
