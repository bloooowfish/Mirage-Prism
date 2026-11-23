use super::*;

pub(super) struct SceneGpuData {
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
