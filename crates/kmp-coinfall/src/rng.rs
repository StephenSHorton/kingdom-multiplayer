//! The host's seeded RNG for drafts (never UnityEngine.Random). xorshift64*; the whole state
//! is one u64, so the sidecar can store and restore the exact position.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        // splitmix64 once, so nearby seeds start far apart; never a zero state.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Rng { state: if z == 0 { 1 } else { z } }
    }

    /// The full position, for the sidecar.
    pub fn state(&self) -> u64 {
        self.state
    }

    /// Restores a position from [`Rng::state`].
    pub fn from_state(state: u64) -> Rng {
        Rng { state: if state == 0 { 1 } else { state } }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in [0, n). `n` must be > 0.
    pub fn below(&mut self, n: usize) -> usize {
        assert!(n > 0, "Rng::below(0)");
        // Lemire's multiply-shift; the tiny bias is irrelevant at these sizes.
        ((self.next_u64() as u128 * n as u128) >> 64) as usize
    }

    /// An index chosen with probability proportional to `weights[i]`; None if all are 0.
    pub fn weighted(&mut self, weights: &[u32]) -> Option<usize> {
        let total: u64 = weights.iter().map(|w| *w as u64).sum();
        if total == 0 {
            return None;
        }
        let mut r = ((self.next_u64() as u128 * total as u128) >> 64) as u64;
        for (i, w) in weights.iter().enumerate() {
            if r < *w as u64 {
                return Some(i);
            }
            r -= *w as u64;
        }
        unreachable!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_restorable() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        let xs: Vec<u64> = (0..5).map(|_| a.next_u64()).collect();
        let ys: Vec<u64> = (0..5).map(|_| b.next_u64()).collect();
        assert_eq!(xs, ys);
        let mut c = Rng::from_state(a.state());
        assert_eq!(a.next_u64(), c.next_u64());
        assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
    }

    #[test]
    fn ranges_and_weights() {
        let mut r = Rng::new(3);
        let mut hist = [0u32; 3];
        for _ in 0..30_000 {
            let f = r.f64();
            assert!((0.0..1.0).contains(&f));
            hist[r.below(3)] += 1;
        }
        assert!(hist.iter().all(|h| (9_000..11_000).contains(h)), "{hist:?}");
        let mut w = [0u32; 3];
        for _ in 0..30_000 {
            w[r.weighted(&[1, 0, 2]).unwrap()] += 1;
        }
        assert_eq!(w[1], 0);
        assert!((9_000..11_000).contains(&w[0]) && (19_000..21_000).contains(&w[2]), "{w:?}");
        assert_eq!(r.weighted(&[0, 0]), None);
    }
}
