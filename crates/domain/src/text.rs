//! Text shared across features.

/// "1 request", "42 requests".
pub fn count_text(count: u64, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_pick_singular_or_plural() {
        assert_eq!(count_text(0, "request", "requests"), "0 requests");
        assert_eq!(count_text(1, "request", "requests"), "1 request");
        assert_eq!(count_text(42, "request", "requests"), "42 requests");
    }
}
