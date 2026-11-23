#[cfg(any(debug_assertions, feature = "debug-compare"))]
#[test]
fn debug_compare_ref_overlay_png_and_d3d11_smoke() {
    use std::io::BufWriter;

    use glam::Vec3;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };

    use crate::debug_compare::format_camera_cli_args;
    use crate::debug_compare::ref_overlay::{RefOverlayPass, load_png_rgba8};
    use crate::renderer::camera::Camera;

    let mut cam = Camera::look_at(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, -7.0));
    cam.set_hfov_deg(90.0);
    let cli = format_camera_cli_args(&cam);
    assert_eq!(
        cli,
        "--cam 1.000,2.000,3.000 --look 1.000,2.000,-7.000 --fov 90.00"
    );

    let tmp_path = std::env::temp_dir().join("mirage_prism_test_ref_overlay.png");
    {
        let f = std::fs::File::create(&tmp_path).expect("create temp png");
        let w = BufWriter::new(f);
        let mut enc = png::Encoder::new(w, 4, 4);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("write png header");
        let rgb = [10u8, 20, 30].repeat(16);
        writer.write_image_data(&rgb).expect("write png pixels");
    }

    let (w, h, rgba) = load_png_rgba8(&tmp_path).expect("load_png_rgba8");
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!((w, h), (4, 4));
    assert_eq!(rgba.len(), 64);
    assert_eq!(&rgba[0..4], &[10, 20, 30, 255]);

    let levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device = None;
    // SAFETY: levels and the writable device output remain live throughout the hardware device request.
    let hw_ok = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    if hw_ok.is_err() {
        // SAFETY: The same feature level slice and device output remain available for the WARP fallback.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .expect("create WARP D3D11 device");
        }
    }
    let device = device.expect("D3D11 device");
    let mut pass = RefOverlayPass::new(&device).expect("compile RefOverlayPass shaders");
    assert!(!pass.has_ref());
    pass.set_ref_rgba8(&device, w, h, &rgba)
        .expect("upload ref RGBA8 texture");
    assert!(pass.has_ref());
    assert_eq!(pass.ref_dimensions(), Some((4, 4)));
}
