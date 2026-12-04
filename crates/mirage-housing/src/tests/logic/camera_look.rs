use crate::settings::{CameraSettings, LookFeel, MAX_LOOK_SENSITIVITY, MIN_LOOK_SENSITIVITY};

fn close(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
}

#[test]
fn default_look_feel_passes_mouse_delta_through_unchanged() {
    assert!(close(LookFeel::default().apply(12.0, -7.0), (12.0, -7.0)));
}

#[test]
fn look_sensitivity_scales_both_axes_and_invert_flips_only_vertical() {
    let fast_inverted = LookFeel {
        sensitivity: 2.0,
        invert_y: true,
    };
    assert!(close(fast_inverted.apply(10.0, 4.0), (20.0, -8.0)));
}

#[test]
fn out_of_range_look_sensitivity_is_clamped_when_applied_and_stored() {
    let wild = LookFeel {
        sensitivity: 100.0,
        invert_y: false,
    };
    assert!(close(
        wild.apply(1.0, 1.0),
        (MAX_LOOK_SENSITIVITY, MAX_LOOK_SENSITIVITY)
    ));

    let mut camera = CameraSettings::default();
    camera.set_look_feel(LookFeel {
        sensitivity: f32::NAN,
        invert_y: true,
    });
    assert!((camera.look_sensitivity - 1.0).abs() < 1e-6);
    assert!(camera.invert_look_y);

    camera.set_look_feel(LookFeel {
        sensitivity: 0.0,
        invert_y: false,
    });
    assert!((camera.look_feel().sensitivity - MIN_LOOK_SENSITIVITY).abs() < 1e-6);
}
