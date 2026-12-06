use std::path::PathBuf;

use crate::sqpack::select_index_paths;

fn entry(chunk: u8, is_index2: bool) -> (u8, bool, PathBuf) {
    let ext = if is_index2 { "index2" } else { "index" };
    (
        chunk,
        is_index2,
        PathBuf::from(format!("0200{chunk:02x}.win32.{ext}")),
    )
}

#[test]
fn index_selection_prefers_index_over_index2_per_chunk() {
    let list = vec![
        entry(1, true),
        entry(0, true),
        entry(1, false),
        entry(0, false),
    ];
    let picked = select_index_paths(list);
    assert_eq!(
        picked,
        vec![
            PathBuf::from("020000.win32.index"),
            PathBuf::from("020001.win32.index")
        ]
    );
}

#[test]
fn index_selection_falls_back_to_index2_when_index_is_missing() {
    let list = vec![
        entry(2, true),
        entry(0, false),
        entry(1, true),
        entry(1, false),
    ];
    let picked = select_index_paths(list);
    assert_eq!(
        picked,
        vec![
            PathBuf::from("020000.win32.index"),
            PathBuf::from("020001.win32.index"),
            PathBuf::from("020002.win32.index2"),
        ]
    );
}
