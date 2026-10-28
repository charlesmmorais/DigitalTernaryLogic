//! Balanced-ternary values and multi-trit pin states.
//!
//! A trit takes one of three values: -1, 0 or +1. Like the binary simulator,
//! a pin may also be *disconnected* (high impedance), so every trit position
//! has four possible states.

use serde::{Deserialize, Serialize};

/// Maximum number of trits a single pin can carry.
pub const MAX_TRITS: u32 = 16;

/// One balanced trit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Trit {
    /// -1 (written `-`). Plays the role of binary "low"/false.
    Neg,
    /// 0 (written `0`).
    Zero,
    /// +1 (written `+`). Plays the role of binary "high"/true.
    Pos,
}

impl Trit {
    /// All trits, lowest first.
    pub const ALL: [Trit; 3] = [Trit::Neg, Trit::Zero, Trit::Pos];

    /// Numeric value: -1, 0 or 1.
    pub const fn value(self) -> i32 {
        match self {
            Trit::Neg => -1,
            Trit::Zero => 0,
            Trit::Pos => 1,
        }
    }

    /// Trit for a numeric value (the sign of `v`).
    pub const fn from_sign(v: i32) -> Trit {
        if v > 0 {
            Trit::Pos
        } else if v < 0 {
            Trit::Neg
        } else {
            Trit::Zero
        }
    }

    /// Next value in the cycle -1 → 0 → +1 → -1 (used by the UI toggles).
    pub const fn next(self) -> Trit {
        match self {
            Trit::Neg => Trit::Zero,
            Trit::Zero => Trit::Pos,
            Trit::Pos => Trit::Neg,
        }
    }

    /// Previous value in the cycle.
    pub const fn prev(self) -> Trit {
        match self {
            Trit::Neg => Trit::Pos,
            Trit::Zero => Trit::Neg,
            Trit::Pos => Trit::Zero,
        }
    }

    /// Display symbol: `-`, `0` or `+`.
    pub const fn symbol(self) -> char {
        match self {
            Trit::Neg => '-',
            Trit::Zero => '0',
            Trit::Pos => '+',
        }
    }
}

/// State of a pin carrying up to [`MAX_TRITS`] trits (trit 0 is the least
/// significant).
///
/// Packed in a `u64` as three 16-bit planes:
/// bits 0..16 mark `+1` trits, bits 16..32 mark `-1` trits and bits 32..48
/// mark disconnected trits. A trit with no flag set is `0`. The constructor
/// keeps the planes disjoint, so every gate is a couple of bitwise operations.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PinState(u64);

const PLANE: u64 = 0xFFFF;

impl PinState {
    /// Every trit disconnected.
    pub const DISCONNECTED: PinState = PinState(PLANE << 32);
    /// Every trit 0.
    pub const ZERO: PinState = PinState(0);
    /// A single `+1` trit.
    pub const POS: PinState = PinState(1);
    /// A single `-1` trit.
    pub const NEG: PinState = PinState(1 << 16);

    /// Builds a state from its planes, normalising overlaps
    /// (disconnected wins over a value, `-1` wins over `+1`).
    #[inline]
    pub const fn from_planes(pos: u16, neg: u16, z: u16) -> PinState {
        let neg = neg & !z;
        let pos = pos & !neg & !z;
        PinState(pos as u64 | (neg as u64) << 16 | (z as u64) << 32)
    }

    /// Plane of `+1` trits.
    #[inline]
    pub const fn pos(self) -> u16 {
        self.0 as u16
    }

    /// Plane of `-1` trits.
    #[inline]
    pub const fn neg(self) -> u16 {
        (self.0 >> 16) as u16
    }

    /// Plane of disconnected trits.
    #[inline]
    pub const fn z(self) -> u16 {
        (self.0 >> 32) as u16
    }

    /// A state with every trit of `width` set to `t`.
    pub const fn splat(t: Trit, width: u32) -> PinState {
        let m = mask(width);
        match t {
            Trit::Neg => PinState::from_planes(0, m, 0),
            Trit::Zero => PinState::ZERO,
            Trit::Pos => PinState::from_planes(m, 0, 0),
        }
    }

    /// A single trit.
    pub const fn single(t: Trit) -> PinState {
        PinState::splat(t, 1)
    }

    /// Trit at `index`, or `None` when that trit is disconnected.
    pub const fn trit(self, index: u32) -> Option<Trit> {
        if index >= MAX_TRITS || (self.z() >> index) & 1 == 1 {
            return None;
        }
        Some(self.trit_or_zero(index))
    }

    /// Trit at `index`, reading a disconnected trit as `0` (the way gates see it).
    #[inline]
    pub const fn trit_or_zero(self, index: u32) -> Trit {
        if index >= MAX_TRITS {
            Trit::Zero
        } else if (self.pos() >> index) & 1 == 1 {
            Trit::Pos
        } else if (self.neg() >> index) & 1 == 1 {
            Trit::Neg
        } else {
            Trit::Zero
        }
    }

    /// Copy with the trit at `index` replaced (and connected).
    #[must_use]
    pub const fn with_trit(self, index: u32, t: Trit) -> PinState {
        if index >= MAX_TRITS {
            return self;
        }
        let bit = 1u16 << index;
        let (mut pos, mut neg, z) = (self.pos() & !bit, self.neg() & !bit, self.z() & !bit);
        match t {
            Trit::Pos => pos |= bit,
            Trit::Neg => neg |= bit,
            Trit::Zero => {}
        }
        PinState::from_planes(pos, neg, z)
    }

    /// First trit (index 0), with disconnected read as `0`.
    #[inline]
    pub const fn first(self) -> Trit {
        self.trit_or_zero(0)
    }

    /// True when the first trit is `+1`: the ternary counterpart of "high".
    /// Enable, write, reset and clock inputs use this test.
    #[inline]
    pub const fn first_is_pos(self) -> bool {
        self.pos() & 1 == 1
    }

    /// True if any trit within `width` is disconnected.
    pub const fn any_disconnected(self, width: u32) -> bool {
        self.z() & mask(width) != 0
    }

    /// Balanced value of the first `width` trits (disconnected read as 0).
    pub const fn value(self, width: u32) -> i32 {
        let mut v: i32 = 0;
        let mut i = width;
        while i > 0 {
            i -= 1;
            v = v * 3 + self.trit_or_zero(i).value();
        }
        v
    }

    /// State holding `value` in `width` balanced trits. Values outside the
    /// representable range wrap around (like binary overflow).
    pub const fn from_value(value: i32, width: u32) -> PinState {
        let width = if width > MAX_TRITS { MAX_TRITS } else { width };
        let (mut pos, mut neg) = (0u16, 0u16);
        let mut v = value as i64;
        let mut i = 0;
        while i < width {
            let r = v.rem_euclid(3);
            if r == 1 {
                pos |= 1 << i;
                v -= 1;
            } else if r == 2 {
                neg |= 1 << i;
                v += 1;
            }
            v /= 3;
            i += 1;
        }
        PinState::from_planes(pos, neg, 0)
    }

    /// Index `0..3^width` for a memory address held in `width` trits:
    /// the balanced value shifted so that the lowest value maps to 0.
    pub const fn address(self, width: u32) -> usize {
        let offset = (pow3(width) - 1) / 2;
        (self.value(width) + offset as i32) as usize
    }

    /// Trits `offset..offset+count`, shifted down to index 0.
    pub const fn slice(self, offset: u32, count: u32) -> PinState {
        let m = mask(count);
        PinState::from_planes(
            (self.pos() >> offset) & m,
            (self.neg() >> offset) & m,
            (self.z() >> offset) & m,
        )
    }

    /// Joins `low` (its first `low_width` trits) with `high` above it.
    pub const fn concat(low: PinState, low_width: u32, high: PinState, high_width: u32) -> PinState {
        let lm = mask(low_width);
        let hm = mask(high_width);
        PinState::from_planes(
            (low.pos() & lm) | ((high.pos() & hm) << low_width),
            (low.neg() & lm) | ((high.neg() & hm) << low_width),
            (low.z() & lm) | ((high.z() & hm) << low_width),
        )
    }

    /// Compact 32-bit form (`+1` plane | `-1` plane << 16) used to store
    /// memory words. Disconnected trits are stored as 0.
    pub const fn to_word(self) -> u32 {
        self.pos() as u32 | (self.neg() as u32) << 16
    }

    /// Inverse of [`PinState::to_word`].
    pub const fn from_word(word: u32) -> PinState {
        PinState::from_planes(word as u16, (word >> 16) as u16, 0)
    }

    /// Restricts the state to its first `width` trits.
    pub const fn masked(self, width: u32) -> PinState {
        self.slice(0, width)
    }

    /// Resolves two drivers on the same wire. Disconnected trits always yield
    /// to the connected driver; where both drive a trit, the result is their
    /// `MAX` or `MIN`, picked by `prefer_max` (the simulator flips a coin, the
    /// way the binary simulator picks between OR and AND).
    pub const fn resolve(self, other: PinState, prefer_max: bool) -> PinState {
        let both = !self.z() & !other.z();
        let only_self = !self.z() & other.z();
        let only_other = self.z() & !other.z();
        let m = if prefer_max {
            gate::max(self, other)
        } else {
            gate::min(self, other)
        };
        PinState::from_planes(
            (m.pos() & both) | (self.pos() & only_self) | (other.pos() & only_other),
            (m.neg() & both) | (self.neg() & only_self) | (other.neg() & only_other),
            self.z() & other.z(),
        )
    }

    /// Trits from most to least significant, `?` for disconnected (e.g. `+0-`).
    pub fn to_trit_string(self, width: u32) -> String {
        (0..width.min(MAX_TRITS))
            .rev()
            .map(|i| self.trit(i).map_or('?', Trit::symbol))
            .collect()
    }
}

impl std::fmt::Debug for PinState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PinState({})", self.to_trit_string(MAX_TRITS))
    }
}

/// Bit mask covering the first `width` trits of a plane.
#[inline]
pub const fn mask(width: u32) -> u16 {
    if width >= 16 { u16::MAX } else { (1u16 << width) - 1 }
}

/// 3 raised to `n`.
pub const fn pow3(n: u32) -> u32 {
    let mut r = 1u32;
    let mut i = 0;
    while i < n {
        r *= 3;
        i += 1;
    }
    r
}

/// The basic ternary gates, applied trit by trit.
///
/// Disconnected inputs read as `0`. Outputs are always connected; callers mask
/// them to the pin width.
pub mod gate {
    use super::PinState;

    /// Trit-wise minimum (ternary AND).
    #[inline]
    pub const fn min(a: PinState, b: PinState) -> PinState {
        PinState::from_planes(a.pos() & b.pos(), a.neg() | b.neg(), 0)
    }

    /// Trit-wise maximum (ternary OR).
    #[inline]
    pub const fn max(a: PinState, b: PinState) -> PinState {
        PinState::from_planes(a.pos() | b.pos(), a.neg() & b.neg(), 0)
    }

    /// Standard ternary inverter (STI): `x → -x`.
    #[inline]
    pub const fn neg(a: PinState) -> PinState {
        PinState::from_planes(a.neg(), a.pos(), 0)
    }

    /// Positive threshold inverter: `+1 → -1`, otherwise `+1`.
    #[inline]
    pub const fn pti(a: PinState) -> PinState {
        PinState::from_planes(!a.pos(), a.pos(), 0)
    }

    /// Negative threshold inverter: `-1 → +1`, otherwise `-1`.
    #[inline]
    pub const fn nti(a: PinState) -> PinState {
        PinState::from_planes(a.neg(), !a.neg(), 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(v: i32) -> PinState {
        PinState::from_value(v, 1)
    }

    #[test]
    fn value_round_trip() {
        for width in 1..=9 {
            let half = (pow3(width) as i32 - 1) / 2;
            for v in -half..=half {
                let s = PinState::from_value(v, width);
                assert_eq!(s.value(width), v, "width {width}");
                assert_eq!(s.address(width), (v + half) as usize);
            }
        }
    }

    #[test]
    fn overflow_wraps() {
        // 3 trits hold -13..=13; 14 wraps to -13.
        assert_eq!(PinState::from_value(14, 3).value(3), -13);
    }

    #[test]
    fn gate_truth_tables() {
        for a in -1..=1 {
            assert_eq!(gate::neg(t(a)).value(1), -a);
            assert_eq!(gate::nti(t(a)).masked(1).value(1), if a == -1 { 1 } else { -1 });
            assert_eq!(gate::pti(t(a)).masked(1).value(1), if a == 1 { -1 } else { 1 });
            for b in -1..=1 {
                assert_eq!(gate::min(t(a), t(b)).value(1), a.min(b));
                assert_eq!(gate::max(t(a), t(b)).value(1), a.max(b));
            }
        }
    }

    #[test]
    fn disconnected_reads_as_zero() {
        let z = PinState::DISCONNECTED;
        assert_eq!(z.trit(0), None);
        assert_eq!(z.first(), Trit::Zero);
        assert_eq!(gate::neg(z).masked(1), PinState::ZERO);
    }

    #[test]
    fn resolve_prefers_connected_driver() {
        let a = PinState::from_value(1, 1);
        assert_eq!(a.resolve(PinState::DISCONNECTED, false).masked(1), a);
        assert_eq!(PinState::DISCONNECTED.resolve(a, true).masked(1), a);
        let b = PinState::from_value(-1, 1);
        assert_eq!(a.resolve(b, true).value(1), 1);
        assert_eq!(a.resolve(b, false).value(1), -1);
    }

    #[test]
    fn slice_and_concat() {
        let s = PinState::from_value(200, 6);
        let low = s.slice(0, 3);
        let high = s.slice(3, 3);
        assert_eq!(PinState::concat(low, 3, high, 3), s.masked(6));
        assert_eq!(high.value(3) * 27 + low.value(3), 200);
    }

    #[test]
    fn word_round_trip() {
        let s = PinState::from_value(-123, 12);
        assert_eq!(PinState::from_word(s.to_word()), s);
    }

    #[test]
    fn trit_string() {
        assert_eq!(PinState::from_value(8, 3).to_trit_string(3), "+0-");
    }
}
