//! Integer payout arithmetic. Multipliers are total return in hundredths of
//! the bet, so `100` gives the stake back.

/// Amount returned for a bet, rounded down. `None` if it does not fit in a u64.
pub fn payout(bet: u64, hundredths: u32) -> Option<u64> {
    u64::try_from(bet as u128 * hundredths as u128 / 100).ok()
}

/// Largest bet whose maximum payout the unlocked vault can cover, rounded
/// down. A game that can never pay (`max_hundredths == 0`) takes no bets.
pub fn max_bet(unlocked_vault: u64, max_hundredths: u32) -> u64 {
    (unlocked_vault as u128 * 100)
        .checked_div(max_hundredths as u128)
        .map_or(0, |bet| u64::try_from(bet).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_edges() {
        assert_eq!(payout(1_000_000, 195), Some(1_950_000));
        assert_eq!(payout(1, 195), Some(1));
        assert_eq!(payout(u64::MAX, 100), Some(u64::MAX));
        assert_eq!(payout(u64::MAX, 200), None);
        assert_eq!(max_bet(1_000_000, 250_000), 400);
        assert_eq!(max_bet(10, 250_000), 0);
    }
}
