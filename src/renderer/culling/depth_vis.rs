use glam::{Mat4, Vec2, Vec3, Vec4};

const TILE_SIZE: u32 = 8;
const DEPTH_REL_EPS: f32 = 1e-4;
const DEPTH_ABS_EPS: f32 = 1e-6;

/// Maps screen-space marquee drag endpoints in `[0, viewport_size]` onto a half-open pixel
/// sub-rectangle `[x0, y0, x1, y1]` inside `[0, full_size]`.
pub fn marquee_pixel_bounds(
    rect_min_px: [f32; 2],
    rect_max_px: [f32; 2],
    viewport_size: [f32; 2],
    full_size: [u32; 2],
) -> Option<[u32; 4]> {
    let [vw, vh] = viewport_size;
    let [full_w, full_h] = full_size;
    if !is_finite_pair(rect_min_px)
        || !is_finite_pair(rect_max_px)
        || !is_finite_pair(viewport_size)
        || vw <= 0.0
        || vh <= 0.0
        || full_w == 0
        || full_h == 0
    {
        return None;
    }

    let min_x = rect_min_px[0].min(rect_max_px[0]);
    let max_x = rect_min_px[0].max(rect_max_px[0]);
    let min_y = rect_min_px[1].min(rect_max_px[1]);
    let max_y = rect_min_px[1].max(rect_max_px[1]);
    if max_x < 0.0 || min_x > vw || max_y < 0.0 || min_y > vh {
        return None;
    }

    let u0 = (min_x / vw).clamp(0.0, 1.0);
    let u1 = (max_x / vw).clamp(0.0, 1.0);
    let v0 = (min_y / vh).clamp(0.0, 1.0);
    let v1 = (max_y / vh).clamp(0.0, 1.0);
    let fw = full_w as f32;
    let fh = full_h as f32;

    let x0 = (u0 * fw).floor().clamp(0.0, (full_w - 1) as f32) as u32;
    let x1 = (u1 * fw).ceil().clamp((x0 + 1) as f32, fw) as u32;
    let y0 = (v0 * fh).floor().clamp(0.0, (full_h - 1) as f32) as u32;
    let y1 = (v1 * fh).ceil().clamp((y0 + 1) as f32, fh) as u32;
    Some([x0, y0, x1, y1])
}

/// CPU Reverse-Z depth buffer crop with `8x8` min-Z coarse tiles for exact marquee AABB
/// visibility testing.
pub struct DepthVisibilityBuffer {
    depths: Vec<f32>,
    block_min_z: Vec<f32>,
    origin_x: u32,
    origin_y: u32,
    rect_w: u32,
    rect_h: u32,
    blocks_w: u32,
    full_w: u32,
    full_h: u32,
    depth_vp: Mat4,
    inv_depth_vp: Mat4,
    vp_row2: Vec4,
    vp_row3: Vec4,
}

impl DepthVisibilityBuffer {
    /// Builds a visibility buffer from row-major Reverse-Z depths covering half-open `bounds`.
    pub fn new(
        depths: Vec<f32>,
        bounds: [u32; 4],
        full_size: [u32; 2],
        depth_vp: Mat4,
    ) -> Option<Self> {
        let [x0, y0, x1, y1] = bounds;
        let [full_w, full_h] = full_size;
        if full_w == 0 || full_h == 0 || x0 >= x1 || x1 > full_w || y0 >= y1 || y1 > full_h {
            return None;
        }
        let rect_w = x1 - x0;
        let rect_h = y1 - y0;
        let expected_len = (rect_w as usize).checked_mul(rect_h as usize)?;
        if depths.len() != expected_len
            || !depth_vp.is_finite()
            || depth_vp.determinant().abs() <= 1e-12
        {
            return None;
        }
        let inv_depth_vp = depth_vp.inverse();
        if !inv_depth_vp.is_finite() {
            return None;
        }

        let blocks_w = rect_w.div_ceil(TILE_SIZE);
        let blocks_h = rect_h.div_ceil(TILE_SIZE);
        let block_min_z = build_block_min_z(&depths, rect_w, rect_h, blocks_w, blocks_h);

        Some(Self {
            depths,
            block_min_z,
            origin_x: x0,
            origin_y: y0,
            rect_w,
            rect_h,
            blocks_w,
            full_w,
            full_h,
            depth_vp,
            inv_depth_vp,
            vp_row2: depth_vp.row(2),
            vp_row3: depth_vp.row(3),
        })
    }

    /// Returns `true` when at least one marquee pixel ray hits `[bmin, bmax]` at or in front of
    /// the stored Reverse-Z depth surface.
    pub fn is_aabb_visible(&self, bmin: Vec3, bmax: Vec3) -> bool {
        if !bmin.is_finite()
            || !bmax.is_finite()
            || bmin.x > bmax.x
            || bmin.y > bmax.y
            || bmin.z > bmax.z
        {
            return false;
        }
        let Some((px_bounds, aabb_max_ndc_z)) = self.project_aabb_bounds(bmin, bmax) else {
            return false;
        };
        let [px0, py0, px1, py1] = px_bounds;
        let max_occluder_z =
            (aabb_max_ndc_z.clamp(0.0, 1.0) + DEPTH_ABS_EPS) / (1.0 - DEPTH_REL_EPS);

        let mid_x = px0 + (px1 - px0 - 1) / 2;
        let mid_y = py0 + (py1 - py0 - 1) / 2;
        if self.pixel_sees_aabb(mid_x, mid_y, bmin, bmax, max_occluder_z) {
            return true;
        }

        let bx0 = (px0 - self.origin_x) / TILE_SIZE;
        let bx1 = (px1 - 1 - self.origin_x) / TILE_SIZE;
        let by0 = (py0 - self.origin_y) / TILE_SIZE;
        let by1 = (py1 - 1 - self.origin_y) / TILE_SIZE;

        for by in by0..=by1 {
            let ty0 = (self.origin_y + by * TILE_SIZE).max(py0);
            let ty1 = (self.origin_y + (by + 1) * TILE_SIZE).min(py1);
            for bx in bx0..=bx1 {
                if self.block_min_z[(by * self.blocks_w + bx) as usize] > max_occluder_z {
                    continue;
                }
                let tx0 = (self.origin_x + bx * TILE_SIZE).max(px0);
                let tx1 = (self.origin_x + (bx + 1) * TILE_SIZE).min(px1);
                if self.scan_tile_rect([tx0, ty0, tx1, ty1], bmin, bmax, max_occluder_z) {
                    return true;
                }
            }
        }
        false
    }

    fn scan_tile_rect(
        &self,
        tile_bounds: [u32; 4],
        bmin: Vec3,
        bmax: Vec3,
        max_occluder_z: f32,
    ) -> bool {
        let [tx0, ty0, tx1, ty1] = tile_bounds;
        let col0 = self.inv_depth_vp.x_axis;
        let inv_fw = 1.0 / self.full_w as f32;
        let inv_fh = 1.0 / self.full_h as f32;

        for py in ty0..ty1 {
            let ndc_y = 1.0 - ((py as f32 + 0.5) * inv_fh) * 2.0;
            let row_near = self.inv_depth_vp.y_axis * ndc_y
                + self.inv_depth_vp.z_axis
                + self.inv_depth_vp.w_axis;
            let row_far = self.inv_depth_vp.y_axis * ndc_y
                + self.inv_depth_vp.z_axis * 0.01
                + self.inv_depth_vp.w_axis;
            let row_offset = (py - self.origin_y) * self.rect_w;

            for px in tx0..tx1 {
                let z_buf = self.depths[(row_offset + (px - self.origin_x)) as usize];
                if z_buf > max_occluder_z {
                    continue;
                }
                let ndc_x = ((px as f32 + 0.5) * inv_fw) * 2.0 - 1.0;
                if self.test_pixel_with_bases(
                    row_near + col0 * ndc_x,
                    row_far + col0 * ndc_x,
                    z_buf,
                    bmin,
                    bmax,
                ) {
                    return true;
                }
            }
        }
        false
    }

    fn pixel_sees_aabb(
        &self,
        px: u32,
        py: u32,
        bmin: Vec3,
        bmax: Vec3,
        max_occluder_z: f32,
    ) -> bool {
        let z_buf =
            self.depths[((py - self.origin_y) * self.rect_w + (px - self.origin_x)) as usize];
        if z_buf > max_occluder_z {
            return false;
        }
        let ndc_x = ((px as f32 + 0.5) / self.full_w as f32) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((py as f32 + 0.5) / self.full_h as f32) * 2.0;
        let near_h = self.inv_depth_vp * Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
        let far_h = self.inv_depth_vp * Vec4::new(ndc_x, ndc_y, 0.01, 1.0);
        self.test_pixel_with_bases(near_h, far_h, z_buf, bmin, bmax)
    }

    fn test_pixel_with_bases(
        &self,
        near_h: Vec4,
        far_h: Vec4,
        z_buf: f32,
        bmin: Vec3,
        bmax: Vec3,
    ) -> bool {
        if near_h.w.abs() <= 1e-6
            || far_h.w.abs() <= 1e-6
            || !near_h.is_finite()
            || !far_h.is_finite()
        {
            return false;
        }
        let p_near = near_h.truncate() / near_h.w;
        let p_far = far_h.truncate() / far_h.w;
        let ray_dir = p_far - p_near;
        if !ray_dir.is_finite() || ray_dir.length_squared() <= 1e-12 {
            return false;
        }
        let Some(t_enter) = ray_aabb_entry(p_near, ray_dir, bmin, bmax) else {
            return false;
        };
        let enter_world = p_near + ray_dir * t_enter;
        let enter_h = enter_world.extend(1.0);
        let clip_z = self.vp_row2.dot(enter_h);
        let clip_w = self.vp_row3.dot(enter_h);
        if !clip_z.is_finite() || !clip_w.is_finite() || clip_w <= 1e-6 || clip_z < 0.0 {
            return false;
        }
        let z_enter = (clip_z / clip_w).min(1.0);
        !z_buf.is_finite() || z_enter >= z_buf * (1.0 - DEPTH_REL_EPS) - DEPTH_ABS_EPS
    }

    fn project_aabb_bounds(&self, bmin: Vec3, bmax: Vec3) -> Option<([u32; 4], f32)> {
        let corners = [
            self.depth_vp * Vec4::new(bmin.x, bmin.y, bmin.z, 1.0),
            self.depth_vp * Vec4::new(bmax.x, bmin.y, bmin.z, 1.0),
            self.depth_vp * Vec4::new(bmin.x, bmax.y, bmin.z, 1.0),
            self.depth_vp * Vec4::new(bmax.x, bmax.y, bmin.z, 1.0),
            self.depth_vp * Vec4::new(bmin.x, bmin.y, bmax.z, 1.0),
            self.depth_vp * Vec4::new(bmax.x, bmin.y, bmax.z, 1.0),
            self.depth_vp * Vec4::new(bmin.x, bmax.y, bmax.z, 1.0),
            self.depth_vp * Vec4::new(bmax.x, bmax.y, bmax.z, 1.0),
        ];
        let full_crop = [
            self.origin_x,
            self.origin_y,
            self.origin_x + self.rect_w,
            self.origin_y + self.rect_h,
        ];
        for c in corners {
            if !c.is_finite() || c.w <= 1e-5 || c.z > c.w {
                return Some((full_crop, 1.0));
            }
        }

        const EDGES: [(usize, usize); 12] = [
            (0, 1),
            (2, 3),
            (4, 5),
            (6, 7),
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        let mut min_ndc = Vec2::splat(f32::INFINITY);
        let mut max_ndc = Vec2::splat(f32::NEG_INFINITY);
        let mut max_ndc_z = 0.0f32;
        let mut has_clipped = false;

        for (i, j) in EDGES {
            if let Some((p0, p1)) = clip_edge_far(corners[i], corners[j]) {
                for p in [p0, p1] {
                    let s = Vec2::new(p.x / p.w, p.y / p.w);
                    let z = p.z / p.w;
                    if s.is_finite() && z.is_finite() {
                        min_ndc = min_ndc.min(s);
                        max_ndc = max_ndc.max(s);
                        max_ndc_z = max_ndc_z.max(z);
                        has_clipped = true;
                    }
                }
            }
        }
        if !has_clipped {
            return None;
        }

        let u0 = min_ndc.x * 0.5 + 0.5;
        let u1 = max_ndc.x * 0.5 + 0.5;
        let v0 = 0.5 - max_ndc.y * 0.5;
        let v1 = 0.5 - min_ndc.y * 0.5;
        if u1 < 0.0 || u0 > 1.0 || v1 < 0.0 || v0 > 1.0 {
            return None;
        }

        let fw = self.full_w as f32;
        let fh = self.full_h as f32;
        let ax0 =
            ((u0.clamp(0.0, 1.0) * fw).floor() as i32 - 1).clamp(0, self.full_w as i32) as u32;
        let ax1 = ((u1.clamp(0.0, 1.0) * fw).ceil() as i32 + 1).clamp(0, self.full_w as i32) as u32;
        let ay0 =
            ((v0.clamp(0.0, 1.0) * fh).floor() as i32 - 1).clamp(0, self.full_h as i32) as u32;
        let ay1 = ((v1.clamp(0.0, 1.0) * fh).ceil() as i32 + 1).clamp(0, self.full_h as i32) as u32;

        let px0 = ax0.max(full_crop[0]);
        let px1 = ax1.min(full_crop[2]);
        let py0 = ay0.max(full_crop[1]);
        let py1 = ay1.min(full_crop[3]);
        if px0 >= px1 || py0 >= py1 {
            return None;
        }
        Some(([px0, py0, px1, py1], max_ndc_z))
    }
}

fn build_block_min_z(
    depths: &[f32],
    rect_w: u32,
    rect_h: u32,
    blocks_w: u32,
    blocks_h: u32,
) -> Vec<f32> {
    let mut block_min_z = vec![f32::INFINITY; (blocks_w * blocks_h) as usize];
    for ry in 0..rect_h {
        let by = ry / TILE_SIZE;
        let row_off = (ry * rect_w) as usize;
        for rx in 0..rect_w {
            let bx = rx / TILE_SIZE;
            let raw = depths[row_off + rx as usize];
            let safe_z = if raw.is_finite() { raw } else { 0.0 };
            let slot = &mut block_min_z[(by * blocks_w + bx) as usize];
            *slot = (*slot).min(safe_z);
        }
    }
    for m in &mut block_min_z {
        if !m.is_finite() {
            *m = 0.0;
        }
    }
    block_min_z
}

fn clip_edge_far(c0: Vec4, c1: Vec4) -> Option<(Vec4, Vec4)> {
    if c0.z < 0.0 && c1.z < 0.0 {
        return None;
    }
    let dz = c1.z - c0.z;
    let mut p0 = c0;
    let mut p1 = c1;
    if c0.z < 0.0 {
        let t = (-c0.z / dz).clamp(0.0, 1.0);
        p0 = c0.lerp(c1, t);
    } else if c1.z < 0.0 {
        let t = (-c0.z / dz).clamp(0.0, 1.0);
        p1 = c0.lerp(c1, t);
    }
    Some((p0, p1))
}

fn ray_aabb_entry(origin: Vec3, dir: Vec3, bmin: Vec3, bmax: Vec3) -> Option<f32> {
    let mut tmin = 0.0f32;
    let mut tmax = f32::INFINITY;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        let mn = bmin[axis];
        let mx = bmax[axis];
        if d.abs() <= 1e-9 {
            if o < mn || o > mx {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let (t0, t1) = if inv >= 0.0 {
                ((mn - o) * inv, (mx - o) * inv)
            } else {
                ((mx - o) * inv, (mn - o) * inv)
            };
            tmin = tmin.max(t0);
            tmax = tmax.min(t1);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

fn is_finite_pair(p: [f32; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}
