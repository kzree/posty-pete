//! Text shared by API suites and load tests: capped values, durations and
//! loads.

use std::time::Duration;

use super::LoadModel;
use crate::text::count_text;

/// Longest `expected` or `actual` text, in characters.
pub const MAX_RESULT_CHARS: usize = 200;

pub(crate) fn cap(text: &str) -> String {
    match text.char_indices().nth(MAX_RESULT_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// E.g. "84 ms", "2.4 s", "1 min 5 s".
pub fn duration_text(duration: Duration) -> String {
    let ms = duration.as_millis();
    match ms {
        0..1_000 => format!("{ms} ms"),
        1_000..60_000 => format!("{:.1} s", duration.as_secs_f64()),
        _ => minutes_text(duration.as_secs()),
    }
}

/// A run's length: "45 s", "2 min", "1 min 30 s".
pub fn length_text(duration: Duration) -> String {
    let secs = duration.as_secs();
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        _ => minutes_text(secs),
    }
}

fn minutes_text(secs: u64) -> String {
    format!("{} min {} s", secs / 60, secs % 60)
}

/// A running clock: "0:05", "12:30", "1:02:03".
pub fn clock_text(duration: Duration) -> String {
    let secs = duration.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "50 virtual users", "1 request per second".
pub fn load_text(load: LoadModel) -> String {
    let (count, one, many) = match load {
        LoadModel::VirtualUsers(n) => (n, "virtual user", "virtual users"),
        LoadModel::RequestsPerSecond(n) => (n, "request per second", "requests per second"),
    };
    count_text(count.into(), one, many)
}

/// "virtual users" or "req/s"; with `short`, "users" for virtual users.
pub fn load_unit(load: LoadModel, short: bool) -> &'static str {
    match load {
        LoadModel::VirtualUsers(_) if short => "users",
        LoadModel::VirtualUsers(_) => "virtual users",
        LoadModel::RequestsPerSecond(_) => "req/s",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn long_texts_are_capped() {
        assert_eq!(cap("short"), "short");
        let capped = cap(&"é".repeat(MAX_RESULT_CHARS + 5));
        assert_eq!(capped, format!("{}…", "é".repeat(MAX_RESULT_CHARS)));
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(Duration::from_millis(84)), "84 ms");
        assert_eq!(duration_text(Duration::from_millis(2_440)), "2.4 s");
        assert_eq!(duration_text(secs(65)), "1 min 5 s");
        assert_eq!(duration_text(secs(120)), "2 min 0 s");
        assert_eq!(length_text(secs(45)), "45 s");
        assert_eq!(length_text(secs(120)), "2 min");
        assert_eq!(length_text(secs(90)), "1 min 30 s");
        assert_eq!(clock_text(Duration::from_millis(5_900)), "0:05");
        assert_eq!(clock_text(secs(750)), "12:30");
        assert_eq!(clock_text(secs(3_723)), "1:02:03");
    }

    #[test]
    fn loads_read_naturally() {
        assert_eq!(load_text(LoadModel::VirtualUsers(1)), "1 virtual user");
        assert_eq!(load_text(LoadModel::VirtualUsers(50)), "50 virtual users");
        assert_eq!(
            load_text(LoadModel::RequestsPerSecond(1)),
            "1 request per second"
        );
        assert_eq!(
            load_text(LoadModel::RequestsPerSecond(200)),
            "200 requests per second"
        );
        assert_eq!(
            load_unit(LoadModel::VirtualUsers(5), false),
            "virtual users"
        );
        assert_eq!(load_unit(LoadModel::VirtualUsers(5), true), "users");
        assert_eq!(load_unit(LoadModel::RequestsPerSecond(5), true), "req/s");
    }
}
