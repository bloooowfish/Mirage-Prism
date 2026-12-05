use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11DeviceContext, ID3D11DeviceContext1, ID3D11InputLayout, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16_UINT;
use windows::core::Interface;

use crate::renderer::Renderer;
use crate::renderer::gpu_cache::{CbRole, SysTexRole, VsSrvRole};
use crate::renderer::types::{PreparedBatch, RenderOptions};

const UNKNOWN_PTR: usize = usize::MAX;

/// Last binding of one constant-buffer slot: `num == 0` means a whole-buffer legacy binding.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct CbSlotState {
    ptr: usize,
    first: u32,
    num: u32,
}

impl CbSlotState {
    pub(crate) const UNKNOWN: Self = Self {
        ptr: UNKNOWN_PTR,
        first: 0,
        num: 0,
    };
}

impl Default for CbSlotState {
    fn default() -> Self {
        Self::UNKNOWN
    }
}

pub(super) struct PipelineBindCache {
    pub(super) rs_ptr: usize,
    pub(super) layout_ptr: usize,
    pub(super) vs_ptr: usize,
    pub(super) ps_ptr: usize,
    pub(super) vb_key: (usize, [u32; 3], [u32; 3]),
    pub(super) ib_ptr: usize,
    pub(super) vs_cbs: [CbSlotState; 8],
    pub(super) ps_cbs: [CbSlotState; 8],
    pub(super) vs_srvs: [usize; 4],
    pub(super) ps_srvs: [usize; 16],
    pub(super) ps_samplers: [usize; 16],
}

impl Default for PipelineBindCache {
    fn default() -> Self {
        Self {
            rs_ptr: 0,
            layout_ptr: 0,
            vs_ptr: 0,
            ps_ptr: 0,
            vb_key: (0, [0; 3], [0; 3]),
            ib_ptr: 0,
            vs_cbs: [CbSlotState::UNKNOWN; 8],
            ps_cbs: [CbSlotState::UNKNOWN; 8],
            vs_srvs: [UNKNOWN_PTR; 4],
            ps_srvs: [UNKNOWN_PTR; 16],
            ps_samplers: [UNKNOWN_PTR; 16],
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct InstancingRange<'a> {
    pub(super) buf: &'a ID3D11Buffer,
    pub(super) first_const: u32,
    pub(super) num_consts: u32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct InstancingBindings<'a> {
    pub(super) curr: Option<InstancingRange<'a>>,
    pub(super) prev: Option<InstancingRange<'a>>,
}

/// Temporarily borrows a slice of raw nullable COM pointers as `&[Option<T>]` without AddRef/Release.
///
/// # Safety
/// Every non-null pointer in `raws` must be a valid COM pointer of interface `T` that stays alive
/// for the entire duration of `f`.
pub(crate) unsafe fn with_raw_com_slice<T: Interface>(
    raws: &[*mut c_void],
    f: impl FnOnce(&[Option<T>]),
) {
    const {
        assert!(std::mem::size_of::<Option<T>>() == std::mem::size_of::<*mut c_void>());
        assert!(std::mem::align_of::<Option<T>>() == std::mem::align_of::<*mut c_void>());
    }
    let ptr = raws.as_ptr().cast::<Option<T>>();
    // SAFETY: Caller upholds liveness and interface type for every non-null entry; `Option<T>`
    // matches `*mut c_void` size/alignment (asserted above) and `f` borrows without dropping.
    let slice = unsafe { std::slice::from_raw_parts(ptr, raws.len()) };
    f(slice);
}

pub(crate) fn bind_vertex_buffers_raw(
    ctx: &ID3D11DeviceContext,
    vb: &ID3D11Buffer,
    strides: &[u32; 3],
    offsets: &[u32; 3],
) {
    let raw = vb.as_raw();
    let raws = [raw, raw, raw];
    // SAFETY: `vb` is borrowed across this call and all three streams share its live COM pointer;
    // `strides` and `offsets` each provide three matching entries.
    unsafe {
        with_raw_com_slice::<ID3D11Buffer>(&raws, |vbs| {
            ctx.IASetVertexBuffers(
                0,
                3,
                Some(vbs.as_ptr()),
                Some(strides.as_ptr()),
                Some(offsets.as_ptr()),
            );
        });
    }
}

/// Desired constant buffers of one shader stage: `nums[slot] > 0` binds a D3D11.1 range,
/// `0` the whole buffer (or nothing for a null pointer).
pub(crate) struct CbStageBindings<const N: usize> {
    pub(crate) raws: [*mut c_void; N],
    pub(crate) firsts: [u32; N],
    pub(crate) nums: [u32; N],
    pub(crate) max_slot: usize,
}

impl<const N: usize> CbStageBindings<N> {
    pub(crate) const EMPTY: Self = Self {
        raws: [null_mut::<c_void>(); N],
        firsts: [0u32; N],
        nums: [0u32; N],
        max_slot: 0,
    };
}

pub(super) struct PsResourceBindings<'a> {
    pub(super) base_srvs: &'a [Option<ID3D11ShaderResourceView>; 16],
    pub(super) base_samps: &'a [Option<ID3D11SamplerState>; 16],
    pub(super) max_srv: u32,
    pub(super) max_samp: u32,
    pub(super) sys_tex_slots: &'a [(u32, SysTexRole)],
    pub(super) sys_sampler_slots: &'a [(u32, SysTexRole)],
}

/// Applies `bindings`, skipping slots whose cached state already matches: ranges go one slot at
/// a time through `*SetConstantBuffers1`, whole buffers in batched legacy calls.
pub(crate) fn apply_cb_stage_bindings<const N: usize>(
    ctx: &ID3D11DeviceContext,
    ctx1: Option<&ID3D11DeviceContext1>,
    is_vs: bool,
    bindings: &CbStageBindings<N>,
    cache_slots: &mut [CbSlotState; N],
) {
    let mut slot = 0usize;
    while slot < bindings.max_slot {
        let desired = CbSlotState {
            ptr: bindings.raws[slot] as usize,
            first: bindings.firsts[slot],
            num: bindings.nums[slot],
        };
        if cache_slots[slot] == desired {
            slot += 1;
            continue;
        }
        if desired.num > 0
            && let Some(c1) = ctx1
        {
            cache_slots[slot] = desired;
            let first = desired.first;
            let num = desired.num;
            // SAFETY: `bindings.raws[slot]` points to a live constant buffer retained by the
            // caller, and `first`/`num` are 16-constant aligned D3D11.1 sub-ranges within bounds.
            unsafe {
                with_raw_com_slice::<ID3D11Buffer>(&bindings.raws[slot..=slot], |bufs| {
                    if is_vs {
                        c1.VSSetConstantBuffers1(
                            slot as u32,
                            1,
                            Some(bufs.as_ptr()),
                            Some(&first),
                            Some(&num),
                        );
                    } else {
                        c1.PSSetConstantBuffers1(
                            slot as u32,
                            1,
                            Some(bufs.as_ptr()),
                            Some(&first),
                            Some(&num),
                        );
                    }
                });
            }
            slot += 1;
            continue;
        }
        let start = slot;
        while slot < bindings.max_slot && bindings.nums[slot] == 0 {
            let d = CbSlotState {
                ptr: bindings.raws[slot] as usize,
                first: 0,
                num: 0,
            };
            if cache_slots[slot] == d {
                break;
            }
            cache_slots[slot] = d;
            slot += 1;
        }
        // SAFETY: Every non-null entry in `bindings.raws[start..slot]` is a live constant buffer
        // borrowed from `self` or `batch` for the duration of this call.
        unsafe {
            with_raw_com_slice::<ID3D11Buffer>(&bindings.raws[start..slot], |bufs| {
                if is_vs {
                    ctx.VSSetConstantBuffers(start as u32, Some(bufs));
                } else {
                    ctx.PSSetConstantBuffers(start as u32, Some(bufs));
                }
            });
        }
    }
}

pub(super) fn bind_instancing_slot_cached(
    ctx1: &ID3D11DeviceContext1,
    is_vs: bool,
    slot: u32,
    range: InstancingRange<'_>,
    cache_slots: &mut [CbSlotState; 8],
) {
    let idx = slot as usize;
    if idx >= 8 {
        return;
    }
    let raw = range.buf.as_raw();
    let desired = CbSlotState {
        ptr: raw as usize,
        first: range.first_const,
        num: range.num_consts,
    };
    if cache_slots[idx] == desired {
        return;
    }
    cache_slots[idx] = desired;
    let raws = [raw];
    // SAFETY: `range.buf` is a live dynamic CB owned by `PassFrameScratch`; `first_const` and
    // `num_consts` are 16-constant aligned and within the ring buffer allocation.
    unsafe {
        with_raw_com_slice::<ID3D11Buffer>(&raws, |bufs| {
            if is_vs {
                ctx1.VSSetConstantBuffers1(
                    slot,
                    1,
                    Some(bufs.as_ptr()),
                    Some(&range.first_const),
                    Some(&range.num_consts),
                );
            } else {
                ctx1.PSSetConstantBuffers1(
                    slot,
                    1,
                    Some(bufs.as_ptr()),
                    Some(&range.first_const),
                    Some(&range.num_consts),
                );
            }
        });
    }
}

pub(super) fn find_cb_slot(cbs: &[(u32, CbRole)], target: CbRole) -> Option<u32> {
    cbs.iter()
        .find_map(|&(slot, role)| (role == target && slot < 8).then_some(slot))
}

fn diff_ptr_cache_range<const N: usize>(
    raws: &[*mut c_void; N],
    len: usize,
    cached: &mut [usize; N],
) -> Option<(usize, usize)> {
    let mut first = None;
    let mut last = 0usize;
    for (s, &raw) in raws.iter().enumerate().take(len) {
        let ptr = raw as usize;
        if cached[s] != ptr {
            if first.is_none() {
                first = Some(s);
            }
            last = s;
            cached[s] = ptr;
        }
    }
    first.map(|start| (start, last))
}

impl Renderer {
    fn resolve_batch_cb<'a>(&'a self, batch: &'a PreparedBatch, role: CbRole) -> &'a ID3D11Buffer {
        match role {
            CbRole::Camera => &self.scratch.cb_camera,
            CbRole::Instancing => &self.scratch.cb_instancing,
            CbRole::PrevInstancing => &self.scratch.cb_prev_instancing,
            CbRole::Material => &batch.material_cb,
            CbRole::PbrCommon => &self.scratch.cb_pbr_common,
            CbRole::Wetness => &self.scratch.cb_wetness,
            CbRole::WavingParam => &self.scratch.cb_waving,
            CbRole::PrevWavingParam => &self.scratch.cb_prev_waving,
            CbRole::DecalParam => &self.scratch.cb_decal,
            CbRole::Common => &self.scratch.cb_common,
            CbRole::AmbientParam => &self.scratch.cb_ambient_single,
            CbRole::AmbientExtra => &self.scratch.cb_ambient_extra_water,
            CbRole::WaterParam => &self.scratch.cb_water,
            CbRole::LightShaftParam => &self.scratch.cb_lightshaft_param,
            CbRole::LightShaftInst => &self.scratch.cb_lightshaft_inst,
            CbRole::Zero => &self.states.cb_pbr_zero,
        }
    }

    pub(super) fn bind_vs_sys_srvs_cached(
        &self,
        vs_sys_srvs: &[(u32, VsSrvRole)],
        cache: &mut PipelineBindCache,
    ) {
        if vs_sys_srvs.is_empty() {
            return;
        }
        let mut raws = [null_mut::<c_void>(); 4];
        let mut max_slot = 0usize;
        for &(slot, role) in vs_sys_srvs {
            let s = slot as usize;
            if s < 4 {
                let srv = match role {
                    VsSrvRole::JointMatrixArray | VsSrvRole::JointMatrixArrayPrev => {
                        &self.states.srv_joint_identity
                    }
                };
                raws[s] = srv.as_raw();
                max_slot = max_slot.max(s + 1);
            }
        }
        if let Some((start, last_diff)) = diff_ptr_cache_range(&raws, max_slot, &mut cache.vs_srvs)
        {
            // SAFETY: Non-null entries in `raws[start..=last_diff]` borrow `srv_joint_identity`
            // owned by `self.states` for the duration of this call.
            unsafe {
                with_raw_com_slice::<ID3D11ShaderResourceView>(&raws[start..=last_diff], |srvs| {
                    self.gpu.ctx.VSSetShaderResources(start as u32, Some(srvs));
                });
            }
        }
    }

    fn build_cb_stage_bindings(
        &self,
        batch: &PreparedBatch,
        cbs: &[(u32, CbRole)],
        inst: InstancingBindings<'_>,
    ) -> CbStageBindings<8> {
        let mut bind = CbStageBindings::EMPTY;
        for &(slot, role) in cbs {
            let s = slot as usize;
            if s < 8 {
                if role == CbRole::Instancing
                    && let Some(range) = inst.curr
                {
                    bind.raws[s] = range.buf.as_raw();
                    bind.firsts[s] = range.first_const;
                    bind.nums[s] = range.num_consts;
                } else if role == CbRole::PrevInstancing
                    && let Some(range) = inst.prev
                {
                    bind.raws[s] = range.buf.as_raw();
                    bind.firsts[s] = range.first_const;
                    bind.nums[s] = range.num_consts;
                } else {
                    bind.raws[s] = self.resolve_batch_cb(batch, role).as_raw();
                }
                bind.max_slot = bind.max_slot.max(s + 1);
            }
        }
        bind
    }

    pub(super) fn bind_cb_list_cached(
        &self,
        batch: &PreparedBatch,
        vs_cbs: &[(u32, CbRole)],
        ps_cbs: Option<&[(u32, CbRole)]>,
        inst: InstancingBindings<'_>,
        cache: &mut PipelineBindCache,
    ) {
        let ctx1 = (inst.curr.is_some() || inst.prev.is_some())
            .then(|| self.scratch.device_context1(&self.gpu.ctx))
            .flatten();
        let vs_bind = self.build_cb_stage_bindings(batch, vs_cbs, inst);
        if vs_bind.max_slot > 0 {
            apply_cb_stage_bindings(&self.gpu.ctx, ctx1, true, &vs_bind, &mut cache.vs_cbs);
        }

        if let Some(ps_list) = ps_cbs {
            let ps_bind = self.build_cb_stage_bindings(batch, ps_list, inst);
            if ps_bind.max_slot > 0 {
                apply_cb_stage_bindings(&self.gpu.ctx, ctx1, false, &ps_bind, &mut cache.ps_cbs);
            }
        }
    }

    fn resolve_sys_srv(&self, role: SysTexRole) -> &ID3D11ShaderResourceView {
        match role {
            SysTexRole::Depth => &self.gpu.targets.depth_copy_srv,
            SysTexRole::VPosition => &self.gpu.targets.view_pos_srv,
            SysTexRole::LightDiffuse => self
                .gpu
                .active_bank1()
                .map_or(&self.gpu.targets.light_diff_srv, |bank1| {
                    &bank1.light_diff_srv
                }),
            SysTexRole::LightSpecular => self
                .gpu
                .active_bank1()
                .map_or(&self.gpu.targets.light_spec_srv, |bank1| {
                    &bank1.light_spec_srv
                }),
            SysTexRole::ReflectionArray => &self.scene_gpu.reflection_srv,
            SysTexRole::ReflectionCube => &self.scene_gpu.reflection_cube_srv,
            SysTexRole::WaterReflectionMap => self
                .ssr
                .water_reflection_srv()
                .unwrap_or(&self.states.sss_zero_srv),
            SysTexRole::RefractionMap => &self.gpu.targets.hdr_copy_srv,
            SysTexRole::Caustics3D => &self.states.sys_tex.caustics_3d,
            SysTexRole::Caustics02 => &self.states.sys_tex.caustics02,
            SysTexRole::WaterFresnel => &self.states.sys_tex.fresnel,
            SysTexRole::WaterDistortion => &self.states.sys_tex.distortion,
            SysTexRole::WaterNoise => &self.states.sys_tex.noise,
            SysTexRole::Dither => &self.states.sys_tex.dither,
            SysTexRole::BlueNoise => self
                .states
                .sys_tex
                .blue_noise_for_frame(self.history.frame_index),
            SysTexRole::SssKernel => &self.states.sys_tex.sss_kernel,
            SysTexRole::DetailNormal => &self.states.sys_tex.detail_normal,
            SysTexRole::DetailColor => &self.states.sys_tex.detail_color,
        }
    }

    fn resolve_sys_sampler(&self, role: SysTexRole) -> &ID3D11SamplerState {
        match role {
            SysTexRole::Depth
            | SysTexRole::VPosition
            | SysTexRole::LightDiffuse
            | SysTexRole::LightSpecular => &self.states.point_clamp,
            SysTexRole::ReflectionArray
            | SysTexRole::ReflectionCube
            | SysTexRole::WaterReflectionMap
            | SysTexRole::RefractionMap
            | SysTexRole::WaterFresnel
            | SysTexRole::SssKernel => &self.states.linear_clamp,
            SysTexRole::Caustics3D
            | SysTexRole::Caustics02
            | SysTexRole::WaterDistortion
            | SysTexRole::DetailColor
            | SysTexRole::DetailNormal
            | SysTexRole::WaterNoise => &self.states.linear_wrap,
            SysTexRole::Dither | SysTexRole::BlueNoise => &self.states.point_wrap,
        }
    }

    pub(super) fn bind_ps_resources_cached(
        &self,
        res: &PsResourceBindings<'_>,
        cache: &mut PipelineBindCache,
    ) {
        let mut srv_raws = [null_mut::<c_void>(); 16];
        let mut srv_n = (res.max_srv as usize).min(16);
        for (dst, src) in srv_raws[..srv_n].iter_mut().zip(&res.base_srvs[..srv_n]) {
            *dst = src.as_ref().map_or(null_mut(), Interface::as_raw);
        }
        for &(slot, role) in res.sys_tex_slots {
            let s = slot as usize;
            if s < 16 {
                srv_raws[s] = self.resolve_sys_srv(role).as_raw();
                srv_n = srv_n.max(s + 1);
            }
        }
        if let Some((start, srv_last)) = diff_ptr_cache_range(&srv_raws, srv_n, &mut cache.ps_srvs)
        {
            // SAFETY: Non-null entries in `srv_raws[start..=srv_last]` borrow live SRVs from
            // `res.base_srvs` or `self` for the duration of this call.
            unsafe {
                with_raw_com_slice::<ID3D11ShaderResourceView>(
                    &srv_raws[start..=srv_last],
                    |srvs| {
                        self.gpu.ctx.PSSetShaderResources(start as u32, Some(srvs));
                    },
                );
            }
        }

        let mut samp_raws = [null_mut::<c_void>(); 16];
        let mut samp_n = (res.max_samp as usize).min(16);
        for (dst, src) in samp_raws[..samp_n]
            .iter_mut()
            .zip(&res.base_samps[..samp_n])
        {
            *dst = src.as_ref().map_or(null_mut(), Interface::as_raw);
        }
        for &(slot, role) in res.sys_sampler_slots {
            let s = slot as usize;
            if s < 16 {
                samp_raws[s] = self.resolve_sys_sampler(role).as_raw();
                samp_n = samp_n.max(s + 1);
            }
        }
        if let Some((start, samp_last)) =
            diff_ptr_cache_range(&samp_raws, samp_n, &mut cache.ps_samplers)
        {
            // SAFETY: Non-null entries in `samp_raws[start..=samp_last]` borrow live samplers
            // from `res.base_samps` or `self.states` for the duration of this call.
            unsafe {
                with_raw_com_slice::<ID3D11SamplerState>(&samp_raws[start..=samp_last], |samps| {
                    self.gpu.ctx.PSSetSamplers(start as u32, Some(samps));
                });
            }
        }
    }

    pub(super) fn bind_pipeline_geometry_and_shaders(
        &self,
        batch: &PreparedBatch,
        rs: &ID3D11RasterizerState,
        layout: &ID3D11InputLayout,
        vs: &ID3D11VertexShader,
        ps: Option<&ID3D11PixelShader>,
        cache: &mut PipelineBindCache,
    ) {
        let rs_ptr = rs.as_raw() as usize;
        let layout_ptr = layout.as_raw() as usize;
        let vs_ptr = vs.as_raw() as usize;
        let ps_ptr = ps.map_or(0, |shader| shader.as_raw() as usize);
        let vb_key = (
            batch.vb.as_raw() as usize,
            batch.vb_offsets,
            batch.vb_strides,
        );
        let ib_ptr = batch.ib.as_raw() as usize;

        // SAFETY: The batch and `self.states` retain the rasterizer state, input layout, shaders,
        // and u16 index buffer for the duration of this draw setup.
        unsafe {
            if cache.rs_ptr != rs_ptr {
                self.gpu.ctx.RSSetState(rs);
                cache.rs_ptr = rs_ptr;
            }
            if cache.layout_ptr != layout_ptr {
                self.gpu.ctx.IASetInputLayout(layout);
                cache.layout_ptr = layout_ptr;
            }
            if cache.ib_ptr != ib_ptr {
                self.gpu
                    .ctx
                    .IASetIndexBuffer(&batch.ib, DXGI_FORMAT_R16_UINT, 0);
                cache.ib_ptr = ib_ptr;
            }
            if cache.vs_ptr != vs_ptr {
                self.gpu.ctx.VSSetShader(vs, None);
                cache.vs_ptr = vs_ptr;
            }
            if let Some(ps_shader) = ps
                && cache.ps_ptr != ps_ptr
            {
                self.gpu.ctx.PSSetShader(ps_shader, None);
                cache.ps_ptr = ps_ptr;
            }
        }
        if cache.vb_key != vb_key {
            bind_vertex_buffers_raw(
                &self.gpu.ctx,
                &batch.vb,
                &batch.vb_strides,
                &batch.vb_offsets,
            );
            cache.vb_key = vb_key;
        }
    }

    pub(super) fn prepare_batch_pipeline_cached(
        &self,
        batch: &PreparedBatch,
        options: RenderOptions,
        bind_ps: bool,
        inst: InstancingBindings<'_>,
        cache: &mut PipelineBindCache,
    ) {
        let rs = if options.scene.debug_mode == 7 {
            &self.states.raster.wireframe
        } else if batch.two_sided {
            &self.states.raster.cull_none
        } else {
            &self.states.raster.cull_back
        };

        self.bind_pipeline_geometry_and_shaders(
            batch,
            rs,
            &batch.layout,
            &batch.vs,
            bind_ps.then_some(&batch.ps),
            cache,
        );

        self.bind_cb_list_cached(
            batch,
            &batch.vs_cbs,
            bind_ps.then_some(&batch.ps_cbs[..]),
            inst,
            cache,
        );
        self.bind_vs_sys_srvs_cached(&batch.vs_sys_srvs, cache);
    }
}
