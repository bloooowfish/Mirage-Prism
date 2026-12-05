mod layouts;
mod loader;
mod params;
mod scene_keys;

pub use layouts::{ApricotPowderVertex, ApricotShapeVertex};
pub(crate) use loader::{ALL_APRICOT_PATHS, kind_slot_index};
pub use loader::{
    APRICOT_DECAL_SHPK_PATHS, APRICOT_SAMPLER_DOF_LUT, APRICOT_SAMPLER_TONEMAP, APRICOT_SHPK_PATHS,
    ApricotCbSlot, ApricotNeededKinds, ApricotTexSlot, CompiledApricotPs, CompiledApricotVs,
    LoadedApricotPackage,
};
pub use params::{
    pack_apricot_decal_specific, pack_apricot_document_params, pack_apricot_dof_coc_param,
    pack_apricot_instance_extra, pack_apricot_mat4, pack_apricot_model_light_params,
    pack_apricot_model_specific, pack_apricot_per_instance, pack_apricot_ps_parameters,
    pack_apricot_shading_params, pack_apricot_tonemap_param, pack_apricot_uv_transform,
};
pub use scene_keys::*;

use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::sync::Arc;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, ID3D11Buffer, ID3D11Device, ID3D11InputLayout,
    ID3D11RenderTargetView, ID3D11ShaderResourceView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use super::shader::MAX_QUAD_VERTS;
use crate::assets::shpk::ShpkPackage;
use crate::assets::{FastSqPack, GameAssets};
use crate::renderer::d3d_helpers::{create_dynamic_cb, create_rt_target};
use crate::renderer::gpu_cache::create_immutable_buffer;
use layouts::{
    build_decal_layout, build_model_layout, build_powder_layout, build_shape_layout,
    create_decal_geometry, create_dynamic_vb, create_identity_dof_lut,
};
use loader::load_apricot_packages;

pub struct NativeApricotShaders {
    device: ID3D11Device,
    pub(crate) fast: Arc<FastSqPack>,
    pub(crate) slots: [Option<LoadedApricotPackage>; 6],
    pub(crate) runtime_failures: HashSet<(ApricotShpkKind, ApricotSceneRequest)>,
    /// Frame-sized DoF mask, created the first time a DoF frame needs it.
    dof_mask: Option<(ID3D11RenderTargetView, ID3D11ShaderResourceView)>,
    dof_mask_size: (u32, u32),
    pub dof_lut_srv: ID3D11ShaderResourceView,
    pub model_layout: ID3D11InputLayout,
    pub powder_layout: ID3D11InputLayout,
    pub shape_layout: ID3D11InputLayout,
    pub decal_layout: ID3D11InputLayout,
    pub powder_vb: ID3D11Buffer,
    pub shape_vb: ID3D11Buffer,
    pub decal_vb: ID3D11Buffer,
    pub decal_ib: ID3D11Buffer,
    pub cb_vs_view_proj: ID3D11Buffer,
    pub cb_vs_proj_inv: ID3D11Buffer,
    pub cb_vs_per_instance: ID3D11Buffer,
    pub cb_ps_view_proj_inv: ID3D11Buffer,
    pub cb_ps_instance_extra: ID3D11Buffer,
    pub cb_ps_document: ID3D11Buffer,
    pub cb_ps_model_specific: ID3D11Buffer,
    pub cb_ps_model_light: ID3D11Buffer,
    pub cb_ps_tonemap: ID3D11Buffer,
    pub cb_ps_dof_coc: ID3D11Buffer,
    pub cb_ps_parameters: ID3D11Buffer,
    pub cb_ps_uv_transform: ID3D11Buffer,
    pub cb_ps_shading: ID3D11Buffer,
    pub cb_ps_decal_specific: ID3D11Buffer,
    pub cb_zero_fallback: ID3D11Buffer,
}

impl NativeApricotShaders {
    pub fn load(
        device: &ID3D11Device,
        assets: &GameAssets,
        width: u32,
        height: u32,
        needed: ApricotNeededKinds,
    ) -> Result<Self> {
        Self::load_with_packages(device, assets, (width, height), needed, HashMap::new())
    }

    /// [`Self::load`] reusing Apricot ShPks parsed ahead of time (keyed by package path).
    pub(crate) fn load_with_packages(
        device: &ID3D11Device,
        assets: &GameAssets,
        (width, height): (u32, u32),
        needed: ApricotNeededKinds,
        prefetched: HashMap<String, ShpkPackage>,
    ) -> Result<Self> {
        let fast = assets.fast_sqpack();
        let slots = load_apricot_packages(device, &fast, needed, prefetched)?;

        let dof_lut_srv = create_identity_dof_lut(device)?;

        let model_layout = build_model_layout(device, slots[2].as_ref())?;
        let powder_layout = build_powder_layout(device, slots[0].as_ref())?;
        let shape_layout = build_shape_layout(device, slots[1].as_ref())?;
        let decal_layout = build_decal_layout(device, slots[4].as_ref())?;

        let powder_vb =
            create_dynamic_vb(device, MAX_QUAD_VERTS * size_of::<ApricotPowderVertex>())?;
        let shape_vb = create_dynamic_vb(device, MAX_QUAD_VERTS * size_of::<ApricotShapeVertex>())?;
        let (decal_vb, decal_ib) = create_decal_geometry(device)?;

        let cb_zero_fallback = create_immutable_buffer(
            device,
            &[0u8; 400],
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;

        Ok(Self {
            device: device.clone(),
            fast,
            slots,
            runtime_failures: HashSet::new(),
            dof_mask: None,
            dof_mask_size: (width.max(1), height.max(1)),
            dof_lut_srv,
            model_layout,
            powder_layout,
            shape_layout,
            decal_layout,
            powder_vb,
            shape_vb,
            decal_vb,
            decal_ib,
            cb_vs_view_proj: create_dynamic_cb(device, 64)?,
            cb_vs_proj_inv: create_dynamic_cb(device, 64)?,
            cb_vs_per_instance: create_dynamic_cb(device, 96)?,
            cb_ps_view_proj_inv: create_dynamic_cb(device, 64)?,
            cb_ps_instance_extra: create_dynamic_cb(device, 32)?,
            cb_ps_document: create_dynamic_cb(device, 80)?,
            cb_ps_model_specific: create_dynamic_cb(device, 96)?,
            cb_ps_model_light: create_dynamic_cb(device, 112)?,
            cb_ps_tonemap: create_dynamic_cb(device, 16)?,
            cb_ps_dof_coc: create_dynamic_cb(device, 16)?,
            cb_ps_parameters: create_dynamic_cb(device, 16)?,
            cb_ps_uv_transform: create_dynamic_cb(device, 128)?,
            cb_ps_shading: create_dynamic_cb(device, 64)?,
            cb_ps_decal_specific: create_immutable_buffer(
                device,
                bytemuck::bytes_of(&pack_apricot_decal_specific([1.; 4], [1.; 4])),
                D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                0,
                0,
            )?,
            cb_zero_fallback,
        })
    }

    pub fn package(&self, kind: ApricotShpkKind) -> Result<&LoadedApricotPackage> {
        let index = kind_slot_index(kind);
        self.slots[index]
            .as_ref()
            .with_context(|| format!("Apricot package not prepared: {}", ALL_APRICOT_PATHS[index]))
    }

    pub fn package_mut(&mut self, kind: ApricotShpkKind) -> Result<&mut LoadedApricotPackage> {
        let index = kind_slot_index(kind);
        if self.slots[index].is_none() {
            let package = LoadedApricotPackage::load_from_fast(
                &self.device,
                &self.fast,
                ALL_APRICOT_PATHS[index],
            )?;
            self.slots[index] = Some(package);
        }
        self.slots[index]
            .as_mut()
            .context("Apricot package unavailable after loading")
    }

    pub(crate) fn prepare_variant(
        &mut self,
        device: &ID3D11Device,
        kind: ApricotShpkKind,
        request: ApricotSceneRequest,
    ) -> Result<(u32, u32)> {
        let package = self.package_mut(kind)?;
        let pair = package
            .resolve_and_compile(device, kind, request)
            .with_context(|| format!("Preparing {kind:?} Apricot variant {request:?}"))?;
        package.compiled(pair.0, pair.1)?;
        self.runtime_failures.remove(&(kind, request));
        Ok(pair)
    }

    /// An unanticipated frame-only selector can fail independently of other effects.
    pub(crate) fn variant_for_draw(
        &mut self,
        device: &ID3D11Device,
        kind: ApricotShpkKind,
        request: ApricotSceneRequest,
    ) -> Option<(u32, u32)> {
        if self.runtime_failures.contains(&(kind, request)) {
            return None;
        }
        let index = kind_slot_index(kind);
        let result = self.slots[index]
            .as_mut()
            .with_context(|| format!("Unprepared package {}", ALL_APRICOT_PATHS[index]))
            .and_then(|pkg| pkg.resolve_and_compile(device, kind, request));
        match result {
            Ok(pair) => Some(pair),
            Err(err) => {
                self.runtime_failures.insert((kind, request));
                tracing::warn!(target: "mirage_prism::renderer::d3d11",
                    count = self.runtime_failures.len(), error_kind = crate::diag::classify_core_error(&err),
                    "Skipping unavailable VFX shader variant");
                None
            }
        }
    }

    pub fn cb_for_slot(&self, slot: ApricotCbSlot) -> &ID3D11Buffer {
        match slot {
            ApricotCbSlot::VsViewProj => &self.cb_vs_view_proj,
            ApricotCbSlot::VsProjInv => &self.cb_vs_proj_inv,
            ApricotCbSlot::VsPerInstance => &self.cb_vs_per_instance,
            ApricotCbSlot::PsViewProjInv => &self.cb_ps_view_proj_inv,
            ApricotCbSlot::PsInstanceExtra => &self.cb_ps_instance_extra,
            ApricotCbSlot::PsDocument => &self.cb_ps_document,
            ApricotCbSlot::PsModelSpecific => &self.cb_ps_model_specific,
            ApricotCbSlot::PsModelLight => &self.cb_ps_model_light,
            ApricotCbSlot::PsToneMap => &self.cb_ps_tonemap,
            ApricotCbSlot::PsDofCoc => &self.cb_ps_dof_coc,
            ApricotCbSlot::PsParameters => &self.cb_ps_parameters,
            ApricotCbSlot::PsUvTransform => &self.cb_ps_uv_transform,
            ApricotCbSlot::PsShading => &self.cb_ps_shading,
            ApricotCbSlot::PsDecalSpecific => &self.cb_ps_decal_specific,
            ApricotCbSlot::ZeroFallback => &self.cb_zero_fallback,
        }
    }

    /// Drops the DoF mask; the next DoF frame recreates it at the new size.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.dof_mask = None;
        self.dof_mask_size = (width.max(1), height.max(1));
    }

    /// Creates the DoF mask on the first frame that renders depth of field.
    pub fn ensure_dof_mask(&mut self) -> Result<()> {
        if self.dof_mask.is_none() {
            let (width, height) = self.dof_mask_size;
            let (_, rtv, srv) =
                create_rt_target(&self.device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
            self.dof_mask = Some((rtv, srv));
        }
        Ok(())
    }

    pub fn dof_mask_rtv(&self) -> Option<&ID3D11RenderTargetView> {
        self.dof_mask.as_ref().map(|(rtv, _)| rtv)
    }

    pub fn dof_mask_srv(&self) -> Option<&ID3D11ShaderResourceView> {
        self.dof_mask.as_ref().map(|(_, srv)| srv)
    }
}
