//! Pure game logic: seeds in, outcomes out. No I/O and no randomness of its own.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod baccarat;
pub mod buffalo;
pub mod coinflip;
pub mod crash;
pub mod dice;
pub mod drawing;
pub mod fair;
pub mod fortune;
pub mod money;
pub mod slot1;
pub mod slot2;
