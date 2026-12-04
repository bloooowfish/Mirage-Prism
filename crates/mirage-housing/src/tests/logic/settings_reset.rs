use std::path::PathBuf;

use crate::settings::AppSettings;
use crate::ui_prefs::FurnitureFavorites;

#[test]
fn reset_defaults_preserves_install_paths_onboarding_and_favorites() {
    let mut current = AppSettings {
        game_dir: Some(PathBuf::from(r"C:\FFXIV\game")),
        extra_game_dirs: vec![PathBuf::from(r"D:\FFXIV-JP\game")],
        onboarding_completed: true,
        ..AppSettings::default()
    };
    current.interface.controls_hint_dismissed = true;
    current.interface.favorite_stains = vec![3, 17];
    current.interface.favorite_furniture = FurnitureFavorites::from_legacy(vec![42]);
    current.interface.font_size_px += 4.0;
    current.camera.move_speed += 5.0;

    let reset = current.defaults_preserving_user_data();
    let defaults = AppSettings::default();

    assert_eq!(reset.game_dir, current.game_dir);
    assert_eq!(reset.extra_game_dirs, current.extra_game_dirs);
    assert!(reset.onboarding_completed);
    assert!(reset.interface.controls_hint_dismissed);
    assert_eq!(reset.interface.favorite_stains, vec![3, 17]);
    assert_eq!(
        reset.interface.favorite_furniture,
        current.interface.favorite_furniture
    );
    assert!((reset.interface.font_size_px - defaults.interface.font_size_px).abs() < f32::EPSILON);
    assert!((reset.camera.move_speed - defaults.camera.move_speed).abs() < f32::EPSILON);
}
