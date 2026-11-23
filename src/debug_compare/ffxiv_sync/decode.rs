use glam::{Mat4, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct SyncedCameraSample {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y_rad: f32,
    pub aspect: f32,
    pub roll_deg: f32,
    pub camera_index: i32,
    #[expect(
        dead_code,
        reason = "remediation: retain clip distances in the captured camera sample for projection comparisons"
    )]
    pub near_plane: f32,
    #[expect(
        dead_code,
        reason = "remediation: retain clip distances in the captured camera sample for projection comparisons"
    )]
    pub far_plane: f32,
    pub eorzea_hour: Option<f32>,
    pub light_level: Option<u8>,
    pub housing_ssao: Option<bool>,
}

pub fn decode_client_time_eorzea_hour(
    eorzea_sec: i64,
    override_sec: i64,
    is_overridden: bool,
) -> f32 {
    let effective = if is_overridden {
        override_sec
    } else {
        eorzea_sec
    };
    (effective.rem_euclid(86_400) as f32) / 3600.0
}

pub fn extract_camera_from_ffxiv_matrices(
    view_raw: [f32; 16],
    proj_raw: [f32; 16],
    aspect_field: f32,
    near_plane: f32,
    far_plane: f32,
    camera_index: i32,
) -> Option<SyncedCameraSample> {
    if !view_raw.iter().all(|v| v.is_finite()) || !proj_raw.iter().all(|v| v.is_finite()) {
        return None;
    }

    let mut affine_view = view_raw;
    affine_view[3] = 0.0;
    affine_view[7] = 0.0;
    affine_view[11] = 0.0;
    affine_view[15] = 1.0;

    let view = Mat4::from_cols_array(&affine_view);
    if view.determinant().abs() < 1e-4 {
        return None;
    }
    let pos = view.inverse().w_axis.truncate();
    if !pos.is_finite() {
        return None;
    }

    let forward_raw = if proj_raw[11] < -0.5 {
        Vec3::new(-view_raw[2], -view_raw[6], -view_raw[10])
    } else if proj_raw[11] > 0.5 {
        Vec3::new(view_raw[2], view_raw[6], view_raw[10])
    } else {
        return None;
    };
    if forward_raw.length_squared() < 1e-6 {
        return None;
    }
    let forward = forward_raw.normalize();

    let fy = proj_raw[5].abs();
    if !(0.1..=100.0).contains(&fy) || !fy.is_finite() {
        return None;
    }
    let fov_y_rad = (2.0 * (1.0 / fy).atan()).clamp(10.0f32.to_radians(), 140.0f32.to_radians());

    let aspect = if proj_raw[0].abs() > 1e-4 {
        (proj_raw[5] / proj_raw[0]).abs()
    } else if aspect_field.is_finite() && aspect_field > 0.1 {
        aspect_field
    } else {
        16.0 / 9.0
    };

    let pitch = forward.y.clamp(-0.9999, 0.9999).asin();
    let yaw = forward.x.atan2(-forward.z);

    let right = Vec3::new(view_raw[0], view_raw[4], view_raw[8]);
    let up = Vec3::new(view_raw[1], view_raw[5], view_raw[9]);
    let roll_deg = if forward.y.abs() < 0.98 && right.is_finite() && up.is_finite() {
        right.y.atan2(up.y).to_degrees()
    } else {
        0.0
    };

    Some(SyncedCameraSample {
        pos,
        yaw,
        pitch,
        fov_y_rad,
        aspect,
        roll_deg,
        camera_index,
        near_plane,
        far_plane,
        eorzea_hour: None,
        light_level: None,
        housing_ssao: None,
    })
}

pub(super) fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub(super) fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let s: [u8; 2] = bytes.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(s))
}

pub(super) fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(s))
}

pub(super) fn read_i32_le(bytes: &[u8], off: usize) -> Option<i32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(s))
}

pub(super) fn read_i64_le(bytes: &[u8], off: usize) -> Option<i64> {
    let s: [u8; 8] = bytes.get(off..off + 8)?.try_into().ok()?;
    Some(i64::from_le_bytes(s))
}

pub(super) fn read_u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    let s: [u8; 8] = bytes.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(s))
}

pub(super) fn read_f32_le(bytes: &[u8], off: usize) -> Option<f32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(f32::from_le_bytes(s))
}

pub(super) fn read_mat4_f32(bytes: &[u8]) -> Result<[f32; 16], String> {
    if bytes.len() < 64 {
        return Err("행렬 버퍼 크기 부족".to_string());
    }
    let mut out = [0.0f32; 16];
    for (i, dst) in out.iter_mut().enumerate() {
        let s: [u8; 4] = bytes[i * 4..(i + 1) * 4]
            .try_into()
            .map_err(|_| "행렬 디코드 실패".to_string())?;
        *dst = f32::from_le_bytes(s);
    }
    Ok(out)
}
