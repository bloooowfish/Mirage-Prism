use anyhow::{Context, Result, anyhow};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, ID3D11Buffer, ID3D11Device, ID3D11PixelShader, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11VertexShader,
};

use crate::assets::GameAssets;
use crate::assets::mtrl::MtrlFile;
use crate::assets::shpk::{NodePass, PASS_G_OPAQUE, StageResource};
use crate::renderer::shaders::ShaderCache;

use super::GpuCache;
use super::material_select::{
    SelectedMaterialPasses, extract_decal_material_params, extract_water_refraction_color,
    select_material_passes, shpk_full_path,
};
use super::slots::{
    BuiltPassBinding, CbRole, MaterialPassBinding, SysTexRole, VsSrvRole, classify_sys_role,
    extract_cutout_binding,
};
use super::textures::create_immutable_buffer;

#[derive(Clone)]
pub struct GpuMaterial {
    pub shpk_path: String,
    pub vs_index: u32,
    pub ps_index: u32,
    pub non_dither_ps_index: Option<u32>,
    pub vs: ID3D11VertexShader,
    pub ps: ID3D11PixelShader,
    pub material_cb: ID3D11Buffer,
    pub two_sided: bool,
    pub shadow_material_selector: u32,
    pub is_transparent: bool,
    pub is_water: bool,
    pub is_lightshaft: bool,
    pub is_decal: bool,
    pub caustics_refract_rgb: [f32; 3],
    pub decal_param: [f32; 4],
    pub decal_mat0: [f32; 4],
    pub decal_mat1: [f32; 4],
    pub vs_sys_srvs: Vec<(u32, VsSrvRole)>,
    pub sys_tex_slots: Vec<(u32, SysTexRole)>,
    pub sys_sampler_slots: Vec<(u32, SysTexRole)>,
    pub ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    pub ps_samplers: [Option<ID3D11SamplerState>; 16],
    pub ps_sampler_uv_modes: [Option<(u8, u8)>; 16],
    pub max_srv_slot: u32,
    pub max_sampler_slot: u32,
    pub cutout_srv: Option<ID3D11ShaderResourceView>,
    pub cutout_sampler: Option<ID3D11SamplerState>,
    pub cutout_sampler_uv_mode: Option<(u8, u8)>,
    pub vs_cbs: Vec<(u32, CbRole)>,
    pub ps_cbs: Vec<(u32, CbRole)>,
    pub water_g_semi: Option<MaterialPassBinding>,
    pub water_light_semi: Option<MaterialPassBinding>,
    pub water_rlr: Option<MaterialPassBinding>,
    pub texture_paths: Vec<String>,
}

struct PassBindSpec<'a> {
    device: &'a ID3D11Device,
    assets: &'a mut GameAssets,
    shaders: &'a mut ShaderCache,
    mtrl: &'a MtrlFile,
    shpk_path: &'a str,
    pass: NodePass,
    extract_cutout: bool,
}

struct PassStageDecls {
    vs_cbs: Vec<StageResource>,
    vs_textures: Vec<StageResource>,
    ps_cbs: Vec<StageResource>,
    ps_samplers: Vec<StageResource>,
    ps_textures: Vec<StageResource>,
}

struct PsBindingSlots {
    ps_srvs: [Option<ID3D11ShaderResourceView>; 16],
    ps_samplers: [Option<ID3D11SamplerState>; 16],
    ps_sampler_uv_modes: [Option<(u8, u8)>; 16],
    sys_tex_slots: Vec<(u32, SysTexRole)>,
    sys_sampler_slots: Vec<(u32, SysTexRole)>,
    max_srv_slot: u32,
    max_sampler_slot: u32,
}

fn extract_pass_stage_decls(
    shaders: &ShaderCache,
    shpk_path: &str,
    pass: NodePass,
) -> Result<Option<PassStageDecls>> {
    let pkg = shaders
        .get_shpk(shpk_path)
        .ok_or_else(|| anyhow!("Missing loaded shpk {shpk_path}"))?;
    let Some(vs_stage) = pkg.vertex_shaders.get(pass.vs_index as usize) else {
        return Ok(None);
    };
    let Some(ps_stage) = pkg.pixel_shaders.get(pass.ps_index as usize) else {
        return Ok(None);
    };
    Ok(Some(PassStageDecls {
        vs_cbs: vs_stage.cbs.clone(),
        vs_textures: vs_stage.textures.clone(),
        ps_cbs: ps_stage.cbs.clone(),
        ps_samplers: ps_stage.samplers.clone(),
        ps_textures: ps_stage.textures.clone(),
    }))
}

struct SelectedPassesAndCb {
    passes: SelectedMaterialPasses,
    non_dither_ps_index: Option<u32>,
    cb_bytes: Vec<u8>,
}

fn select_passes_and_cb(
    shaders: &ShaderCache,
    mtrl: &MtrlFile,
    shpk_path: &str,
    enable_dither: bool,
    movable: bool,
) -> Result<Option<SelectedPassesAndCb>> {
    let is_water = shpk_path.ends_with("water.shpk");
    let is_lightshaft = shpk_path.ends_with("lightshaft.shpk");
    let is_decal = shpk_path.ends_with("bgdecal.shpk");
    let pkg = shaders
        .get_shpk(shpk_path)
        .ok_or_else(|| anyhow!("Missing loaded shpk {shpk_path}"))?;
    let Some(passes) = select_material_passes(pkg, mtrl, shpk_path, enable_dither, movable) else {
        return Ok(None);
    };
    let non_dither_ps_index = if enable_dither && !is_water && !is_lightshaft && !is_decal {
        select_material_passes(pkg, mtrl, shpk_path, false, movable).map(|p| p.primary.ps_index)
    } else {
        None
    };
    let cb_bytes = pkg.build_material_cb(&mtrl.constants, &mtrl.shader_values);
    Ok(Some(SelectedPassesAndCb {
        passes,
        non_dither_ps_index,
        cb_bytes,
    }))
}

impl GpuCache {
    pub fn get_or_load_material(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
    ) -> Result<Option<&GpuMaterial>> {
        self.get_or_load_material_variant(device, assets, shaders, mtrl_path, false, false)
    }

    pub fn get_or_load_material_variant(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
        enable_dither: bool,
        movable: bool,
    ) -> Result<Option<&GpuMaterial>> {
        let generation = self.bump_gen();
        let key = (mtrl_path.to_string(), enable_dither, movable);
        if !self.materials.contains_key(&key) {
            let loaded =
                self.build_material(device, assets, shaders, mtrl_path, enable_dither, movable)?;
            if loaded.is_none() {
                self.skipped_materials.push(mtrl_path.to_string());
            }
            self.materials.insert(key.clone(), loaded);
        }
        self.material_last_used.insert(key.clone(), generation);
        Ok(self.materials.get(&key).and_then(|o| o.as_ref()))
    }

    fn populate_ps_slots(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        mtrl: &MtrlFile,
        ps_samplers_decl: &[StageResource],
        ps_textures_decl: &[StageResource],
    ) -> Result<PsBindingSlots> {
        let mut slots = PsBindingSlots {
            ps_srvs: Default::default(),
            ps_samplers: Default::default(),
            ps_sampler_uv_modes: [None; 16],
            sys_tex_slots: Vec::new(),
            sys_sampler_slots: Vec::new(),
            max_srv_slot: 0,
            max_sampler_slot: 0,
        };

        for decl in ps_samplers_decl {
            let slot = usize::from(decl.slot);
            if slot >= 16 {
                continue;
            }
            if let Some(role) = classify_sys_role(decl, mtrl) {
                slots.sys_sampler_slots.push((decl.slot as u32, role));
            }
            slots.max_sampler_slot = slots.max_sampler_slot.max(slot as u32 + 1);
            if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id) {
                let u_mode = (ms.flags & 0x3) as u8;
                let v_mode = ((ms.flags >> 2) & 0x3) as u8;
                let samp = self.get_or_create_sampler(device, u_mode, v_mode)?;
                slots.ps_samplers[slot] = Some(samp);
                slots.ps_sampler_uv_modes[slot] = Some((u_mode, v_mode));
                if slots.ps_srvs[slot].is_none()
                    && let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
                    && !tex_path.is_empty()
                {
                    let srv = self.get_or_load_texture(device, assets, tex_path)?;
                    slots.ps_srvs[slot] = Some(srv);
                    slots.max_srv_slot = slots.max_srv_slot.max(slot as u32 + 1);
                }
            } else {
                slots.ps_samplers[slot] = Some(self.default_wrap_sampler.clone());
                slots.ps_sampler_uv_modes[slot] = Some((0, 0));
            }
        }

        for decl in ps_textures_decl {
            let slot = usize::from(decl.slot);
            if slot >= 16 {
                continue;
            }
            if let Some(role) = classify_sys_role(decl, mtrl) {
                slots.sys_tex_slots.push((decl.slot as u32, role));
            }
            slots.max_srv_slot = slots.max_srv_slot.max(slot as u32 + 1);
            if let Some(ms) = mtrl.samplers.iter().find(|s| s.id == decl.id) {
                if let Some(tex_path) = mtrl.texture_paths.get(usize::from(ms.texture_index))
                    && !tex_path.is_empty()
                {
                    let srv = self.get_or_load_texture(device, assets, tex_path)?;
                    slots.ps_srvs[slot] = Some(srv);
                }
                if slots.ps_samplers[slot].is_none() {
                    let u_mode = (ms.flags & 0x3) as u8;
                    let v_mode = ((ms.flags >> 2) & 0x3) as u8;
                    slots.ps_samplers[slot] =
                        Some(self.get_or_create_sampler(device, u_mode, v_mode)?);
                    slots.ps_sampler_uv_modes[slot] = Some((u_mode, v_mode));
                    slots.max_sampler_slot = slots.max_sampler_slot.max(slot as u32 + 1);
                }
            }
            if slots.ps_srvs[slot].is_none() {
                slots.ps_srvs[slot] = Some(self.fallback_for_decl(decl));
            }
        }

        for slot in 0..(slots.max_srv_slot as usize) {
            if slots.ps_srvs[slot].is_some() && slots.ps_samplers[slot].is_none() {
                slots.ps_samplers[slot] = Some(self.default_wrap_sampler.clone());
                slots.ps_sampler_uv_modes[slot] = Some((0, 0));
                slots.max_sampler_slot = slots.max_sampler_slot.max(slot as u32 + 1);
            }
        }

        Ok(slots)
    }

    fn build_pass_binding(&mut self, spec: PassBindSpec<'_>) -> Result<Option<BuiltPassBinding>> {
        let Some(decls) = extract_pass_stage_decls(spec.shaders, spec.shpk_path, spec.pass)? else {
            return Ok(None);
        };
        let vs_sys_srvs: Vec<(u32, VsSrvRole)> = decls
            .vs_textures
            .iter()
            .filter_map(|t| VsSrvRole::from_name(&t.name).map(|role| (u32::from(t.slot), role)))
            .collect();

        let vs = spec
            .shaders
            .get_or_create_vs(spec.device, spec.shpk_path, spec.pass.vs_index)?;
        let ps = spec
            .shaders
            .get_or_create_ps(spec.device, spec.shpk_path, spec.pass.ps_index)?;

        let slots = self.populate_ps_slots(
            spec.device,
            spec.assets,
            spec.mtrl,
            &decls.ps_samplers,
            &decls.ps_textures,
        )?;

        let (cutout_srv, cutout_sampler, cutout_sampler_uv_mode) = if spec.extract_cutout {
            extract_cutout_binding(
                &decls.ps_textures,
                &decls.ps_samplers,
                &slots.ps_srvs,
                &slots.ps_samplers,
                &slots.ps_sampler_uv_modes,
            )
        } else {
            (None, None, None)
        };

        let binding = MaterialPassBinding {
            vs_index: spec.pass.vs_index,
            ps_index: spec.pass.ps_index,
            vs,
            ps,
            vs_sys_srvs,
            sys_tex_slots: slots.sys_tex_slots,
            sys_sampler_slots: slots.sys_sampler_slots,
            ps_srvs: slots.ps_srvs,
            ps_samplers: slots.ps_samplers,
            ps_sampler_uv_modes: slots.ps_sampler_uv_modes,
            max_srv_slot: slots.max_srv_slot,
            max_sampler_slot: slots.max_sampler_slot,
            vs_cbs: decls
                .vs_cbs
                .iter()
                .map(|c| (u32::from(c.slot), CbRole::from_name(&c.name)))
                .collect(),
            ps_cbs: decls
                .ps_cbs
                .iter()
                .map(|c| (u32::from(c.slot), CbRole::from_name(&c.name)))
                .collect(),
        };
        Ok(Some((
            binding,
            cutout_srv,
            cutout_sampler,
            cutout_sampler_uv_mode,
        )))
    }

    fn build_material(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        shaders: &mut ShaderCache,
        mtrl_path: &str,
        enable_dither: bool,
        movable: bool,
    ) -> Result<Option<GpuMaterial>> {
        let mtrl = if let Some(cached) = self.prefetched_mtrls.get(mtrl_path) {
            cached.clone()
        } else {
            let bytes = assets
                .read_bytes(mtrl_path)
                .with_context(|| format!("Reading MTRL {mtrl_path}"))?;
            MtrlFile::parse(&bytes).with_context(|| format!("Parsing MTRL {mtrl_path}"))?
        };

        let shpk_path = shpk_full_path(&mtrl.shpk_name);
        shaders.load_shpk(assets, &shpk_path)?;

        let is_water = shpk_path.ends_with("water.shpk");
        let is_lightshaft = shpk_path.ends_with("lightshaft.shpk");
        let is_decal = shpk_path.ends_with("bgdecal.shpk");
        let Some(SelectedPassesAndCb {
            passes: selected,
            non_dither_ps_index,
            cb_bytes: material_cb_bytes,
        }) = select_passes_and_cb(shaders, &mtrl, &shpk_path, enable_dither, movable)?
        else {
            return Ok(None);
        };
        let SelectedMaterialPasses {
            primary: pass,
            g_semi: g_semi_pass,
            l_semi: l_semi_pass,
            rlr: rlr_pass,
        } = selected;

        let Some((main_bind, cutout_srv, cutout_sampler, cutout_sampler_uv_mode)) = self
            .build_pass_binding(PassBindSpec {
                device,
                assets,
                shaders,
                mtrl: &mtrl,
                shpk_path: &shpk_path,
                pass,
                extract_cutout: true,
            })?
        else {
            return Ok(None);
        };
        let water_g_semi = match g_semi_pass {
            Some(p) => self
                .build_pass_binding(PassBindSpec {
                    device,
                    assets,
                    shaders,
                    mtrl: &mtrl,
                    shpk_path: &shpk_path,
                    pass: p,
                    extract_cutout: false,
                })?
                .map(|(b, _, _, _)| b),
            None => None,
        };
        let water_light_semi = match l_semi_pass {
            Some(p) => self
                .build_pass_binding(PassBindSpec {
                    device,
                    assets,
                    shaders,
                    mtrl: &mtrl,
                    shpk_path: &shpk_path,
                    pass: p,
                    extract_cutout: false,
                })?
                .map(|(b, _, _, _)| b),
            None => None,
        };
        let water_rlr = match rlr_pass {
            Some(p) => self
                .build_pass_binding(PassBindSpec {
                    device,
                    assets,
                    shaders,
                    mtrl: &mtrl,
                    shpk_path: &shpk_path,
                    pass: p,
                    extract_cutout: false,
                })?
                .map(|(b, _, _, _)| b),
            None => None,
        };

        let mut padded_cb = material_cb_bytes;
        let target_len = padded_cb.len().max(16).div_ceil(16) * 16;
        padded_cb.resize(target_len, 0);
        let material_cb = create_immutable_buffer(
            device,
            &padded_cb,
            D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            0,
            0,
        )?;

        let two_sided = (mtrl.material_flags & 0x01) == 0;
        let is_transparent = pass.pass_id != PASS_G_OPAQUE;
        let caustics_refract_rgb = if is_water {
            extract_water_refraction_color(&padded_cb)
        } else {
            [0.55, 0.78, 0.88]
        };
        let (decal_param, decal_mat0, decal_mat1) = if is_decal {
            extract_decal_material_params(&padded_cb)
        } else {
            ([0.0, 1.0, 1.0, 0.5], [1.0, 1.0, 1.0, 128.0], [0.0; 4])
        };

        Ok(Some(GpuMaterial {
            shpk_path,
            vs_index: main_bind.vs_index,
            ps_index: main_bind.ps_index,
            non_dither_ps_index,
            vs: main_bind.vs,
            ps: main_bind.ps,
            material_cb,
            two_sided,
            shadow_material_selector: (mtrl.data_flags >> 2) & 3,
            is_transparent,
            is_water,
            is_lightshaft,
            is_decal,
            caustics_refract_rgb,
            decal_param,
            decal_mat0,
            decal_mat1,
            vs_sys_srvs: main_bind.vs_sys_srvs,
            sys_tex_slots: main_bind.sys_tex_slots,
            sys_sampler_slots: main_bind.sys_sampler_slots,
            ps_srvs: main_bind.ps_srvs,
            ps_samplers: main_bind.ps_samplers,
            ps_sampler_uv_modes: main_bind.ps_sampler_uv_modes,
            max_srv_slot: main_bind.max_srv_slot,
            max_sampler_slot: main_bind.max_sampler_slot,
            cutout_srv,
            cutout_sampler,
            cutout_sampler_uv_mode,
            vs_cbs: main_bind.vs_cbs,
            ps_cbs: main_bind.ps_cbs,
            water_g_semi,
            water_light_semi,
            water_rlr,
            texture_paths: mtrl
                .texture_paths
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect(),
        }))
    }

    fn fallback_for_decl(&self, decl: &StageResource) -> ID3D11ShaderResourceView {
        if decl.name.contains("Normal") || decl.name.contains("normal") {
            self.flat_normal_srv.clone()
        } else if decl.name.contains("Specular") || decl.name.contains("Mask") {
            self.mid_spec_srv.clone()
        } else {
            self.white_srv.clone()
        }
    }
}
