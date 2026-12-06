//! Per-row range-minimum table for the CPU Hi-Z grid.
//!
//! An occlusion test asks whether every texel of a rectangle is farther than a threshold, i.e.
//! whether the rectangle's minimum exceeds it. Scanning a large rectangle reads up to the whole
//! grid per test. This table keeps, for every row, the minimum of each power-of-two run of
//! texels, so a row's range minimum is two lookups (`min` is idempotent, so the runs may overlap)
//! and a rectangle costs two lookups per row. The answer is exact, not a conservative bound.

/// Range minima of each row of a `width` x `height` grid. `NaN` texels are stored as
/// `-inf`, so a range containing one never compares greater than a threshold.
#[derive(Debug, Clone)]
pub(crate) struct RowMinTable {
    width: usize,
    height: usize,
    /// `levels[k][y * width + x]` = minimum of row `y` over `x..x + 2^k` (valid while
    /// `x + 2^k <= width`).
    levels: Vec<Vec<f32>>,
}

impl RowMinTable {
    pub(crate) fn new(width: usize, height: usize) -> Self {
        let level_count = (usize::BITS - width.max(1).leading_zeros()) as usize;
        Self {
            width,
            height,
            levels: vec![vec![f32::NEG_INFINITY; width * height]; level_count],
        }
    }

    /// Rebuilds the table from `values` (row-major, `width * height`).
    pub(crate) fn rebuild(&mut self, values: &[f32]) {
        debug_assert_eq!(values.len(), self.width * self.height);
        let Some((base, coarser)) = self.levels.split_first_mut() else {
            return;
        };
        for (dst, &v) in base.iter_mut().zip(values) {
            *dst = if v.is_nan() { f32::NEG_INFINITY } else { v };
        }
        let mut prev: &Vec<f32> = base;
        for (k, level) in coarser.iter_mut().enumerate() {
            let half = 1usize << k;
            let span = half * 2;
            for y in 0..self.height {
                let row = y * self.width;
                for x in 0..=self.width.saturating_sub(span) {
                    level[row + x] = prev[row + x].min(prev[row + x + half]);
                }
            }
            prev = level;
        }
    }

    /// Minimum of row `y` over `x0..=x1` (inclusive, `x0 <= x1 < width`).
    pub(crate) fn row_min(&self, y: usize, x0: usize, x1: usize) -> f32 {
        let len = x1 - x0 + 1;
        let k = (usize::BITS - 1 - len.leading_zeros()) as usize;
        let level = &self.levels[k];
        let row = y * self.width;
        level[row + x0].min(level[row + x1 + 1 - (1 << k)])
    }
}
