use super::*;

pub(super) struct SceneGpuData {
    pub(super) shadow_changes: ShadowChanges,
    pub(super) last_sgb_anim_eval: Option<(bool, f32, f32, u16)>,
    pub(super) anim_motion_epoch: u64,
    pub(super) batches: Vec<PreparedBatch>,
    pub(super) scene_lights: Vec<SceneLight>,
    pub(super) light_gobo_srvs: Vec<Option<ID3D11ShaderResourceView>>,
    pub(super) env: ZoneEnvironment,
    pub(super) has_cubemap: bool,
    pub(super) reflection_mapping: gpu_cache::EnvSlicePlan,
    pub(super) bounds_min: Vec3,
    pub(super) bounds_max: Vec3,
    pub(super) territory_id: u16,
    pub(super) reflection_srv: ID3D11ShaderResourceView,
    pub(super) reflection_cube_srv: ID3D11ShaderResourceView,
    pub(super) shadow_dsv: ID3D11DepthStencilView,
    pub(super) shadow_srv: ID3D11ShaderResourceView,
    pub(super) hiz: HiZOcclusion,
    pub(super) cached_dir_shadow: Option<CachedDirShadow>,
    pub(super) light_flicker_amp: Vec<f32>,
    pub(super) animated_batch_instances: Vec<(usize, usize)>,
    pub(super) animated_batches: Vec<usize>,
    pub(super) animated_lights: Vec<usize>,
}

pub(super) fn load_light_gobos(
    device: &ID3D11Device,
    assets: &mut GameAssets,
    gpu: &mut GpuCache,
    scene: &Scene,
) -> Vec<Option<ID3D11ShaderResourceView>> {
    let mut light_gobo_srvs = Vec::with_capacity(scene.point_lights.len());
    for l in &scene.point_lights {
        let srv = l
            .texture_path
            .as_deref()
            .and_then(|p| gpu.get_or_load_texture(device, assets, p).ok());
        light_gobo_srvs.push(srv);
    }
    light_gobo_srvs
}

pub(super) fn light_flicker_amplitudes(scene: &Scene) -> Vec<f32> {
    scene
        .point_lights
        .iter()
        .map(|l| {
            let warm_point = l.from_furniture
                && l.shape == SceneLightShape::Point
                && l.color_linear[0] > l.color_linear[2] * 1.35;
            let near_vfx = warm_point
                && scene
                    .vfx_instances
                    .iter()
                    .any(|v| v.world.w_axis.truncate().distance_squared(l.position) <= 1.25 * 1.25);
            if near_vfx { 0.14 } else { 0.0 }
        })
        .collect()
}
