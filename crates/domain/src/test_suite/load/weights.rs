//! Picking endpoints by weight.

/// Smooth weighted round-robin: deterministic, interleaved, and exact over
/// every full cycle of the total weight.
#[derive(Debug)]
pub(super) struct WeightedPicker {
    weights: Vec<i64>,
    current: Vec<i64>,
    total: i64,
}

impl WeightedPicker {
    /// `weights` must not be empty; a weight of 0 counts as 1.
    pub(super) fn new(weights: impl IntoIterator<Item = u32>) -> Self {
        let weights: Vec<i64> = weights.into_iter().map(|w| w.max(1).into()).collect();
        assert!(!weights.is_empty(), "no endpoints to pick from");
        Self {
            current: vec![0; weights.len()],
            total: weights.iter().sum(),
            weights,
        }
    }

    /// The next endpoint's index.
    pub(super) fn pick(&mut self) -> usize {
        let mut best = 0;
        for (i, weight) in self.weights.iter().enumerate() {
            self.current[i] += weight;
            if self.current[i] > self.current[best] {
                best = i;
            }
        }
        self.current[best] -= self.total;
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(picker: &mut WeightedPicker, endpoints: usize, picks: usize) -> Vec<usize> {
        let mut counts = vec![0; endpoints];
        for _ in 0..picks {
            counts[picker.pick()] += 1;
        }
        counts
    }

    #[test]
    fn each_cycle_matches_the_weights_exactly() {
        let mut picker = WeightedPicker::new([3, 1, 2]);
        assert_eq!(counts(&mut picker, 3, 6), [3, 1, 2]);
        assert_eq!(counts(&mut picker, 3, 600), [300, 100, 200]);
    }

    #[test]
    fn picks_are_interleaved() {
        let mut picker = WeightedPicker::new([2, 1]);
        let picks: Vec<usize> = (0..6).map(|_| picker.pick()).collect();
        assert_eq!(picks, [0, 1, 0, 0, 1, 0]);
    }

    #[test]
    fn zero_weights_count_as_one() {
        let mut picker = WeightedPicker::new([0, 1]);
        assert_eq!(counts(&mut picker, 2, 10), [5, 5]);
    }
}
