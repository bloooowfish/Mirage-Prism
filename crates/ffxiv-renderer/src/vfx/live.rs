use std::collections::{HashMap, HashSet};

use anyhow::Result;
use glam::{Mat4, Vec4};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::assets::GameAssets;
use crate::assets::avfx::AvfxParticleDesc;
use crate::renderer::gpu_cache::GpuCache;
use crate::renderer::vfx::material::blend_sort_rank;
use crate::renderer::vfx::prepare::{SceneEmitters, compute_vfx_masks};
use crate::renderer::vfx::{VfxDecalDraw, VfxModelDraw, VfxQuadEmitter, VfxRenderer};
use crate::scene::{OwnerTag, VfxInstance};

#[derive(Default)]
pub(super) struct VfxOwnerSlots {
    pub(super) parent_anims: Vec<usize>,
    pub(super) models: Vec<usize>,
    pub(super) quads: Vec<usize>,
    pub(super) decals: Vec<usize>,
}

pub(crate) struct VfxLiveIo<'a> {
    pub(crate) device: &'a ID3D11Device,
    pub(crate) assets: &'a mut GameAssets,
    pub(crate) gpu: &'a mut GpuCache,
}

/// All parent references are local to these vectors until publication.
pub(crate) struct PreparedVfxInstances {
    emitters: SceneEmitters,
    next_seed: usize,
}

impl PreparedVfxInstances {
    pub(crate) fn next_seed_index(&self) -> usize {
        self.next_seed
    }
}

fn update_model_from_eff_world(md: &mut VfxModelDraw, eff_world: Mat4) {
    md.base_world =
        eff_world * Mat4::from_translation(md.binder_vec) * md.desc.resolved.emit_parent;
    md.inst_world = md.base_world * md.static_emit_mat;
    md.world_origin = (md.inst_world * Vec4::W).truncate();
}

fn update_decal_from_eff_world(dd: &mut VfxDecalDraw, eff_world: Mat4) {
    dd.base_world =
        eff_world * Mat4::from_translation(dd.binder_vec) * dd.desc.resolved.emit_parent;
    dd.inst_world = dd.base_world * dd.static_emit_mat;
    dd.world_origin = (dd.inst_world * Vec4::W).truncate();
}

fn update_quad_from_eff_world(em: &mut VfxQuadEmitter, eff_world: Mat4) {
    em.base_world =
        eff_world * Mat4::from_translation(em.binder_vec) * em.desc.resolved.emit_parent;
    em.inst_world = em.base_world * em.static_emit_mat;
    em.inst_scale_x = em.inst_world.x_axis.truncate().length().clamp(0.05, 4.0);
    em.inst_scale_y = em.inst_world.y_axis.truncate().length().clamp(0.05, 4.0);
    em.world_pos = (em.inst_world
        * Vec4::new(
            em.desc.render.offset[0],
            em.desc.render.offset[1],
            em.desc.render.offset[2],
            1.0,
        ))
    .truncate();
}

fn collect_desc_textures(desc: &AvfxParticleDesc, out: &mut HashSet<String>) {
    for path in desc.textures.all_2d_paths() {
        out.insert(path.to_string());
    }
}

fn sort_vfx_draws(
    models: &mut [VfxModelDraw],
    quads: &mut [VfxQuadEmitter],
    decals: &mut [VfxDecalDraw],
) {
    models.sort_by(|a, b| {
        blend_sort_rank(a.desc.render.blend_kind)
            .cmp(&blend_sort_rank(b.desc.render.blend_kind))
            .then_with(|| {
                a.desc
                    .render
                    .depth_offset
                    .total_cmp(&b.desc.render.depth_offset)
            })
    });
    quads.sort_by(|a, b| {
        blend_sort_rank(a.desc.render.blend_kind)
            .cmp(&blend_sort_rank(b.desc.render.blend_kind))
            .then_with(|| {
                a.desc
                    .render
                    .depth_offset
                    .total_cmp(&b.desc.render.depth_offset)
            })
    });
    decals.sort_by(|a, b| {
        blend_sort_rank(a.desc.render.blend_kind)
            .cmp(&blend_sort_rank(b.desc.render.blend_kind))
            .then_with(|| {
                a.desc
                    .render
                    .depth_offset
                    .total_cmp(&b.desc.render.depth_offset)
            })
    });
}

fn safe_inverse(m: Mat4) -> Mat4 {
    if m.determinant().abs() > 1e-8 {
        m.inverse()
    } else {
        Mat4::IDENTITY
    }
}

impl VfxRenderer {
    fn refresh_live_metadata(&mut self) {
        let (bucket_mask, bucket_hdr_copy_mask, has_gbuffer_decals_flag) = compute_vfx_masks(
            &self.scene_state.model_draws,
            &self.quad_emitters,
            &self.decal_draws,
        );
        self.scene_state.bucket_mask = bucket_mask;
        self.scene_state.bucket_hdr_copy_mask = bucket_hdr_copy_mask;
        self.scene_state.has_gbuffer_decals_flag = has_gbuffer_decals_flag;
        self.emitter_count =
            self.scene_state.model_draws.len() + self.quad_emitters.len() + self.decal_draws.len();
        self.rebuild_owner_map();
    }

    fn rebuild_owner_map(&mut self) {
        self.scene_state.owner_map.clear();
        for (idx, pa) in self.parent_anims.iter().enumerate() {
            if pa.alive {
                self.scene_state
                    .owner_map
                    .entry(pa.owner)
                    .or_default()
                    .parent_anims
                    .push(idx);
            }
        }
        for (idx, md) in self.scene_state.model_draws.iter().enumerate() {
            self.scene_state
                .owner_map
                .entry(md.owner)
                .or_default()
                .models
                .push(idx);
        }
        for (idx, em) in self.quad_emitters.iter().enumerate() {
            self.scene_state
                .owner_map
                .entry(em.owner)
                .or_default()
                .quads
                .push(idx);
        }
        for (idx, dd) in self.decal_draws.iter().enumerate() {
            self.scene_state
                .owner_map
                .entry(dd.owner)
                .or_default()
                .decals
                .push(idx);
        }
    }

    /// Initializes owner-local VFX transforms and reverse owner map once live edit mode activates.
    pub(crate) fn init_live_owner_index(&mut self, owner_worlds: &HashMap<OwnerTag, Mat4>) {
        let inv_for = |owner: OwnerTag| -> Mat4 {
            owner_worlds
                .get(&owner)
                .copied()
                .map_or(Mat4::IDENTITY, safe_inverse)
        };
        for pa in &mut self.parent_anims {
            if pa.alive {
                pa.local_root_in_owner = inv_for(pa.owner) * pa.root_world;
            }
        }
        for md in &mut self.scene_state.model_draws {
            md.local_in_owner = inv_for(md.owner) * md.local_in_owner;
        }
        for em in &mut self.quad_emitters {
            em.local_in_owner = inv_for(em.owner) * em.local_in_owner;
        }
        for dd in &mut self.decal_draws {
            dd.local_in_owner = inv_for(dd.owner) * dd.local_in_owner;
        }
        self.rebuild_owner_map();
    }

    pub(crate) fn has_owner(&self, owner: OwnerTag) -> bool {
        self.scene_state.owner_map.contains_key(&owner)
    }

    pub(crate) fn set_owner_transforms_batch(&mut self, updates: &[(OwnerTag, Mat4)]) {
        let mut touched_anim = false;
        for &(owner, new_owner_world) in updates {
            let Some(slots) = self.scene_state.owner_map.get(&owner) else {
                continue;
            };
            for &pidx in &slots.parent_anims {
                let pa = &mut self.parent_anims[pidx];
                if pa.alive {
                    pa.root_world = new_owner_world * pa.local_root_in_owner;
                    touched_anim = true;
                }
            }
            for &idx in &slots.models {
                let md = &mut self.scene_state.model_draws[idx];
                if md.parent_anim_idx.is_none() {
                    let eff_world = new_owner_world * md.local_in_owner;
                    update_model_from_eff_world(md, eff_world);
                }
            }
            for &idx in &slots.quads {
                let em = &mut self.quad_emitters[idx];
                if em.parent_anim_idx.is_none() {
                    let eff_world = new_owner_world * em.local_in_owner;
                    update_quad_from_eff_world(em, eff_world);
                }
            }
            for &idx in &slots.decals {
                let dd = &mut self.decal_draws[idx];
                if dd.parent_anim_idx.is_none() {
                    let eff_world = new_owner_world * dd.local_in_owner;
                    update_decal_from_eff_world(dd, eff_world);
                }
            }
        }
        if touched_anim {
            self.scene_state.last_parent_anim_eval = None;
        }
    }

    pub(crate) fn set_owner_hidden(&mut self, owner: OwnerTag, hidden: bool) {
        let Some(slots) = self.scene_state.owner_map.get(&owner) else {
            return;
        };
        let mut touched_anim = false;
        for &pidx in &slots.parent_anims {
            let pa = &mut self.parent_anims[pidx];
            if pa.alive {
                pa.editor_hidden = hidden;
                pa.visible = !hidden;
                touched_anim = true;
            }
        }
        for &idx in &slots.models {
            let md = &mut self.scene_state.model_draws[idx];
            md.editor_hidden = hidden;
            md.visible = md.base_visible && !hidden;
        }
        for &idx in &slots.quads {
            let em = &mut self.quad_emitters[idx];
            em.editor_hidden = hidden;
            em.visible = em.base_visible && !hidden;
        }
        for &idx in &slots.decals {
            let dd = &mut self.decal_draws[idx];
            dd.editor_hidden = hidden;
            dd.visible = dd.base_visible && !hidden;
        }
        if touched_anim {
            self.scene_state.last_parent_anim_eval = None;
        }
    }

    pub(crate) fn remove_owner(&mut self, owner: OwnerTag) -> bool {
        let Some(slots) = self.scene_state.owner_map.remove(&owner) else {
            return false;
        };
        for pidx in slots.parent_anims {
            let pa = &mut self.parent_anims[pidx];
            if pa.alive {
                pa.alive = false;
                pa.visible = false;
                pa.anim_chain.clear();
                self.scene_state.free_parent_anims.push(pidx);
            }
        }
        self.scene_state.model_draws.retain(|md| md.owner != owner);
        self.quad_emitters.retain(|em| em.owner != owner);
        self.decal_draws.retain(|dd| dd.owner != owner);
        self.refresh_live_metadata();
        self.scene_state.last_parent_anim_eval = None;
        true
    }

    pub(crate) fn remove_owners(&mut self, owners: &std::collections::HashSet<OwnerTag>) -> usize {
        if owners.is_empty() {
            return 0;
        }
        let mut removed = 0usize;
        for &owner in owners {
            let Some(slots) = self.scene_state.owner_map.remove(&owner) else {
                continue;
            };
            removed += 1;
            for pidx in slots.parent_anims {
                let pa = &mut self.parent_anims[pidx];
                if pa.alive {
                    pa.alive = false;
                    pa.visible = false;
                    pa.anim_chain.clear();
                    self.scene_state.free_parent_anims.push(pidx);
                }
            }
        }
        if removed == 0 {
            return 0;
        }
        self.scene_state
            .model_draws
            .retain(|md| !owners.contains(&md.owner));
        self.quad_emitters.retain(|em| !owners.contains(&em.owner));
        self.decal_draws.retain(|dd| !owners.contains(&dd.owner));
        self.refresh_live_metadata();
        self.scene_state.last_parent_anim_eval = None;
        removed
    }

    pub(crate) fn next_seed_index(&self) -> usize {
        self.next_live_seed_idx
    }

    pub(crate) fn prepare_instances(
        &mut self,
        io: &mut VfxLiveIo<'_>,
        instances: &[VfxInstance],
        seed_offset: usize,
    ) -> Result<PreparedVfxInstances> {
        let emitters = SceneEmitters::prepare_with_seed_offset(
            io.device,
            io.assets,
            io.gpu,
            instances,
            &self.white_srv,
            seed_offset,
        )?;
        emitters.prepare_apricot(&mut self.native_apricot, io.device)?;
        let next_seed = if emitters.has_draws() {
            seed_offset.saturating_add(instances.len())
        } else {
            seed_offset
        };
        Ok(PreparedVfxInstances {
            emitters,
            next_seed,
        })
    }

    pub(crate) fn publish_owner_instances(
        &mut self,
        owner: OwnerTag,
        owner_world: Mat4,
        prepared: PreparedVfxInstances,
    ) -> bool {
        self.next_live_seed_idx = prepared.next_seed;
        let mut prepared = prepared.emitters;
        let inv_owner = safe_inverse(owner_world);

        let mut anim_remap = Vec::with_capacity(prepared.parent_anims.len());
        for mut pa in prepared.parent_anims.drain(..) {
            pa.owner = owner;
            pa.local_root_in_owner = inv_owner * pa.root_world;
            pa.alive = true;
            let dst_idx = if let Some(slot) = self.scene_state.free_parent_anims.pop() {
                self.parent_anims[slot] = pa;
                slot
            } else {
                let slot = self.parent_anims.len();
                self.parent_anims.push(pa);
                slot
            };
            anim_remap.push(dst_idx);
        }

        let added_models = !prepared.model_draws.is_empty();
        for mut md in prepared.model_draws.drain(..) {
            md.owner = owner;
            md.local_in_owner = inv_owner * md.local_in_owner;
            md.parent_anim_idx = md.parent_anim_idx.map(|i| anim_remap[i]);
            self.scene_state.model_draws.push(md);
        }
        let added_quads = !prepared.quad_emitters.is_empty();
        for mut em in prepared.quad_emitters.drain(..) {
            em.owner = owner;
            em.local_in_owner = inv_owner * em.local_in_owner;
            em.parent_anim_idx = em.parent_anim_idx.map(|i| anim_remap[i]);
            self.quad_emitters.push(em);
        }
        let added_decals = !prepared.decal_draws.is_empty();
        for mut dd in prepared.decal_draws.drain(..) {
            dd.owner = owner;
            dd.local_in_owner = inv_owner * dd.local_in_owner;
            dd.parent_anim_idx = dd.parent_anim_idx.map(|i| anim_remap[i]);
            self.decal_draws.push(dd);
        }

        if added_models || added_quads || added_decals {
            sort_vfx_draws(
                &mut self.scene_state.model_draws,
                &mut self.quad_emitters,
                &mut self.decal_draws,
            );
            self.refresh_live_metadata();
            self.scene_state.last_parent_anim_eval = None;
            return true;
        }
        false
    }

    pub(crate) fn publish_all_instances(
        &mut self,
        prepared: PreparedVfxInstances,
        owner_worlds: &HashMap<OwnerTag, Mat4>,
    ) {
        self.next_live_seed_idx = prepared.next_seed;
        let prepared = prepared.emitters;
        self.parent_anims = prepared.parent_anims;
        self.scene_state.free_parent_anims.clear();
        self.scene_state.model_draws = prepared.model_draws;
        self.quad_emitters = prepared.quad_emitters;
        self.decal_draws = prepared.decal_draws;
        self.scene_state.last_parent_anim_eval = None;
        self.init_live_owner_index(owner_worlds);
        self.refresh_live_metadata();
    }

    pub(crate) fn collect_active_texture_paths(&self, out: &mut HashSet<String>) {
        for md in &self.scene_state.model_draws {
            collect_desc_textures(&md.desc, out);
        }
        for em in &self.quad_emitters {
            collect_desc_textures(&em.desc, out);
        }
        for dd in &self.decal_draws {
            collect_desc_textures(&dd.desc, out);
        }
    }
}
