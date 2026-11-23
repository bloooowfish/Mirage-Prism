use crate::window::layout::{ScreenRect, fit_centered_aspect_rect, fit_windowed_client_rect};

#[test]
fn centered_aspect_fit_handles_sub_monitor_resolutions_and_offsets() {
    let fhd = ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    assert_eq!(fit_centered_aspect_rect(fhd, 16.0 / 9.0), fhd);

    let ultrawide_on_fhd = fit_centered_aspect_rect(fhd, 3440.0 / 1440.0);
    assert_eq!(ultrawide_on_fhd.width(), 1920);
    assert_eq!(ultrawide_on_fhd.height(), 804);
    assert_eq!(ultrawide_on_fhd.top, 138);
    assert_eq!(ultrawide_on_fhd.bottom, 942);

    let wuxga = ScreenRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1200,
    };
    let sixteen_nine_on_16_10 = fit_centered_aspect_rect(wuxga, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_16_10.width(), 1920);
    assert_eq!(sixteen_nine_on_16_10.height(), 1080);
    assert_eq!(sixteen_nine_on_16_10.top, 60);
    assert_eq!(sixteen_nine_on_16_10.bottom, 1140);

    let portrait = ScreenRect {
        left: 0,
        top: 0,
        right: 1080,
        bottom: 1920,
    };
    let sixteen_nine_on_portrait = fit_centered_aspect_rect(portrait, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_portrait.width(), 1080);
    assert_eq!(sixteen_nine_on_portrait.height(), 608);
    assert_eq!(sixteen_nine_on_portrait.top, 656);
    assert_eq!(sixteen_nine_on_portrait.bottom, 1264);

    let ultrawide = ScreenRect {
        left: 0,
        top: 0,
        right: 3440,
        bottom: 1440,
    };
    let sixteen_nine_on_uw = fit_centered_aspect_rect(ultrawide, 16.0 / 9.0);
    assert_eq!(sixteen_nine_on_uw.width(), 2560);
    assert_eq!(sixteen_nine_on_uw.height(), 1440);
    assert_eq!(sixteen_nine_on_uw.left, 440);
    assert_eq!(sixteen_nine_on_uw.right, 3000);

    let left_sub = ScreenRect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    let uw_on_left_sub = fit_centered_aspect_rect(left_sub, 3440.0 / 1440.0);
    assert_eq!(uw_on_left_sub.left, -1920);
    assert_eq!(uw_on_left_sub.right, 0);
    assert_eq!(uw_on_left_sub.top, 138);
    assert_eq!(uw_on_left_sub.bottom, 942);

    let narrow_on_left_sub = fit_centered_aspect_rect(left_sub, 16.0 / 10.0);
    assert_eq!(narrow_on_left_sub.width(), 1728);
    assert_eq!(narrow_on_left_sub.height(), 1080);
    assert_eq!(narrow_on_left_sub.left, -1824);
    assert_eq!(narrow_on_left_sub.right, -96);
}

#[test]
fn windowed_client_aspect_fit_accounts_for_chrome_and_stays_within_work_area() {
    let work_area = ScreenRect {
        left: 1920,
        top: 0,
        right: 3840,
        bottom: 1032,
    };
    let frame_w = 16;
    let frame_h = 39;

    for target_aspect in [16.0 / 9.0, 3440.0 / 1440.0, 16.0 / 10.0, 0.75] {
        let outer = fit_windowed_client_rect(work_area, frame_w, frame_h, target_aspect);
        assert!(outer.left >= work_area.left);
        assert!(outer.top >= work_area.top);
        assert!(outer.right <= work_area.right);
        assert!(outer.bottom <= work_area.bottom);

        let client_w = outer.width() - frame_w;
        let client_h = outer.height() - frame_h;
        assert!(client_w >= 64 && client_h >= 64);
        let actual_aspect = client_w as f32 / client_h as f32;
        assert!(
            (actual_aspect - target_aspect).abs() < 0.01,
            "aspect mismatch for {target_aspect}: got {actual_aspect} ({client_w}x{client_h})"
        );
    }

    let fallback = fit_windowed_client_rect(work_area, frame_w, frame_h, f32::NAN);
    let client_w = (fallback.width() - frame_w) as f32;
    let client_h = (fallback.height() - frame_h) as f32;
    assert!(((client_w / client_h) - (16.0 / 9.0)).abs() < 0.01);
}
