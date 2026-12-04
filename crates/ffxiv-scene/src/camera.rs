use bytemuck::cast_slice;
use glam::{Mat4, Vec3, Vec4};

/// Retail FFXIV 7.58 `Game::Camera` default vertical FoV (`0x1418ac619..0x1418ac62c`: `0x3f47ae14`).
pub const RETAIL_DEFAULT_FOV_Y_RAD: f32 = 0.78;
/// Reference 16:9 aspect ratio for user-facing horizontal FOV (`50°..=120°`).
pub const FOV_REF_ASPECT: f32 = 16.0 / 9.0;
pub const HFOV_MIN_DEG: f32 = 50.0;
pub const HFOV_MAX_DEG: f32 = 120.0;
pub const MOVE_SPEED_MIN: f32 = 1.0;
pub const MOVE_SPEED_MAX: f32 = 40.0;
pub const MOVE_SPEED_STEP: f32 = 0.1;
/// Log-spaced camera move speeds (~20% per notch) so low-speed fine positioning and rapid sweeps both feel natural.
pub const FLY_SPEED_STOPS: [f32; 20] = [
    1.0, 1.2, 1.5, 1.8, 2.2, 2.6, 3.2, 4.0, 5.0, 6.0, 7.5, 9.0, 11.0, 13.5, 16.0, 20.0, 24.0, 29.0,
    34.0, 40.0,
];
/// Exterior plots and surrounding terrain span roughly 2–3× the interior scale.
pub const EXTERIOR_CAMERA_SPEED_MULTIPLIER: f32 = 2.25;

pub fn effective_camera_move_speed(base_speed: f32, is_exterior: bool) -> f32 {
    if is_exterior {
        base_speed * EXTERIOR_CAMERA_SPEED_MULTIPLIER
    } else {
        base_speed
    }
}

pub fn vfov_rad_to_hfov16x9_deg(fov_y_rad: f32) -> f32 {
    2.0 * ((fov_y_rad * 0.5).tan() * FOV_REF_ASPECT)
        .atan()
        .to_degrees()
}

pub fn hfov16x9_deg_to_vfov_rad(hfov_deg: f32) -> f32 {
    let h_rad = hfov_deg.clamp(HFOV_MIN_DEG, HFOV_MAX_DEG).to_radians();
    2.0 * ((h_rad * 0.5).tan() / FOV_REF_ASPECT).atan()
}

#[derive(Clone, Debug)]
pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y_rad: f32,
    pub near: f32,
    pub far: f32,
    pub move_speed: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self::look_at(Vec3::new(0.0, 3.2, 13.5), Vec3::new(0.0, 2.5, -4.0))
    }
}

impl Camera {
    pub fn look_at(pos: Vec3, target: Vec3) -> Self {
        let dir = (target - pos).normalize_or_zero();
        let dir = if dir.length_squared() < 1e-6 {
            -Vec3::Z
        } else {
            dir
        };
        let pitch = dir.y.clamp(-0.999, 0.999).asin();
        let yaw = dir.x.atan2(-dir.z);
        Self {
            pos,
            yaw,
            pitch,
            fov_y_rad: RETAIL_DEFAULT_FOV_Y_RAD,
            near: 0.1,
            far: 500.0,
            move_speed: 6.0,
        }
    }

    pub fn fov_y_deg(&self) -> f32 {
        self.fov_y_rad.to_degrees()
    }

    pub fn hfov_deg(&self) -> f32 {
        vfov_rad_to_hfov16x9_deg(self.fov_y_rad)
    }

    pub fn set_hfov_deg(&mut self, deg: f32) {
        self.fov_y_rad = hfov16x9_deg_to_vfov_rad(deg);
    }

    pub fn reset_retail_fov(&mut self) {
        self.fov_y_rad = RETAIL_DEFAULT_FOV_Y_RAD;
    }

    pub fn is_retail_default_fov(&self) -> bool {
        (self.fov_y_rad - RETAIL_DEFAULT_FOV_Y_RAD).abs() < 1e-4
    }

    // Core public camera geometry helper used by debug-compare and downstream library consumers.
    pub fn look_target(&self, dist: f32) -> Vec3 {
        self.pos + self.forward() * dist
    }

    pub fn forward(&self) -> Vec3 {
        let cp = self.pitch.cos();
        Vec3::new(cp * self.yaw.sin(), self.pitch.sin(), -cp * self.yaw.cos()).normalize()
    }

    pub fn right(&self) -> Vec3 {
        self.forward().cross(Vec3::Y).normalize()
    }

    pub fn rotate(&mut self, dx_pixels: f32, dy_pixels: f32) {
        const SENSITIVITY: f32 = 0.0035;
        self.yaw += dx_pixels * SENSITIVITY;
        self.pitch = (self.pitch - dy_pixels * SENSITIVITY).clamp(-1.54, 1.54);
    }

    pub fn view_matrix(&self) -> Mat4 {
        let f = self.forward();
        let s = f.cross(Vec3::Y).normalize();
        let u = s.cross(f);
        Mat4::from_rows(
            Vec4::new(s.x, s.y, s.z, -s.dot(self.pos)),
            Vec4::new(u.x, u.y, u.z, -u.dot(self.pos)),
            Vec4::new(-f.x, -f.y, -f.z, f.dot(self.pos)),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
        )
    }

    /// Finite reverse-Z right-handed D3D11 projection: `-near -> 1.0`, `-far -> 0.0`.
    pub fn projection_matrix(&self, aspect: f32) -> Mat4 {
        let f = 1.0 / (self.fov_y_rad * 0.5).tan();
        let near = self.near;
        let far = self.far;
        let inv_span = 1.0 / (far - near);
        Mat4::from_cols(
            Vec4::new(f / aspect.max(0.01), 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, near * inv_span, -1.0),
            Vec4::new(0.0, 0.0, near * far * inv_span, 0.0),
        )
    }

    pub fn projection_matrix_jittered(&self, aspect: f32, jitter_ndc: [f32; 2]) -> Mat4 {
        let mut p = self.projection_matrix(aspect);
        p.z_axis.x -= jitter_ndc[0];
        p.z_axis.y -= jitter_ndc[1];
        p
    }
}

pub fn halton_jitter_ndc(frame_index: u32, width: f32, height: f32) -> [f32; 2] {
    const HALTON8: [[f32; 2]; 8] = [
        [0.0, -0.1666667],
        [-0.25, 0.1666667],
        [0.25, -0.3888889],
        [-0.375, -0.0555556],
        [0.125, 0.2777778],
        [-0.125, -0.2777778],
        [0.375, 0.0555556],
        [-0.4375, 0.3888889],
    ];
    let s = HALTON8[(frame_index as usize) % HALTON8.len()];
    [s[0] * 2.0 / width.max(1.0), -s[1] * 2.0 / height.max(1.0)]
}

pub fn write_mat4_rows(dst: &mut [[f32; 4]], start_row: usize, mat: Mat4, row_count: usize) {
    let t = mat.transpose();
    let cols = [
        t.x_axis.to_array(),
        t.y_axis.to_array(),
        t.z_axis.to_array(),
        t.w_axis.to_array(),
    ];
    dst[start_row..(row_count + start_row)].copy_from_slice(&cols[..row_count]);
}

/// Packs the 944-byte (`59 * float4`) `g_CameraParameter` constant buffer used by FFXIV 7.58 shaders.
pub fn pack_camera_parameter(
    view: Mat4,
    proj: Mat4,
    prev_view: Mat4,
    prev_proj: Mat4,
    jitter_ndc: [f32; 2],
    prev_jitter_ndc: [f32; 2],
) -> [u8; 944] {
    let mut rows = [[0.0f32; 4]; 59];
    let inv_view = view.inverse();
    let vp = proj * view;
    let inv_vp = vp.inverse();
    let inv_proj = proj.inverse();

    let prev_inv_view = prev_view.inverse();
    let prev_vp = prev_proj * prev_view;
    let prev_inv_vp = prev_vp.inverse();
    let prev_inv_proj = prev_proj.inverse();

    write_mat4_rows(&mut rows, 0, view, 3);
    write_mat4_rows(&mut rows, 3, inv_view, 3);
    write_mat4_rows(&mut rows, 6, vp, 4);
    write_mat4_rows(&mut rows, 10, inv_vp, 4);
    write_mat4_rows(&mut rows, 14, inv_proj, 4);
    write_mat4_rows(&mut rows, 18, proj, 4);
    write_mat4_rows(&mut rows, 22, proj, 4);

    // Previous frame matrices (rows 26..48)
    write_mat4_rows(&mut rows, 26, prev_view, 3);
    write_mat4_rows(&mut rows, 29, prev_inv_view, 3);
    write_mat4_rows(&mut rows, 32, prev_vp, 4);
    write_mat4_rows(&mut rows, 36, prev_inv_vp, 4);
    write_mat4_rows(&mut rows, 40, prev_proj, 4);
    write_mat4_rows(&mut rows, 44, prev_inv_proj, 4);

    // m_ProjToProjPrevMatrix (offset 768 = row 48): used by ScreenSpaceVelocity.shcd (cb0[48..51])
    let proj_to_prev_proj = prev_vp * inv_vp;
    write_mat4_rows(&mut rows, 48, proj_to_prev_proj, 4);

    // m_ViewToViewPrevMatrix (offset 832 = row 52)
    write_mat4_rows(&mut rows, 52, prev_view * inv_view, 3);

    // m_MainViewToWorldMatrix (offset 880 = row 55)
    write_mat4_rows(&mut rows, 55, inv_view, 3);

    // m_JitterVelocity (offset 928 = row 58):
    // .xy = NDC delta for ScreenSpaceVelocity.shcd; .zw = UV delta for GetVelocity_Movable PS.
    rows[58] = [
        jitter_ndc[0] - prev_jitter_ndc[0],
        jitter_ndc[1] - prev_jitter_ndc[1],
        0.5 * (jitter_ndc[0] - prev_jitter_ndc[0]),
        -0.5 * (jitter_ndc[1] - prev_jitter_ndc[1]),
    ];

    let mut out = [0u8; 944];
    out.copy_from_slice(cast_slice(&rows));
    out
}

/// Packs the 64-byte (`4 * float4`) `g_CommonParameter` constant buffer with dynamic `m_Misc2.x = hdr_scale`.
pub fn pack_common_parameter_scaled(
    w: f32,
    h: f32,
    clip_z_w: f32,
    hdr_scale: f32,
    glare: [f32; 2],
) -> [u8; 64] {
    let hs = hdr_scale.clamp(0.1, 2.0);
    let rows = [
        [1.0 / w, 1.0 / h, 0.0, 0.0],
        // Retail's half-pixel terms match its (+0.5,+0.5) raster viewport (0x14022BB93).
        // Our viewport starts at (0,0); SV_Position already points at the sampled depth texel center.
        [2.0 / w, -2.0 / h, -1.0, 1.0],
        [glare[0], glare[1], 4.0, 0.2],
        [hs, 1.0 / hs, f32::MAX, clip_z_w],
    ];
    let mut out = [0u8; 64];
    out.copy_from_slice(cast_slice(&rows));
    out
}
