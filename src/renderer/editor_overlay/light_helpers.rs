use std::f32::consts::TAU;

use glam::Vec3;

use crate::renderer::culling::light_volume::{LineVolume, SpotVolume};
use crate::renderer::editor_overlay::primitives::PrimitiveBatcher;
use crate::scene::ids::SceneOwner;
use crate::scene::{SceneLight, SceneLightShape};

const UNSELECTED_MAX_DIST_SQ: f32 = 28.0 * 28.0;
const RING_SEGMENTS: usize = 36;

fn light_display_rgb(color_linear: [f32; 3]) -> [u8; 3] {
    let max_c = color_linear[0]
        .max(color_linear[1])
        .max(color_linear[2])
        .max(1e-4);
    let to_u8 = |c: f32| -> u8 {
        let norm = (c / max_c).clamp(0.0, 1.0);
        // Lift luminance slightly so dark/saturated lights remain legible as editor markers.
        let srgb = (0.18 + 0.82 * norm).powf(1.0 / 2.2);
        (srgb * 255.0).round().clamp(0.0, 255.0) as u8
    };
    [
        to_u8(color_linear[0]),
        to_u8(color_linear[1]),
        to_u8(color_linear[2]),
    ]
}

fn ortho_basis(axis: Vec3) -> (Vec3, Vec3) {
    let n = axis.normalize_or(Vec3::NEG_Y);
    let ref_up = if n.y.abs() > 0.95 { Vec3::Z } else { Vec3::Y };
    let u = n.cross(ref_up).normalize_or(Vec3::X);
    let v = n.cross(u).normalize_or(Vec3::Z);
    (u, v)
}

fn emit_spot_wireframe(batcher: &mut PrimitiveBatcher, light: &SceneLight, color: [u8; 4]) {
    let Some(vol) = SpotVolume::new(
        light.position,
        light.direction,
        light.effective_range,
        light.spot_angle_deg,
        light.spot_cone_falloff_deg,
    ) else {
        batcher.push_wire_circle(
            light.position,
            [Vec3::X, Vec3::Z],
            light.effective_range,
            RING_SEGMENTS,
            color,
        );
        return;
    };

    let apex = vol.world.w_axis.truncate();
    let ex = vol.world.x_axis.truncate();
    let ey = vol.world.y_axis.truncate();
    let ez = vol.world.z_axis.truncate();
    let base_center = apex + ez;

    let mut prev = base_center + ex;
    for i in 1..=24 {
        let ang = TAU * (i as f32) / 24.0;
        let (s, c) = ang.sin_cos();
        let curr = base_center + ex * c + ey * s;
        batcher.push_line(prev, curr, color);
        if i % 6 == 0 {
            batcher.push_line(apex, curr, color);
        }
        prev = curr;
    }
    batcher.push_line(apex, base_center, color);
}

fn emit_flat_wireframe(batcher: &mut PrimitiveBatcher, light: &SceneLight, color: [u8; 4]) {
    let ax = light.world.x_axis.truncate().normalize_or(Vec3::X);
    let ay = light.world.y_axis.truncate().normalize_or(Vec3::Y);
    let dir = light.direction.normalize_or(Vec3::NEG_Y);
    let hx = (light.plane_extents[0] * 0.5).clamp(0.05, 16.0);
    let hy = (light.plane_extents[1] * 0.5).clamp(0.05, 16.0);

    let p0 = light.position - ax * hx - ay * hy;
    let p1 = light.position + ax * hx - ay * hy;
    let p2 = light.position + ax * hx + ay * hy;
    let p3 = light.position - ax * hx + ay * hy;
    batcher.push_line(p0, p1, color);
    batcher.push_line(p1, p2, color);
    batcher.push_line(p2, p3, color);
    batcher.push_line(p3, p0, color);
    batcher.push_line(p0, p2, color);
    batcher.push_line(
        light.position,
        light.position + dir * light.effective_range.clamp(0.4, 2.5),
        color,
    );
}

fn emit_line_wireframe(
    batcher: &mut PrimitiveBatcher,
    light: &SceneLight,
    selected: bool,
    color: [u8; 4],
) {
    let vol = LineVolume::new(light);
    let half_bar = (light.plane_extents[0] * 0.5).max(0.05);
    batcher.push_line(
        light.position - vol.ax * half_bar,
        light.position + vol.ax * half_bar,
        [color[0], color[1], color[2], 235],
    );
    if selected {
        batcher.push_wire_box(&vol.corners(), color);
    }
}

pub(crate) fn emit_light_helpers(
    lights: &[SceneLight],
    light_alive: &[bool],
    show_furniture: bool,
    selected_owners: &[SceneOwner],
    camera_pos: Vec3,
    depth_tested: &mut PrimitiveBatcher,
    on_top: &mut PrimitiveBatcher,
) {
    for (li, light) in lights.iter().enumerate() {
        let alive = light_alive.get(li).copied().unwrap_or(true);
        if !alive
            || !light.visible
            || light.editor_hidden
            || (!show_furniture && light.from_furniture)
            || !light.position.is_finite()
        {
            continue;
        }
        let is_selected = selected_owners.contains(&light.owner);
        let dist_sq = light.position.distance_squared(camera_pos);
        if !is_selected && dist_sq > UNSELECTED_MAX_DIST_SQ {
            continue;
        }

        let rgb = light_display_rgb(light.color_linear);
        let marker_radius = (dist_sq.sqrt() * 0.020).clamp(0.055, 0.22);
        let marker_color = if is_selected {
            [255, 224, 96, 245]
        } else {
            [rgb[0], rgb[1], rgb[2], 210]
        };

        if is_selected {
            on_top.push_octahedron(light.position, marker_radius * 1.2, marker_color);
        } else {
            depth_tested.push_octahedron(light.position, marker_radius, marker_color);
        }

        let wire_alpha = if is_selected { 195 } else { 78 };
        let wire_color = [rgb[0], rgb[1], rgb[2], wire_alpha];

        match light.shape {
            SceneLightShape::Point => {
                let r = light.effective_range.clamp(0.25, 32.0);
                depth_tested.push_wire_circle(
                    light.position,
                    [Vec3::X, Vec3::Z],
                    r,
                    RING_SEGMENTS,
                    wire_color,
                );
                if is_selected {
                    depth_tested.push_wire_circle(
                        light.position,
                        [Vec3::X, Vec3::Y],
                        r,
                        RING_SEGMENTS,
                        wire_color,
                    );
                    depth_tested.push_wire_circle(
                        light.position,
                        [Vec3::Z, Vec3::Y],
                        r,
                        RING_SEGMENTS,
                        wire_color,
                    );
                }
            }
            SceneLightShape::Spot => {
                if is_selected || dist_sq <= 16.0 * 16.0 {
                    emit_spot_wireframe(depth_tested, light, wire_color);
                } else {
                    let (u, v) = ortho_basis(light.direction);
                    depth_tested.push_wire_circle(
                        light.position,
                        [u, v],
                        marker_radius * 1.6,
                        16,
                        wire_color,
                    );
                }
            }
            SceneLightShape::Line => {
                emit_line_wireframe(depth_tested, light, is_selected, wire_color);
            }
            SceneLightShape::Flat => {
                emit_flat_wireframe(depth_tested, light, wire_color);
            }
        }
    }
}
