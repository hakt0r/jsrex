//! T-shirt sizes: one vocabulary for the CLI scheduler and the `--below` filter.
//!
//! A size is a claim on the machine, expressed in `xxs` workers. The scheduler's
//! capacity is `--jobs`, so the default size keeps every core busy while an `xl`
//! file runs alone on any machine with fewer than 32 cores.

/// Every size, smallest first. The CLI builds its `--below` enum from this.
pub const SIZE_NAMES: [&str; 6] = ["xxs", "xs", "s", "m", "l", "xl"];

/// How much of the machine one test file claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TestSize {
    Xxs = 0,
    Xs = 1,
    S = 2,
    M = 3,
    L = 4,
    Xl = 5,
}

impl TestSize {
    pub const DEFAULT: Self = Self::Xxs;

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "xxs" => Some(Self::Xxs),
            "xs" => Some(Self::Xs),
            "s" => Some(Self::S),
            "m" => Some(Self::M),
            "l" => Some(Self::L),
            "xl" => Some(Self::Xl),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        SIZE_NAMES[self as usize]
    }

    /// Scheduler slots: `xxs` is one, each step doubles.
    pub fn slots(self) -> usize {
        1 << self as usize
    }

    /// The effective size once `--below` hides everything heavier.
    pub fn capped(self, ceiling: Option<Self>) -> Self {
        ceiling.map_or(self, |ceiling| self.min(ceiling))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [TestSize; 6] = [
        TestSize::Xxs,
        TestSize::Xs,
        TestSize::S,
        TestSize::M,
        TestSize::L,
        TestSize::Xl,
    ];

    #[test]
    fn parses_every_name_and_rejects_anything_else() {
        for (name, size) in SIZE_NAMES.iter().zip(ALL) {
            assert_eq!(TestSize::parse(name), Some(size));
            assert_eq!(size.as_str(), *name);
        }
        assert_eq!(TestSize::parse("XXL"), None);
        assert_eq!(TestSize::parse(""), None);
    }

    #[test]
    fn slots_double_per_step() {
        let slots: Vec<usize> = ALL.iter().map(|size| size.slots()).collect();
        assert_eq!(slots, [1, 2, 4, 8, 16, 32]);
    }

    #[test]
    fn capping_never_increases_a_size() {
        assert_eq!(TestSize::Xl.capped(Some(TestSize::M)), TestSize::M);
        assert_eq!(TestSize::S.capped(Some(TestSize::M)), TestSize::S);
        assert_eq!(TestSize::Xl.capped(None), TestSize::Xl);
    }
}
