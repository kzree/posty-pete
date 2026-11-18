//! Single-suite edits of a load test's load, duration, timeout and
//! thresholds.

use std::sync::Arc;

use crate::test_suite::{LoadModel, LoadTest, RunDuration, TestSuite, Thresholds};

/// Sets the load, with at least 1 user or request per second. Returns
/// `false`, changing (and copying) nothing, if it's not a load test or it's
/// the same.
pub fn set_load_model(suite: &mut Arc<TestSuite>, load: LoadModel) -> bool {
    let load = match load {
        LoadModel::VirtualUsers(users) => LoadModel::VirtualUsers(users.max(1)),
        LoadModel::RequestsPerSecond(rate) => LoadModel::RequestsPerSecond(rate.max(1)),
    };
    set_field(suite, load, |t| &t.load, |t| &mut t.load)
}

/// Sets how long the test runs, a fixed one at least 1 second; see
/// [`set_load_model`].
pub fn set_run_duration(suite: &mut Arc<TestSuite>, duration: RunDuration) -> bool {
    let duration = match duration {
        RunDuration::Fixed(secs) => RunDuration::Fixed(secs.max(1)),
        RunDuration::Indefinite => RunDuration::Indefinite,
    };
    set_field(suite, duration, |t| &t.duration, |t| &mut t.duration)
}

/// Sets each request's timeout; `None` (or 0) uses the Requests setting.
/// See [`set_load_model`].
pub fn set_load_timeout(suite: &mut Arc<TestSuite>, timeout_ms: Option<u32>) -> bool {
    let timeout_ms = timeout_ms.filter(|&ms| ms > 0);
    set_field(suite, timeout_ms, |t| &t.timeout_ms, |t| &mut t.timeout_ms)
}

/// Sets the test's thresholds; see [`set_load_model`].
pub fn set_load_thresholds(suite: &mut Arc<TestSuite>, thresholds: Thresholds) -> bool {
    set_field(suite, thresholds, |t| &t.thresholds, |t| &mut t.thresholds)
}

/// Stores `value` in the field `get`/`set` reach, copying the suite only if
/// it's a load test and the value differs.
fn set_field<T: PartialEq>(
    suite: &mut Arc<TestSuite>,
    value: T,
    get: impl Fn(&LoadTest) -> &T,
    set: impl FnOnce(&mut LoadTest) -> &mut T,
) -> bool {
    suite.load().is_some_and(|test| *get(test) != value)
        && Arc::make_mut(suite).load_mut().is_some_and(|test| {
            *set(test) = value;
            true
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_suite::{
        SuiteType,
        test_support::{empty_suite, load_endpoint, load_test, request_ref},
    };

    fn new_load_test() -> Arc<TestSuite> {
        Arc::new(load_test(None, vec![load_endpoint(request_ref(), 1)]))
    }

    fn test(suite: &TestSuite) -> &LoadTest {
        suite.load().unwrap()
    }

    #[test]
    fn load_and_duration_are_at_least_one() {
        let mut suite = new_load_test();
        assert!(set_load_model(&mut suite, LoadModel::RequestsPerSecond(0)));
        assert_eq!(test(&suite).load, LoadModel::RequestsPerSecond(1));
        assert!(set_load_model(&mut suite, LoadModel::VirtualUsers(25)));
        assert_eq!(test(&suite).load, LoadModel::VirtualUsers(25));

        assert!(set_run_duration(&mut suite, RunDuration::Fixed(0)));
        assert_eq!(test(&suite).duration, RunDuration::Fixed(1));
        assert!(set_run_duration(&mut suite, RunDuration::Indefinite));
        assert_eq!(test(&suite).duration, RunDuration::Indefinite);
        assert_eq!(test(&suite).endpoints.len(), 1);
    }

    #[test]
    fn zero_timeout_uses_the_setting() {
        let mut suite = new_load_test();
        assert!(set_load_timeout(&mut suite, Some(2_500)));
        assert_eq!(test(&suite).timeout_ms, Some(2_500));
        assert!(set_load_timeout(&mut suite, Some(0)));
        assert_eq!(test(&suite).timeout_ms, None);
    }

    #[test]
    fn thresholds_are_stored_as_given() {
        let mut suite = new_load_test();
        let thresholds = Thresholds {
            warning_ms: Some(500),
            danger_ms: Some(200),
        };
        assert!(set_load_thresholds(&mut suite, thresholds));
        assert_eq!(test(&suite).thresholds, thresholds);
    }

    #[test]
    fn no_ops_and_api_suites_dont_copy() {
        let mut suite = new_load_test();
        set_load_model(&mut suite, LoadModel::VirtualUsers(5));
        let before = suite.clone();
        assert!(!set_load_model(&mut suite, LoadModel::VirtualUsers(5)));
        assert!(!set_run_duration(&mut suite, RunDuration::default()));
        assert!(!set_load_timeout(&mut suite, Some(0)));
        assert!(!set_load_thresholds(&mut suite, Thresholds::default()));
        assert!(Arc::ptr_eq(&before, &suite));

        let mut api = Arc::new(empty_suite("Suite", None, SuiteType::Api));
        let before = api.clone();
        assert!(!set_load_model(&mut api, LoadModel::VirtualUsers(5)));
        assert!(!set_run_duration(&mut api, RunDuration::Indefinite));
        assert!(!set_load_timeout(&mut api, Some(10)));
        assert!(!set_load_thresholds(
            &mut api,
            Thresholds {
                warning_ms: Some(1),
                danger_ms: None,
            }
        ));
        assert!(Arc::ptr_eq(&before, &api));
    }
}
