// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-5 HIR-native range domain skeleton.
//!
//! This module owns the checked lattice and transfer functions for the
//! per-`ValueVersion` range facts stored in [`super::fact_layer::HirFactLayer`].
//! Facts carry an interval, difference constraints relative to other value
//! versions, and a divisibility/congruence member.
//!
//! The domain is a producer only in this slice. Consumers named in the
//! proof-consumption ledger (bounds-check elision, division/remainder strength
//! reduction, private-width narrowing, and array-size formulas) are follow-on
//! PE-5 work. No emitter reads these facts yet.

use super::fact_layer::ValueVersion;
use std::collections::BTreeMap;

/// Inclusive integer interval. `None` means that side is unbounded.
///
/// Every arithmetic helper returns `None` when the result cannot be represented
/// with sound `i64` bounds (for example `i64::MAX + 1`). Callers must treat
/// `None` as "no proof", never as "wrap to `i64::MIN`".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Interval {
    pub lower: Option<i64>,
    pub upper: Option<i64>,
}

impl Default for Interval {
    fn default() -> Self {
        Self::UNBOUNDED
    }
}

impl Interval {
    pub const UNBOUNDED: Self = Self {
        lower: None,
        upper: None,
    };

    pub const fn new(lower: Option<i64>, upper: Option<i64>) -> Self {
        Self { lower, upper }
    }

    pub const fn point(value: i64) -> Self {
        Self {
            lower: Some(value),
            upper: Some(value),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!((self.lower, self.upper), (Some(lower), Some(upper)) if lower > upper)
    }

    pub fn has_bound(&self) -> bool {
        self.lower.is_some() || self.upper.is_some()
    }

    pub fn is_fully_bounded(&self) -> bool {
        self.lower.is_some() && self.upper.is_some() && !self.is_empty()
    }

    pub fn contains(&self, value: i64) -> bool {
        if self.is_empty() {
            return false;
        }
        self.lower.is_none_or(|lower| value >= lower)
            && self.upper.is_none_or(|upper| value <= upper)
    }

    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let lower = max_lower(self.lower, other.lower);
        let upper = min_upper(self.upper, other.upper);
        let interval = Self { lower, upper };
        (!interval.is_empty()).then_some(interval)
    }

    /// Smallest interval covering both operands. Used for branch joins.
    pub fn hull(&self, other: &Self) -> Self {
        let lower = match (self.lower, other.lower) {
            (Some(left), Some(right)) => Some(left.min(right)),
            _ => None,
        };
        let upper = match (self.upper, other.upper) {
            (Some(left), Some(right)) => Some(left.max(right)),
            _ => None,
        };
        Self { lower, upper }
    }

    pub fn is_point(&self) -> Option<i64> {
        match (self.lower, self.upper) {
            (Some(lower), Some(upper)) if lower == upper => Some(lower),
            _ => None,
        }
    }

    pub fn add(&self, other: &Self) -> Option<Self> {
        let lower = match (self.lower, other.lower) {
            (Some(left), Some(right)) => Some(left.checked_add(right)?),
            _ => None,
        };
        let upper = match (self.upper, other.upper) {
            (Some(left), Some(right)) => Some(left.checked_add(right)?),
            _ => None,
        };
        Some(Self { lower, upper })
    }

    pub fn sub(&self, other: &Self) -> Option<Self> {
        let lower = match (self.lower, other.upper) {
            (Some(left), Some(right)) => Some(left.checked_sub(right)?),
            _ => None,
        };
        let upper = match (self.upper, other.lower) {
            (Some(left), Some(right)) => Some(left.checked_sub(right)?),
            _ => None,
        };
        Some(Self { lower, upper })
    }

    pub fn mul(&self, other: &Self) -> Option<Self> {
        if self.is_point() == Some(0) || other.is_point() == Some(0) {
            return Some(Self::point(0));
        }
        let (Some(a), Some(b), Some(c), Some(d)) =
            (self.lower, self.upper, other.lower, other.upper)
        else {
            return Some(Self::UNBOUNDED);
        };
        let products = [
            a.checked_mul(c)?,
            a.checked_mul(d)?,
            b.checked_mul(c)?,
            b.checked_mul(d)?,
        ];
        let lower = *products.iter().min()?;
        let upper = *products.iter().max()?;
        Some(Self {
            lower: Some(lower),
            upper: Some(upper),
        })
    }

    pub fn neg(&self) -> Option<Self> {
        let lower = match self.upper {
            Some(value) => Some(value.checked_neg()?),
            None => None,
        };
        let upper = match self.lower {
            Some(value) => Some(value.checked_neg()?),
            None => None,
        };
        Some(Self { lower, upper })
    }

    /// Integer quotient for a known nonzero divisor, truncating toward zero.
    pub fn div_const(&self, divisor: i64) -> Option<Self> {
        if divisor == 0 {
            return None;
        }
        if divisor == -1 {
            if self.contains(i64::MIN) {
                return None;
            }
            return self.neg();
        }
        if divisor > 0 {
            return Some(Self {
                lower: self.lower.map(|value| value / divisor),
                upper: self.upper.map(|value| value / divisor),
            });
        }
        let positive = divisor.checked_neg()?;
        let lower = match self.upper {
            Some(value) => Some((value / positive).checked_neg()?),
            None => None,
        };
        let upper = match self.lower {
            Some(value) => Some((value / positive).checked_neg()?),
            None => None,
        };
        Some(Self { lower, upper })
    }

    /// Signed remainder interval (LLVM `srem`: the result has the sign of the
    /// dividend and magnitude strictly below `|divisor|`).
    pub fn rem_const(&self, divisor: i64) -> Option<Self> {
        if divisor == 0 {
            return None;
        }
        if let (Some(lower), Some(upper)) = (self.lower, self.upper) {
            if lower == upper {
                return lower.checked_rem(divisor).map(Self::point);
            }
        }
        if divisor == -1 {
            return (!self.contains(i64::MIN)).then_some(Self::point(0));
        }
        let modulus = divisor.unsigned_abs();
        let bound = modulus.saturating_sub(1).min(i64::MAX as u64) as i64;
        remainder_range(self, modulus, bound)
    }

    /// Bitwise AND with a constant mask.
    pub fn bitand_const(&self, mask: i64) -> Option<Self> {
        if mask == 0 {
            return Some(Self::point(0));
        }
        if mask == -1 {
            return Some(*self);
        }
        if mask > 0 {
            let upper = if self.lower.is_some_and(|lower| lower >= 0) {
                self.upper.map_or(mask, |upper| upper.min(mask))
            } else {
                mask
            };
            return Some(Self {
                lower: Some(0),
                upper: Some(upper),
            });
        }
        if self.lower.is_some_and(|lower| lower >= 0) {
            return Some(Self {
                lower: Some(0),
                upper: None,
            });
        }
        Some(Self::UNBOUNDED)
    }

    /// Left shift by a known constant. Only nonnegative inputs whose shifted
    /// bounds fit in `i64` are given an interval; other inputs remain
    /// unbounded rather than assuming wrapping.
    pub fn shl_const(&self, shift: u32) -> Option<Self> {
        if shift == 0 {
            return Some(*self);
        }
        if shift >= 64 {
            return None;
        }
        let (Some(lower), Some(upper)) = (self.lower, self.upper) else {
            return Some(Self::UNBOUNDED);
        };
        if lower < 0 {
            return Some(Self::UNBOUNDED);
        }
        let limit = i64::MAX >> shift;
        if upper > limit {
            return None;
        }
        Some(Self {
            lower: Some(lower << shift),
            upper: Some(upper << shift),
        })
    }
}

fn remainder_range(interval: &Interval, modulus: u64, bound: i64) -> Option<Interval> {
    if interval.lower.is_some_and(|lower| lower >= 0) {
        return Some(nonnegative_remainder(interval, modulus, bound));
    }
    if interval.upper.is_some_and(|upper| upper <= 0) {
        return Some(nonpositive_remainder(interval, modulus, bound));
    }
    if let Some(inside) = inside_modulus(interval, modulus) {
        return Some(inside);
    }
    let lower = interval.lower.map_or(-bound, |lower| lower.max(-bound));
    let upper = interval.upper.map_or(bound, |upper| upper.min(bound));
    let result = Interval {
        lower: Some(lower),
        upper: Some(upper),
    };
    (!result.is_empty()).then_some(result)
}

fn nonnegative_remainder(interval: &Interval, modulus: u64, bound: i64) -> Interval {
    if interval
        .upper
        .is_some_and(|upper| (upper as i128) < modulus as i128)
    {
        return *interval;
    }
    Interval {
        lower: Some(0),
        upper: Some(interval.upper.map_or(bound, |upper| upper.min(bound))),
    }
}

fn nonpositive_remainder(interval: &Interval, modulus: u64, bound: i64) -> Interval {
    if interval
        .lower
        .is_some_and(|lower| (lower as i128) > -(modulus as i128))
    {
        return *interval;
    }
    Interval {
        lower: Some(interval.lower.map_or(-bound, |lower| lower.max(-bound))),
        upper: Some(0),
    }
}

fn inside_modulus(interval: &Interval, modulus: u64) -> Option<Interval> {
    let (Some(lower), Some(upper)) = (interval.lower, interval.upper) else {
        return None;
    };
    ((lower as i128) > -(modulus as i128) && (upper as i128) < modulus as i128).then_some(*interval)
}

fn max_lower(left: Option<i64>, right: Option<i64>) -> Option<i64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(bound), None) | (None, Some(bound)) => Some(bound),
        (None, None) => None,
    }
}

fn min_upper(left: Option<i64>, right: Option<i64>) -> Option<i64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(bound), None) | (None, Some(bound)) => Some(bound),
        (None, None) => None,
    }
}

/// Congruence `value ≡ residue (mod divisor)`, with canonical nonnegative
/// residue. A pure divisibility fact is `residue == 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Divisibility {
    pub divisor: u64,
    pub residue: u64,
}

impl Divisibility {
    pub fn new(divisor: u64, residue: u64) -> Option<Self> {
        if divisor < 2 {
            return None;
        }
        Some(Self {
            divisor,
            residue: residue % divisor,
        })
    }

    pub fn from_divisor(divisor: u64) -> Option<Self> {
        Self::new(divisor, 0)
    }

    pub fn is_divisible(&self) -> bool {
        self.residue == 0
    }

    /// Largest power-of-two congruence implied by this fact. A wrapping
    /// arithmetic step preserves congruences only for moduli dividing
    /// `2^64`, so this projection is the wrap-safe part of an arbitrary
    /// congruence.
    pub fn power_of_two_part(&self) -> Option<Self> {
        let exponent = self.divisor.trailing_zeros();
        if exponent == 0 {
            return None;
        }
        let divisor = 1u64 << exponent;
        Self::new(divisor, self.residue % divisor)
    }

    /// Minimum guaranteed exponent of two dividing the represented value.
    /// For `x ≡ 2 (mod 8)` this is 1 (every such `x` is even), while for
    /// `x ≡ 0 (mod 8)` it is 3.
    pub fn guaranteed_v2(&self) -> u32 {
        let divisor_v2 = self.divisor.trailing_zeros();
        if self.residue == 0 {
            divisor_v2
        } else {
            divisor_v2.min(self.residue.trailing_zeros())
        }
    }

    /// Congruence common to both branch outcomes. A join may only keep a
    /// modulus on which both residues agree.
    pub fn common_for_join(&self, other: &Self) -> Option<Self> {
        let divisor = gcd_u64(self.divisor, other.divisor);
        if divisor < 2 {
            return None;
        }
        let residue = self.residue % divisor;
        (residue == other.residue % divisor).then_some(Self { divisor, residue })
    }

    /// Congruence of a sum of two independently constrained values.
    pub fn add(&self, other: &Self) -> Option<Self> {
        let divisor = gcd_u64(self.divisor, other.divisor);
        if divisor < 2 {
            return None;
        }
        let modulus = divisor as u128;
        let residue =
            ((self.residue as u128 % modulus) + (other.residue as u128 % modulus)) % modulus;
        Some(Self {
            divisor,
            residue: residue as u64,
        })
    }

    /// Congruence of a difference of two independently constrained values.
    pub fn sub(&self, other: &Self) -> Option<Self> {
        let divisor = gcd_u64(self.divisor, other.divisor);
        if divisor < 2 {
            return None;
        }
        let modulus = divisor as u128;
        let left = self.residue as u128 % modulus;
        let right = other.residue as u128 % modulus;
        let residue = (left + modulus - right) % modulus;
        Some(Self {
            divisor,
            residue: residue as u64,
        })
    }

    /// Congruence of a product. Multiples of both divisors combine; when
    /// either residue is zero the product retains at least that divisor.
    pub fn mul(&self, other: &Self) -> Option<Self> {
        if self.residue == 0 && other.residue == 0 {
            let divisor = self.divisor.checked_mul(other.divisor)?;
            return Self::new(divisor, 0);
        }
        if self.residue == 0 {
            return Self::from_divisor(self.divisor);
        }
        if other.residue == 0 {
            return Self::from_divisor(other.divisor);
        }
        let divisor = gcd_u64(self.divisor, other.divisor);
        if divisor < 2 {
            return None;
        }
        let residue = ((self.residue as u128 * other.residue as u128) % divisor as u128) as u64;
        Self::new(divisor, residue)
    }

    pub fn add_const(&self, value: i64) -> Self {
        let modulus = self.divisor as i128;
        let residue = ((self.residue as i128) + (value as i128)).rem_euclid(modulus) as u64;
        Self {
            divisor: self.divisor,
            residue,
        }
    }

    pub fn multiply_const(&self, value: i64) -> Option<Self> {
        if value == 0 {
            return None;
        }
        let factor = value.unsigned_abs();
        let divisor = self.divisor.checked_mul(factor)?;
        let residue = ((self.residue as u128) * (factor as u128)) % (divisor as u128);
        Self::new(divisor, residue as u64)
    }

    pub fn negate(&self) -> Self {
        let residue = if self.residue == 0 {
            0
        } else {
            self.divisor - self.residue
        };
        Self {
            divisor: self.divisor,
            residue,
        }
    }

    /// If every value is multiplied by `divisor` exactly (no truncation),
    /// retain the division of a pure divisibility fact.
    pub fn divide_const(&self, divisor: i64) -> Option<Self> {
        if divisor == 0 {
            return None;
        }
        if divisor == 1 {
            return Some(*self);
        }
        if divisor == -1 {
            return Some(self.negate());
        }
        let factor = divisor.unsigned_abs();
        if self.residue == 0 && self.divisor % factor == 0 {
            Self::from_divisor(self.divisor / factor)
        } else {
            None
        }
    }

    /// `x % k` is congruent to `x` modulo `k`; intersect that with an existing
    /// congruence modulo `gcd(divisor, k)`.
    pub fn remainder_modulus(&self, modulus: u64) -> Option<Self> {
        if modulus < 2 {
            return None;
        }
        let divisor = gcd_u64(self.divisor, modulus);
        if divisor < 2 {
            return None;
        }
        Self::new(divisor, self.residue % divisor)
    }
}

fn gcd_u64(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn combine_additive_divisibility(
    left: Option<Divisibility>,
    right: Option<Divisibility>,
    no_overflow: bool,
) -> Option<Divisibility> {
    let (Some(left), Some(right)) = (left, right) else {
        return None;
    };
    if no_overflow {
        left.add(&right)
    } else {
        left.power_of_two_part()
            .zip(right.power_of_two_part())
            .and_then(|(left, right)| left.add(&right))
    }
}

fn wrap_safe_product(
    left: Option<Divisibility>,
    right: Option<Divisibility>,
) -> Option<Divisibility> {
    let left_v2 = left.map_or(0, |fact| fact.guaranteed_v2());
    let right_v2 = right.map_or(0, |fact| fact.guaranteed_v2());
    let exponent = left_v2.saturating_add(right_v2).min(63);
    (exponent > 0)
        .then(|| Divisibility::from_divisor(1u64 << exponent))
        .flatten()
}

fn wrap_safe_multiply_const(source: Option<Divisibility>, value: i64) -> Option<Divisibility> {
    if value == 0 {
        return None;
    }
    let value_v2 = value.unsigned_abs().trailing_zeros();
    let source_v2 = source.map_or(0, |fact| fact.guaranteed_v2());
    let exponent = source_v2.saturating_add(value_v2).min(63);
    (exponent > 0)
        .then(|| Divisibility::from_divisor(1u64 << exponent))
        .flatten()
}

/// Bounds on `self - other` for one related value version. Either side may be
/// unbounded; at least one side must be finite for the constraint to be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DifferenceConstraint {
    pub lower: Option<i64>,
    pub upper: Option<i64>,
}

impl DifferenceConstraint {
    pub fn exact(delta: i64) -> Self {
        Self {
            lower: Some(delta),
            upper: Some(delta),
        }
    }

    pub fn is_useful(&self) -> bool {
        if let (Some(lower), Some(upper)) = (self.lower, self.upper) {
            return lower <= upper;
        }
        self.lower.is_some() || self.upper.is_some()
    }

    /// Tighter conjunction of two constraints on the same difference.
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let constraint = Self {
            lower: max_lower(self.lower, other.lower),
            upper: min_upper(self.upper, other.upper),
        };
        constraint.is_useful().then_some(constraint)
    }

    /// Smallest constraint covering two branch outcomes.
    pub fn hull(&self, other: &Self) -> Option<Self> {
        let lower = match (self.lower, other.lower) {
            (Some(left), Some(right)) => Some(left.min(right)),
            _ => None,
        };
        let upper = match (self.upper, other.upper) {
            (Some(left), Some(right)) => Some(left.max(right)),
            _ => None,
        };
        let constraint = Self { lower, upper };
        constraint.is_useful().then_some(constraint)
    }

    pub fn translate(&self, delta: i64) -> Option<Self> {
        let lower = match self.lower {
            Some(value) => Some(value.checked_add(delta)?),
            None => None,
        };
        let upper = match self.upper {
            Some(value) => Some(value.checked_add(delta)?),
            None => None,
        };
        let constraint = Self { lower, upper };
        constraint.is_useful().then_some(constraint)
    }
}

/// Per-value range fact. The key in [`super::fact_layer::HirFactLayer::ranges`]
/// supplies the left-hand `ValueVersion`; each map entry in `differences`
/// names the right-hand `other` and constrains `self - other`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct RangeFact {
    pub interval: Interval,
    pub differences: BTreeMap<ValueVersion, DifferenceConstraint>,
    pub divisibility: Option<Divisibility>,
}

impl RangeFact {
    pub fn unknown() -> Self {
        Self::default()
    }

    pub fn from_interval(interval: Interval) -> Self {
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility: None,
        }
    }

    pub fn point(value: i64) -> Self {
        Self::from_interval(Interval::point(value))
    }

    pub fn is_unknown(&self) -> bool {
        !self.interval.has_bound() && self.differences.is_empty() && self.divisibility.is_none()
    }

    pub fn point_value(&self) -> Option<i64> {
        self.interval.is_point()
    }

    /// Record the sound relation `self - other == delta`.
    pub fn add_exact_difference(&mut self, other: ValueVersion, delta: i64) {
        self.add_difference(other, DifferenceConstraint::exact(delta));
    }

    pub fn add_difference(&mut self, other: ValueVersion, constraint: DifferenceConstraint) {
        if !constraint.is_useful() {
            return;
        }
        let merged = match self.differences.get(&other) {
            Some(existing) => existing.intersect(&constraint),
            None => Some(constraint),
        };
        match merged {
            Some(constraint) => {
                self.differences.insert(other, constraint);
            }
            None => {
                self.differences.remove(&other);
            }
        }
    }

    /// Shift every member by `delta` when the addition is provably
    /// representable. A finite interval overflow yields no range proof.
    pub fn translate_const(&self, delta: i64) -> Self {
        if delta == 0 {
            return self.clone();
        }
        let Some(interval) = self.interval.add(&Interval::point(delta)) else {
            return Self::unknown();
        };
        let no_overflow = self.interval.is_fully_bounded();
        let differences = if no_overflow {
            self.differences
                .iter()
                .filter_map(|(other, constraint)| {
                    constraint
                        .translate(delta)
                        .map(|constraint| (other.clone(), constraint))
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        let divisibility = if no_overflow {
            self.divisibility.map(|fact| fact.add_const(delta))
        } else {
            self.divisibility
                .and_then(|fact| fact.power_of_two_part())
                .map(|fact| fact.add_const(delta))
        };
        Self {
            interval,
            differences,
            divisibility,
        }
        .normalized()
    }

    pub fn add(&self, other: &Self) -> Self {
        if let Some(value) = self.point_value() {
            return other.translate_const(value);
        }
        if let Some(value) = other.point_value() {
            return self.translate_const(value);
        }
        let Some(interval) = self.interval.add(&other.interval) else {
            return Self::unknown();
        };
        let divisibility = combine_additive_divisibility(
            self.divisibility,
            other.divisibility,
            interval.is_fully_bounded(),
        );
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    pub fn sub(&self, other: &Self) -> Self {
        if let Some(value) = other.point_value() {
            return value
                .checked_neg()
                .map_or_else(Self::unknown, |delta| self.translate_const(delta));
        }
        if let Some(value) = self.point_value() {
            return other.neg().translate_const(value);
        }
        let Some(interval) = self.interval.sub(&other.interval) else {
            return Self::unknown();
        };
        let divisibility = match (self.divisibility, other.divisibility) {
            (Some(left), Some(right)) => {
                if interval.is_fully_bounded() {
                    left.sub(&right)
                } else {
                    left.power_of_two_part()
                        .zip(right.power_of_two_part())
                        .and_then(|(left, right)| left.sub(&right))
                }
            }
            _ => None,
        };
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    pub fn mul(&self, other: &Self) -> Self {
        if let Some(value) = self.point_value() {
            return other.multiply_const(value);
        }
        if let Some(value) = other.point_value() {
            return self.multiply_const(value);
        }
        let Some(interval) = self.interval.mul(&other.interval) else {
            return Self::unknown();
        };
        let divisibility = if interval.is_fully_bounded() {
            match (self.divisibility, other.divisibility) {
                (Some(left), Some(right)) => left.mul(&right),
                _ => None,
            }
        } else {
            wrap_safe_product(self.divisibility, other.divisibility)
        };
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    fn multiply_const(&self, value: i64) -> Self {
        if value == 0 {
            return Self::point(0);
        }
        if value == 1 {
            return self.clone();
        }
        if value == -1 {
            return self.neg();
        }
        let Some(interval) = self.interval.mul(&Interval::point(value)) else {
            return Self::unknown();
        };
        let divisibility = if interval.is_fully_bounded() {
            let derived = Divisibility::from_divisor(value.unsigned_abs());
            self.divisibility
                .and_then(|fact| fact.multiply_const(value))
                .or(derived)
        } else {
            wrap_safe_multiply_const(self.divisibility, value)
        };
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    pub fn neg(&self) -> Self {
        let Some(interval) = self.interval.neg() else {
            return Self::unknown();
        };
        let divisibility = if self.interval.is_fully_bounded() && interval.is_fully_bounded() {
            self.divisibility.map(|fact| fact.negate())
        } else {
            self.divisibility
                .and_then(|fact| fact.power_of_two_part())
                .map(|fact| fact.negate())
        };
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    pub fn div_const(&self, divisor: i64) -> Self {
        if divisor == 1 {
            return self.clone();
        }
        let Some(interval) = self.interval.div_const(divisor) else {
            return Self::unknown();
        };
        let divisibility = self
            .divisibility
            .and_then(|fact| fact.divide_const(divisor));
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    pub fn rem_const(&self, divisor: i64) -> Self {
        let Some(interval) = self.interval.rem_const(divisor) else {
            return Self::unknown();
        };
        let divisibility = self
            .divisibility
            .and_then(|fact| fact.remainder_modulus(divisor.unsigned_abs()));
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    pub fn bitand_const(&self, mask: i64) -> Self {
        let Some(interval) = self.interval.bitand_const(mask) else {
            return Self::unknown();
        };
        let divisibility = if mask == -1 {
            self.divisibility
        } else if mask == 0 {
            None
        } else {
            let trailing = mask.trailing_zeros();
            (trailing > 0)
                .then(|| Divisibility::from_divisor(1u64 << trailing))
                .flatten()
        };
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    pub fn shl_const(&self, shift: u32) -> Self {
        if shift == 0 {
            return self.clone();
        }
        let Some(interval) = self.interval.shl_const(shift) else {
            return Self::unknown();
        };
        let guaranteed_v2 = self.divisibility.map_or(0, |fact| fact.guaranteed_v2());
        let exponent = guaranteed_v2.saturating_add(shift).min(63);
        let divisibility = Divisibility::from_divisor(1u64 << exponent);
        Self {
            interval,
            differences: BTreeMap::new(),
            divisibility,
        }
        .normalized()
    }

    /// Branch join: hull the intervals, keep only congruences true in both
    /// branches, and keep only differences present in both branches.
    pub fn join(&self, other: &Self) -> Self {
        let interval = self.interval.hull(&other.interval);
        let divisibility = match (self.divisibility, other.divisibility) {
            (Some(left), Some(right)) => left.common_for_join(&right),
            _ => None,
        };
        let mut differences = BTreeMap::new();
        for (other_version, left) in &self.differences {
            if let Some(right) = other.differences.get(other_version) {
                if let Some(constraint) = left.hull(right) {
                    differences.insert(other_version.clone(), constraint);
                }
            }
        }
        Self {
            interval,
            differences,
            divisibility,
        }
        .normalized()
    }

    fn normalized(self) -> Self {
        if self.is_unknown() {
            Self::unknown()
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::fact_layer::ValueVersion;
    use crate::hir::ownership::HirValueKey;

    fn version(index: u32) -> ValueVersion {
        ValueVersion {
            value: HirValueKey::Let {
                statement: crate::hir::ids::NodeId(index),
                binding: 0,
            },
            generation: 0,
        }
    }

    #[test]
    fn interval_arithmetic_handles_negatives_and_overflow_boundaries() {
        let negative = Interval::point(-7);
        assert_eq!(negative.neg(), Some(Interval::point(7)));
        assert_eq!(
            Interval::new(Some(-10), Some(-2)).mul(&Interval::point(-3)),
            Some(Interval::new(Some(6), Some(30)))
        );
        assert_eq!(Interval::point(i64::MAX).add(&Interval::point(1)), None);
        assert_eq!(Interval::point(i64::MIN).neg(), None);
        assert_eq!(Interval::point(i64::MIN).div_const(-1), None);
        assert_eq!(Interval::point(i64::MIN).rem_const(-1), None);
    }

    #[test]
    fn signed_remainder_preserves_dividend_sign_and_remainder_bound() {
        assert_eq!(Interval::point(-9).rem_const(4), Some(Interval::point(-1)));
        assert_eq!(Interval::point(9).rem_const(-4), Some(Interval::point(1)));
        assert_eq!(
            Interval::UNBOUNDED.rem_const(8),
            Some(Interval::new(Some(-7), Some(7)))
        );
        assert_eq!(
            Interval::new(Some(10), Some(20)).rem_const(8),
            Some(Interval::new(Some(0), Some(7)))
        );
        assert_eq!(
            Interval::new(Some(-20), Some(-10)).rem_const(8),
            Some(Interval::new(Some(-7), Some(0)))
        );
        assert_eq!(
            Interval::new(Some(-5), Some(-1)).rem_const(8),
            Some(Interval::new(Some(-5), Some(-1)))
        );
        assert_eq!(Interval::UNBOUNDED.rem_const(1), Some(Interval::point(0)));
    }

    #[test]
    fn powers_of_two_produce_mask_ranges_and_divisibility() {
        assert_eq!(
            Interval::UNBOUNDED.bitand_const(7),
            Some(Interval::new(Some(0), Some(7)))
        );
        assert_eq!(
            Interval::new(Some(0), Some(4)).bitand_const(6),
            Some(Interval::new(Some(0), Some(4)))
        );

        let mut fact = RangeFact::unknown().shl_const(3);
        assert_eq!(fact.divisibility, Divisibility::from_divisor(8));
        assert_eq!(fact.interval, Interval::UNBOUNDED);

        let multiplied = RangeFact::unknown().mul(&RangeFact::point(4));
        assert_eq!(multiplied.divisibility, Divisibility::from_divisor(4));
        // Wrapping multiplication by 3 cannot preserve divisibility by 3;
        // only power-of-two factors survive a mod-2^64 step.
        assert_eq!(
            RangeFact::unknown().mul(&RangeFact::point(3)).divisibility,
            None
        );
        assert_eq!(
            RangeFact::unknown().mul(&RangeFact::point(6)).divisibility,
            Divisibility::from_divisor(2)
        );
        assert_eq!(
            Divisibility::new(12, 6).unwrap().power_of_two_part(),
            Divisibility::new(4, 2)
        );

        let masked = RangeFact::unknown().bitand_const(6);
        assert_eq!(masked.interval, Interval::new(Some(0), Some(6)));
        assert_eq!(masked.divisibility, Divisibility::from_divisor(2));
    }

    #[test]
    fn divisibility_combines_and_joins_soundly() {
        let four = Divisibility::from_divisor(4).unwrap();
        let six = Divisibility::from_divisor(6).unwrap();
        assert_eq!(four.mul(&six), Divisibility::from_divisor(24));
        assert_eq!(
            Divisibility::new(6, 2).unwrap().add_const(3),
            Divisibility::new(6, 5).unwrap()
        );
        assert_eq!(
            Divisibility::new(8, 0).unwrap().remainder_modulus(4),
            Divisibility::from_divisor(4)
        );
        assert_eq!(
            Divisibility::new(8, 0)
                .unwrap()
                .common_for_join(&Divisibility::new(4, 0).unwrap()),
            Divisibility::from_divisor(4)
        );
        assert_eq!(
            Divisibility::new(8, 0)
                .unwrap()
                .common_for_join(&Divisibility::new(4, 2).unwrap()),
            None
        );
    }

    #[test]
    fn range_fact_tracks_difference_and_join_lattice() {
        let source = version(1);
        let mut left = RangeFact::point(5);
        left.add_exact_difference(source.clone(), 2);
        let right = RangeFact::point(9);
        let joined = left.join(&right);
        assert_eq!(joined.interval, Interval::new(Some(5), Some(9)));
        assert!(joined.differences.is_empty());

        let strait = left.clone();
        let also_left = {
            let mut fact = RangeFact::point(7);
            fact.add_difference(
                source.clone(),
                DifferenceConstraint {
                    lower: Some(1),
                    upper: Some(3),
                },
            );
            fact
        };
        let kept = strait.join(&also_left);
        assert_eq!(
            kept.differences.get(&source),
            Some(&DifferenceConstraint {
                lower: Some(1),
                upper: Some(3),
            })
        );
    }
}
