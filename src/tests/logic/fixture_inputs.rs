use crate::tests::required_installation;
use std::fs;

#[test]
fn stage4_gate_distinguishes_missing_and_unreadable_fixtures_without_creating_them() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "mirage-fixture-gate-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let missing = root.join("missing");
    let invalid = root.join("invalid.db");
    fs::write(&invalid, b"an existing file without SQLite tables").unwrap();
    assert!(required_installation::open_game(&missing).is_err());
    assert!(required_installation::open_game(&root).is_err());
    assert!(required_installation::check_estate(&missing).is_err());
    assert!(required_installation::check_estate(&invalid).is_err());
    let wrong_estate = mirage_housing::test_fixtures::Fixture::new();
    let reason = required_installation::check_estate(&wrong_estate.0).unwrap_err();
    assert!(format!("{reason:#}").contains("34000003"));
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    {
        assert!(required_installation::check_client(&root).is_err());
        fs::write(root.join("ffxiv_dx11.exe"), b"MZ").unwrap();
        assert!(required_installation::check_client(&root).is_err());
    }
    assert!(!missing.exists());
    assert_eq!(
        fs::read(invalid).unwrap(),
        b"an existing file without SQLite tables"
    );
    fs::remove_dir_all(root).unwrap();
}
