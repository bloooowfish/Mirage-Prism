use crate::renderer::row_min::RowMinTable;

/// Deterministic grid with repeated values, infinities and NaNs.
fn grid(width: usize, height: usize) -> Vec<f32> {
    let mut state = 0x9E37_79B9u32;
    (0..width * height)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            match state % 23 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => 0.0,
                n => (n as f32) / 23.0,
            }
        })
        .collect()
}

#[test]
fn row_min_table_matches_brute_force_scan_for_every_range() {
    for (width, height) in [(64, 36), (1, 1), (5, 3), (17, 2)] {
        let values = grid(width, height);
        let mut table = RowMinTable::new(width, height);
        table.rebuild(&values);
        for y in 0..height {
            for x0 in 0..width {
                for x1 in x0..width {
                    let row = &values[y * width + x0..=y * width + x1];
                    for threshold in [0.0f32, 0.3, 0.9, f32::INFINITY] {
                        let scan = row.iter().all(|&z| !(z <= threshold || z.is_nan()));
                        let fast = table.row_min(y, x0, x1) > threshold;
                        assert_eq!(
                            scan, fast,
                            "{width}x{height} row {y} [{x0}, {x1}] > {threshold}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn row_min_table_rebuild_replaces_previous_contents() {
    let mut table = RowMinTable::new(8, 1);
    table.rebuild(&[0.0; 8]);
    table.rebuild(&[0.5; 8]);
    assert_eq!(table.row_min(0, 0, 7), 0.5);
}
