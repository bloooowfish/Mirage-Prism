use super::*;

pub(super) struct BatchBuckets {
    pub(super) opaque: Vec<usize>,
    pub(super) decal: Vec<usize>,
    pub(super) water: Vec<usize>,
    pub(super) water_g_semi: Vec<usize>,
    pub(super) water_light_semi: Vec<usize>,
    pub(super) transparent: Vec<usize>,
    pub(super) lightshaft: Vec<usize>,
}

impl BatchBuckets {
    pub(super) fn from_batches(batches: &[PreparedBatch]) -> Self {
        let mut opaque = Vec::with_capacity(batches.len());
        let mut decal = Vec::new();
        let mut water = Vec::new();
        let mut water_g_semi = Vec::new();
        let mut water_light_semi = Vec::new();
        let mut transparent = Vec::new();
        let mut lightshaft = Vec::new();

        for (idx, batch) in batches.iter().enumerate() {
            if batch.mesh_index_count == 0 || batch.instances.is_empty() {
                continue;
            }
            if !batch.is_transparent && !batch.is_decal {
                opaque.push(idx);
            }
            if batch.is_decal {
                decal.push(idx);
            }
            if batch.is_water {
                water.push(idx);
                if batch.water_g_semi.is_some() {
                    water_g_semi.push(idx);
                }
                if batch.water_light_semi.is_some() {
                    water_light_semi.push(idx);
                }
            }
            if batch.is_transparent && !batch.is_water && !batch.is_lightshaft {
                transparent.push(idx);
            }
            if batch.is_lightshaft {
                lightshaft.push(idx);
            }
        }

        Self {
            opaque,
            decal,
            water,
            water_g_semi,
            water_light_semi,
            transparent,
            lightshaft,
        }
    }
}

pub(super) struct SceneGpuData {
    pub(super) shadow_changes: ShadowChanges,
    pub(super) last_sgb_anim_eval: Option<(bool, f32, f32, u16)>,
    pub(super) anim_motion_epoch: u64,
    pub(super) batches: Vec<PreparedBatch>,
    pub(super) scene_lights: Vec<SceneLight>,
    pub(super) light_alive: Vec<bool>,
    pub(super) light_gobo_srvs: Vec<Option<ID3D11ShaderResourceView>>,
    pub(super) env: ZoneEnvironment,
    pub(super) default_weather_id: u16,
    pub(super) weather_catalog: crate::assets::env::WeatherCatalog,
    pub(super) has_cubemap: bool,
    pub(super) has_chara_stencil: bool,
    pub(super) reflection_mapping: gpu_cache::EnvSlicePlan,
    pub(super) bounds_min: Vec3,
    pub(super) bounds_max: Vec3,
    pub(super) territory_id: u16,
    pub(super) reflection_srv: ID3D11ShaderResourceView,
    pub(super) reflection_cube_srv: ID3D11ShaderResourceView,
    pub(super) shadow_dsvs: [ID3D11DepthStencilView; types::DIR_SHADOW_CASCADE_COUNT],
    pub(super) shadow_srv: ID3D11ShaderResourceView,
    pub(super) shadow_map_size: u32,
    pub(super) hiz: HiZOcclusion,
    pub(super) cached_dir_shadow: Option<CachedDirShadow>,
    pub(super) light_flicker_amp: Vec<f32>,
    pub(super) animated_batch_instances: Vec<(usize, usize)>,
    pub(super) animated_batches: Vec<usize>,
    pub(super) animated_lights: Vec<usize>,
    pub(super) dynamic_scene: Option<dynamic_scene::DynamicSceneRuntime>,
    pub(super) characters: Option<character::CharacterGpuRuntime>,
}

pub(crate) fn load_scene_cubemaps(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    assets: &mut GameAssets,
    linear_clamp: &ID3D11SamplerState,
    cube_paths: &[String],
) -> Result<(
    ID3D11ShaderResourceView,
    ID3D11ShaderResourceView,
    gpu_cache::EnvSlicePlan,
)> {
    match load_multi_cubemap_array_srv(device, ctx, assets, linear_clamp, cube_paths) {
        Ok(result) => Ok(result),
        Err(err) => {
            tracing::warn!(target: "mirage_prism::renderer::d3d11",
                error_kind = crate::diag::classify_core_error(&err), probes = cube_paths.len(),
                "Falling back to black scene cubemap");
            let (arr_srv, cube_srv) = create_black_cube_array_srv(device)?;
            Ok((arr_srv, cube_srv, gpu_cache::EnvSlicePlan::default()))
        }
    }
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

pub(super) fn compute_light_flicker_amp(
    l: &SceneLight,
    vfx_instances: &[crate::scene::VfxInstance],
) -> f32 {
    let warm_point = l.from_furniture
        && l.shape == SceneLightShape::Point
        && l.color_linear[0] > l.color_linear[2] * 1.35;
    let near_vfx = warm_point
        && vfx_instances
            .iter()
            .any(|v| v.world.w_axis.truncate().distance_squared(l.position) <= 1.25 * 1.25);
    if near_vfx { 0.14 } else { 0.0 }
}

pub(super) fn light_flicker_amplitudes(scene: &Scene) -> Vec<f32> {
    scene
        .point_lights
        .iter()
        .map(|l| compute_light_flicker_amp(l, &scene.vfx_instances))
        .collect()
}
