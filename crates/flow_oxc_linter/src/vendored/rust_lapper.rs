/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Minimal half-open interval set matching the `rust_lapper` API used by
//! `disable_directives.rs`.

pub trait SaturatingSub: Copy + Ord + Default + std::ops::Sub<Output = Self> {
    fn saturating_sub(self, rhs: Self) -> Self;
}

impl SaturatingSub for u32 {
    #[inline]
    fn saturating_sub(self, rhs: Self) -> Self {
        u32::saturating_sub(self, rhs)
    }
}

impl SaturatingSub for usize {
    #[inline]
    fn saturating_sub(self, rhs: Self) -> Self {
        usize::saturating_sub(self, rhs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interval<I, T> {
    pub start: I,
    pub stop: I,
    pub val: T,
}

#[derive(Debug, Clone)]
pub struct Lapper<I, T> {
    pub intervals: Vec<Interval<I, T>>,
    max_len: I,
}

impl<I: SaturatingSub, T: Eq> Lapper<I, T> {
    pub fn new(mut intervals: Vec<Interval<I, T>>) -> Self {
        intervals.sort_by_key(|iv| (iv.start, iv.stop));
        let mut max_len = I::default();
        for iv in &intervals {
            if iv.stop > iv.start {
                let len = iv.stop - iv.start;
                if len > max_len {
                    max_len = len;
                }
            }
        }
        Self { intervals, max_len }
    }

    pub fn insert(&mut self, elem: Interval<I, T>) {
        if elem.stop > elem.start {
            let len = elem.stop - elem.start;
            if len > self.max_len {
                self.max_len = len;
            }
        }
        let idx = self
            .intervals
            .partition_point(|iv| (iv.start, iv.stop) < (elem.start, elem.stop));
        self.intervals.insert(idx, elem);
    }

    /// Find all intervals overlapping the half-open query `[start, stop)`.
    pub fn find(&self, start: I, stop: I) -> impl Iterator<Item = &Interval<I, T>> {
        // An interval `[iv.start, iv.stop)` overlaps `[start, stop)` iff
        // `iv.start < stop && iv.stop > start`. Since `intervals` is sorted by
        // `start` and every interval has length at most `self.max_len`, any
        // interval with `iv.start < start.saturating_sub(self.max_len)` has
        // `iv.stop <= iv.start + self.max_len < start`, and any interval with
        // `iv.start >= stop` cannot overlap either.
        let end_idx = self.intervals.partition_point(|iv| iv.start < stop);
        let lower_bound = start.saturating_sub(self.max_len);
        let start_idx = self.intervals[..end_idx].partition_point(|iv| iv.start < lower_bound);
        self.intervals[start_idx..end_idx]
            .iter()
            .filter(move |iv| iv.stop > start)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Interval<I, T>> {
        self.intervals.iter()
    }
}
