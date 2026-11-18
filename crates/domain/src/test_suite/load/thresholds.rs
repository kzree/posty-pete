//! Rating latencies against a load test's warning and danger thresholds.

use std::time::Duration;

use uuid::Uuid;

use crate::test_suite::{LoadTest, Thresholds};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThresholdLevel {
    Warning,
    Danger,
}

impl Thresholds {
    /// `None` unless `value` is above the warning or danger threshold.
    pub fn level(&self, value: Duration) -> Option<ThresholdLevel> {
        let above = |ms: Option<u32>| ms.is_some_and(|ms| value > Duration::from_millis(ms.into()));
        if above(self.danger_ms) {
            Some(ThresholdLevel::Danger)
        } else if above(self.warning_ms) {
            Some(ThresholdLevel::Warning)
        } else {
            None
        }
    }

    /// Whether danger, when both are set, is at least warning.
    pub fn is_ordered(&self) -> bool {
        match (self.warning_ms, self.danger_ms) {
            (Some(warning), Some(danger)) => danger >= warning,
            _ => true,
        }
    }

    /// `self`'s thresholds, with `fallback`'s where `self` has none.
    pub fn or(self, fallback: Thresholds) -> Thresholds {
        Thresholds {
            warning_ms: self.warning_ms.or(fallback.warning_ms),
            danger_ms: self.danger_ms.or(fallback.danger_ms),
        }
    }
}

impl LoadTest {
    /// The endpoint's override on top of the test's thresholds; the test's
    /// for the total or an unknown endpoint.
    pub fn thresholds_for(&self, endpoint_id: Option<Uuid>) -> Thresholds {
        endpoint_id
            .and_then(|id| self.endpoints.iter().find(|e| e.id == id))
            .and_then(|endpoint| endpoint.thresholds)
            .map_or(self.thresholds, |own| own.or(self.thresholds))
    }
}
