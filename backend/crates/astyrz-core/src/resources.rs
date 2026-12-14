//! Resource quantities.
//!
//! Integers only. Every byte count in the system is `Bytes`; every CPU quantity is
//! `Millicores`. Nothing here may be an `f64` — rounding errors on a hosting invoice or a
//! quota check are unacceptable.

use serde::{Deserialize, Serialize};

pub const MIB: u64 = 1_048_576;
pub const GIB: u64 = 1_073_741_824;

#[inline]
pub fn mib_to_bytes(mib: u32) -> u64 {
    u64::from(mib) * MIB
}

#[inline]
pub fn bytes_to_mib(bytes: u64) -> u32 {
    (bytes / MIB).min(u64::from(u32::MAX)) as u32
}

/// A byte quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Bytes(pub u64);

impl Bytes {
    pub const ZERO: Bytes = Bytes(0);

    pub fn gib(self) -> u64 {
        self.0 / GIB
    }
    pub fn mib(self) -> u64 {
        self.0 / MIB
    }
    pub fn saturating_add(self, other: Bytes) -> Bytes {
        Bytes(self.0.saturating_add(other.0))
    }
}

impl std::fmt::Display for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Something divided into a used part and a total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub used: Bytes,
    pub total: Bytes,
}

impl Allocation {
    pub fn new(used: Bytes, total: Bytes) -> Self {
        Self { used, total }
    }

    pub fn available(self) -> Bytes {
        Bytes(self.total.0.saturating_sub(self.used.0))
    }

    /// Integer percentage in `0..=100`, rounded half up.
    ///
    /// `0` when `total` is zero (never a division by zero), `100` when used exceeds total
    /// (overcommit), never more than 100.
    pub fn percent(self) -> u8 {
        if self.total.0 == 0 {
            return 0;
        }
        let scaled = (u128::from(self.used.0) * 200) / u128::from(self.total.0);
        let pct = ((scaled + 1) / 2).min(100);
        pct as u8
    }
}

/// CPU quantity in thousandths of a core. 1500 = 1.5 cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Millicores(pub u32);

impl Millicores {
    pub fn from_cores(cores: u16) -> Self {
        Millicores(u32::from(cores) * 1000)
    }
    /// Percentage of `total` cores, 0..=100.
    pub fn percent_of(self, total_cores: u16) -> u8 {
        if total_cores == 0 {
            return 0;
        }
        let total = u128::from(total_cores) * 1000;
        let scaled = (u128::from(self.0) * 200) / total;
        ((scaled + 1) / 2).min(100) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mib_conversion_matches_live_schema() {
        // 128000 MiB, exactly what the live `servers.memory` holds for the 128 GB plans.
        assert_eq!(mib_to_bytes(128_000), 134_217_728_000);
        assert_eq!(mib_to_bytes(0), 0);
        assert_eq!(bytes_to_mib(134_217_728_000), 128_000);
    }

    #[test]
    fn percent_rounds_half_up() {
        assert_eq!(Allocation::new(Bytes(0), Bytes(100)).percent(), 0);
        assert_eq!(Allocation::new(Bytes(48), Bytes(100)).percent(), 48);
        assert_eq!(Allocation::new(Bytes(1), Bytes(200)).percent(), 1); // 0.5 -> 1
        assert_eq!(Allocation::new(Bytes(100), Bytes(100)).percent(), 100);
    }

    #[test]
    fn percent_saturates_on_overcommit() {
        assert_eq!(Allocation::new(Bytes(300), Bytes(100)).percent(), 100);
    }

    #[test]
    fn zero_total_does_not_divide_by_zero() {
        assert_eq!(Allocation::new(Bytes(5), Bytes(0)).percent(), 0);
    }

    #[test]
    fn available_never_underflows() {
        assert_eq!(
            Allocation::new(Bytes(300), Bytes(100)).available(),
            Bytes(0)
        );
        assert_eq!(
            Allocation::new(Bytes(30), Bytes(100)).available(),
            Bytes(70)
        );
    }

    #[test]
    fn millicores() {
        assert_eq!(Millicores::from_cores(4), Millicores(4000));
        assert_eq!(Millicores::from_cores(0), Millicores(0));
        assert_eq!(Millicores(1250).percent_of(20), 6); // 1.25/20 = 6.25% -> 6
    }
}
