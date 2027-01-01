//! Crash: where a climbing multiplier stops.

use crate::fair::Stream;

pub const MAX_HUNDREDTHS: u32 = 10_000;

/// The point of a round that crashes at once, before anyone can cash out.
pub const INSTANT: u32 = 100;

/// The crash point in hundredths. Cashing out at or below it wins, except
/// that nobody can cash out of a round at [`INSTANT`].
pub fn point(s: &mut Stream) -> u32 {
    from_draw(s.next_u32())
}

/// `97 * 2^32 / (2^32 - draw)`, so a share `0.97 / x` of draws reaches `x`.
fn from_draw(draw: u32) -> u32 {
    const RANGE: u64 = 1 << 32;
    let hundredths = 97 * RANGE / (RANGE - draw as u64);
    hundredths.clamp(INSTANT as u64, MAX_HUNDREDTHS as u64) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: u64 = 1 << 32;

    /// How many of the 2^32 draws reach `target`. Points never fall as the
    /// draw rises, so the first one that reaches it can be searched for.
    fn draws_reaching(target: u32) -> u64 {
        let (mut low, mut high) = (0, RANGE);
        while low < high {
            let mid = (low + high) / 2;
            if from_draw(mid as u32) >= target {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        RANGE - low
    }

    #[test]
    fn every_target_returns_97_percent() {
        for target in [101, 150, 200, 1_000, 5_000, MAX_HUNDREDTHS] {
            let returned = draws_reaching(target) as f64 / RANGE as f64 * target as f64 / 100.0;
            assert!((returned - 0.97).abs() < 1e-6, "{target}: {returned}");
        }
    }

    #[test]
    fn ends_of_the_range() {
        assert_eq!(from_draw(0), INSTANT);
        assert_eq!(from_draw(u32::MAX), MAX_HUNDREDTHS);
        let lowest = (RANGE - draws_reaching(101)) as u32;
        assert_eq!(from_draw(lowest), 101);
        assert_eq!(from_draw(lowest - 1), INSTANT);
    }
}
