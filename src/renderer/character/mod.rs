//! Generic FFXIV 7.58 D3D11 Character Rendering Runtime (`CharacterGpuRuntime`) and
//! `Renderer` character lifecycle API.
//!
//! Lazily initialized ONLY when >= 1 character exists so scenes without characters incur
//! zero GPU allocations, zero CPU pose work, and zero draw calls.

mod glass;
mod materials;
mod overlay;
mod passes;
mod resources;
mod shadow;

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU64;

use anyhow::{Context, Result, anyhow};
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::ID3D11Buffer;

use self::materials::{CharaMaterialRequest, PreparedCharaMaterial, prepare_chara_material};
use self::resources::CharaSystemResources;
pub(in crate::renderer) use self::shadow::CharaShadowFaceParams;
use crate::assets::GameAssets;
use crate::assets::mdl::{RawMesh, RawSubmesh, RawVertexElement};
use crate::assets::skeleton::{JointMatrix3x4, MAX_SKIN_JOINTS};
use crate::renderer::Renderer;
use crate::scene::character::assemble::{
    AssembledCharacterPlan, assemble_character, resolve_part_material_paths,
};
use crate::scene::character::bounds::ray_character_bounds;
use crate::scene::character::material_plan::CharacterActorCbPlan;
use crate::scene::character::rig::CharacterRig;
use crate::scene::character::spec::{
    CharacterActorHandle, CharacterAnimSpec, CharacterAppearanceSpec, CharacterBounds,
    CharacterRayHit, CharacterSpawnSpec,
};

pub(in crate::renderer::character) struct PreparedCharaMeshDraw {
    pub(in crate::renderer::character) mdl_path: String,
    pub(in crate::renderer::character) vb: ID3D11Buffer,
    pub(in crate::renderer::character) ib: ID3D11Buffer,
    pub(in crate::renderer::character) mesh_elements: Vec<RawVertexElement>,
    pub(in crate::renderer::character) vertex_buffer_offsets: [u32; 3],
    pub(in crate::renderer::character) vertex_buffer_strides: [u8; 3],
    pub(in crate::renderer::character) vertex_stream_count: u8,
    pub(in crate::renderer::character) index_spans: Vec<(u32, u32)>,
    pub(in crate::renderer::character) skinned: bool,
    pub(in crate::renderer::character) mdl_bone_names: Vec<String>,
    pub(in crate::renderer::character) bone_table: Vec<u16>,
    pub(in crate::renderer::character) pbd_deform: Option<HashMap<String, Mat4>>,
    pub(in crate::renderer::character) mat: PreparedCharaMaterial,
}

pub(in crate::renderer::character) struct LiveCharacterActor {
    pub(in crate::renderer::character) handle: CharacterActorHandle,
    pub(in crate::renderer::character) user_tag: u64,
    pub(in crate::renderer::character) world: Mat4,
    pub(in crate::renderer::character) prev_world: Mat4,
    pub(in crate::renderer::character) effective_scale: f32,
    pub(in crate::renderer::character) visible: bool,
    pub(in crate::renderer::character) cast_shadows: bool,
    pub(in crate::renderer::character) anim: CharacterAnimSpec,
    pub(in crate::renderer::character) bounds: CharacterBounds,
    pub(in crate::renderer::character) rig: CharacterRig,
    pub(in crate::renderer::character) bone_skin_map: HashMap<String, Mat4>,
    pub(in crate::renderer::character) cb_plan: CharacterActorCbPlan,
    pub(in crate::renderer::character) draws: Vec<PreparedCharaMeshDraw>,
}

impl LiveCharacterActor {
    pub(in crate::renderer::character) fn scaled_world(&self) -> Mat4 {
        self.world * Mat4::from_scale(Vec3::splat(self.effective_scale))
    }

    pub(in crate::renderer::character) fn scaled_prev_world(&self) -> Mat4 {
        self.prev_world * Mat4::from_scale(Vec3::splat(self.effective_scale))
    }
}

/// Lazy character rendering runtime owned by `SceneGpuData::characters: Option<CharacterGpuRuntime>`.
pub(crate) struct CharacterGpuRuntime {
    pub(in crate::renderer::character) res: CharaSystemResources,
    pub(in crate::renderer::character) actors: Vec<LiveCharacterActor>,
    pub(in crate::renderer::character) joint_scratch_curr: Vec<JointMatrix3x4>,
    pub(in crate::renderer::character) joint_scratch_prev: Vec<JointMatrix3x4>,
    next_handle: u64,
}

impl CharacterGpuRuntime {
    fn new(
        device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
        assets: &mut GameAssets,
    ) -> Result<Self> {
        Ok(Self {
            res: CharaSystemResources::new(device, assets)?,
            actors: Vec::new(),
            joint_scratch_curr: Vec::with_capacity(MAX_SKIN_JOINTS),
            joint_scratch_prev: Vec::with_capacity(MAX_SKIN_JOINTS),
            next_handle: 1,
        })
    }

    fn alloc_handle(&mut self) -> CharacterActorHandle {
        let raw = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        CharacterActorHandle(NonZeroU64::new(raw).expect("non-zero handle"))
    }

    pub(super) fn pack_draw_joints(
        &mut self,
        actor_idx: usize,
        draw_idx: usize,
        curr_wv: Mat4,
        prev_wv: Mat4,
    ) {
        let actor = &self.actors[actor_idx];
        let draw = &actor.draws[draw_idx];
        actor.rig.pack_view_space_joint_palette_deformed(
            curr_wv,
            &actor.bone_skin_map,
            &draw.mdl_bone_names,
            &draw.bone_table,
            draw.pbd_deform.as_ref(),
            &mut self.joint_scratch_curr,
        );
        actor.rig.pack_view_space_joint_palette_deformed(
            prev_wv,
            &actor.bone_skin_map,
            &draw.mdl_bone_names,
            &draw.bone_table,
            draw.pbd_deform.as_ref(),
            &mut self.joint_scratch_prev,
        );
        self.joint_scratch_curr.truncate(MAX_SKIN_JOINTS);
        self.joint_scratch_prev.truncate(MAX_SKIN_JOINTS);
    }

    pub(super) fn pack_draw_joints_single(
        &mut self,
        actor_idx: usize,
        draw_idx: usize,
        view_world: Mat4,
    ) {
        let actor = &self.actors[actor_idx];
        let draw = &actor.draws[draw_idx];
        actor.rig.pack_view_space_joint_palette_deformed(
            view_world,
            &actor.bone_skin_map,
            &draw.mdl_bone_names,
            &draw.bone_table,
            draw.pbd_deform.as_ref(),
            &mut self.joint_scratch_curr,
        );
        self.joint_scratch_curr.truncate(MAX_SKIN_JOINTS);
    }

    /// Collects all model, material, and texture paths currently referenced by live characters
    /// so `GpuCache` GC retains shared assets.
    pub(in crate::renderer) fn collect_pinned_asset_paths(
        &self,
        active_mdls: &mut HashSet<String>,
        active_mtrls: &mut HashSet<(String, bool, bool)>,
        active_texs: &mut HashSet<String>,
    ) {
        for actor in &self.actors {
            for draw in &actor.draws {
                active_mdls.insert(draw.mdl_path.clone());
                active_mtrls.insert((draw.mat.mtrl_path.clone(), false, false));
                for tex in &draw.mat.texture_paths {
                    active_texs.insert(tex.clone());
                }
            }
        }
    }
}

/// Computes the bitmask of `.mdl` attributes hidden by either an IMC `attribute_mask`
/// (`atr_*v_a..j` variant flags) or cross-slot `.eqp` hidden attribute names (`atr_hiz`, `atr_sne`,
/// `atr_ude`, `atr_hij`, `atr_kam`, `atr_mim`, etc.).
fn compute_hidden_attr_bits(
    attributes: &[String],
    imc_attr_mask: u16,
    eqp_hidden_attrs: &[String],
) -> u32 {
    let mut hidden = 0u32;
    for (idx, name) in attributes.iter().enumerate() {
        if idx >= 32 {
            break;
        }
        if eqp_hidden_attrs.iter().any(|h| h == name) {
            hidden |= 1u32 << idx;
            continue;
        }
        let bytes = name.as_bytes();
        if bytes.len() >= 4
            && bytes[bytes.len() - 3] == b'v'
            && bytes[bytes.len() - 2] == b'_'
            && (b'a'..=b'j').contains(&bytes[bytes.len() - 1])
        {
            let bit = u16::from(bytes[bytes.len() - 1] - b'a');
            if (imc_attr_mask & (1u16 << bit)) == 0 {
                hidden |= 1u32 << idx;
            }
        }
    }
    hidden
}

fn visible_mesh_index_spans(
    mesh: &RawMesh,
    submeshes: &[RawSubmesh],
    hidden_attr_bits: u32,
) -> Vec<(u32, u32)> {
    if mesh.index_count == 0 {
        return Vec::new();
    }
    let start = usize::from(mesh.submesh_index);
    let count = usize::from(mesh.submesh_count);
    if hidden_attr_bits == 0 || count == 0 || start + count > submeshes.len() {
        return vec![(mesh.start_index, mesh.index_count)];
    }
    let slice = &submeshes[start..start + count];
    if slice
        .iter()
        .all(|s| (s.attribute_index_mask & hidden_attr_bits) == 0)
    {
        return vec![(mesh.start_index, mesh.index_count)];
    }
    let mut spans = Vec::with_capacity(slice.len());
    for sub in slice {
        if sub.index_count > 0 && (sub.attribute_index_mask & hidden_attr_bits) == 0 {
            spans.push((sub.index_offset, sub.index_count));
        }
    }
    spans
}

fn prepare_actor_parts(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    assets: &mut GameAssets,
    shaders: &mut crate::renderer::shaders::ShaderCache,
    res: &mut CharaSystemResources,
    linear_clamp: &windows::Win32::Graphics::Direct3D11::ID3D11SamplerState,
    linear_wrap: &windows::Win32::Graphics::Direct3D11::ID3D11SamplerState,
    plan: &AssembledCharacterPlan,
) -> Result<(Vec<PreparedCharaMeshDraw>, Vec3, Vec3)> {
    let mut draws = Vec::new();
    let mut min_b = Vec3::splat(f32::INFINITY);
    let mut max_b = Vec3::splat(f32::NEG_INFINITY);

    for part in &plan.parts {
        let (
            vb,
            ib,
            meshes,
            mtrl_paths,
            bone_names,
            bone_tables,
            attributes,
            submeshes,
            bmin,
            bmax,
        ) = {
            let mdl = res.get_or_load_model(device, assets, &part.mdl_path)?;
            let paths = resolve_part_material_paths(plan, part, &mdl.material_names);
            (
                mdl.vb.clone(),
                mdl.ib.clone(),
                mdl.meshes.clone(),
                paths,
                mdl.bone_names.clone(),
                mdl.bone_tables.clone(),
                mdl.attributes.clone(),
                mdl.submeshes.clone(),
                mdl.bounds_min,
                mdl.bounds_max,
            )
        };
        if bmin.is_finite() && bmax.is_finite() {
            min_b = min_b.min(bmin);
            max_b = max_b.max(bmax);
        }
        let hidden_bits =
            compute_hidden_attr_bits(&attributes, part.attribute_mask, &part.hidden_attrs);
        let part_pbd_deform = part
            .source_race_code
            .filter(|&src| plan.race_code != 0 && src != plan.race_code)
            .and_then(|src| {
                res.est_tables
                    .pbd
                    .as_ref()
                    .map(|pbd| pbd.compute_deformer(plan.race_code, src))
            })
            .filter(|m| !m.is_empty());

        for mesh in &meshes {
            let index_spans = visible_mesh_index_spans(mesh, &submeshes, hidden_bits);
            if index_spans.is_empty() {
                continue;
            }
            let Some(mtrl_path) = mtrl_paths.get(usize::from(mesh.material_index)) else {
                continue;
            };
            let has_skin_weights = mesh
                .elements
                .iter()
                .any(|e| e.vertex_usage == 1 || e.vertex_usage == 2);
            let bone_table = bone_tables
                .get(usize::from(mesh.bone_table_index))
                .cloned()
                .unwrap_or_default();
            let skinned = has_skin_weights && !bone_table.is_empty();
            let req = CharaMaterialRequest {
                mtrl_path,
                mesh_elements: &mesh.elements,
                skinned,
                stain0: part.stain0,
                stain1: part.stain1,
                linear_clamp,
                linear_wrap,
            };
            let Some(mat) = prepare_chara_material(device, assets, shaders, res, &req)? else {
                continue;
            };
            draws.push(PreparedCharaMeshDraw {
                mdl_path: part.mdl_path.clone(),
                vb: vb.clone(),
                ib: ib.clone(),
                mesh_elements: mesh.elements.clone(),
                vertex_buffer_offsets: mesh.vertex_buffer_offsets,
                vertex_buffer_strides: mesh.vertex_buffer_strides,
                vertex_stream_count: mesh.vertex_stream_count,
                index_spans,
                skinned,
                mdl_bone_names: bone_names.clone(),
                bone_table,
                pbd_deform: part_pbd_deform.clone(),
                mat,
            });
        }
    }
    Ok((draws, min_b, max_b))
}

impl Renderer {
    fn ensure_character_runtime(
        &mut self,
        assets: &mut GameAssets,
    ) -> Result<&mut CharacterGpuRuntime> {
        if self.scene_gpu.characters.is_none() {
            let rt = CharacterGpuRuntime::new(&self.gpu.device, assets)?;
            self.scene_gpu.characters = Some(rt);
        }
        self.scene_gpu
            .characters
            .as_mut()
            .ok_or_else(|| anyhow!("Character runtime missing after initialization"))
    }

    fn build_live_actor(
        &mut self,
        assets: &mut GameAssets,
        handle: CharacterActorHandle,
        spec: &CharacterSpawnSpec,
    ) -> Result<LiveCharacterActor> {
        let _ = self.ensure_character_runtime(assets)?;
        let mut rt = self
            .scene_gpu
            .characters
            .take()
            .ok_or_else(|| anyhow!("Character runtime unavailable"))?;

        let built = (|| -> Result<LiveCharacterActor> {
            let plan = assemble_character(
                assets,
                &mut rt.res.est_tables,
                rt.res.cmp.as_ref(),
                &spec.appearance,
            )
            .context("Assembling character appearance")?;

            let base_skel = rt.res.get_or_load_skeleton(assets, &plan.base_sklb_path)?;
            let mut rig = CharacterRig::new(base_skel);
            for extra in &plan.extra_sklb_paths {
                if let Ok(extra_skel) = rt.res.get_or_load_skeleton(assets, &extra.sklb_path) {
                    rig.attach_extra(extra_skel);
                }
            }
            let mut bone_skin_map = HashMap::new();
            rig.evaluate_bind_pose(&mut bone_skin_map);

            let (draws, min_b, max_b) = prepare_actor_parts(
                &self.gpu.device,
                assets,
                &mut self.shaders,
                &mut rt.res,
                &self.states.linear_clamp,
                &self.states.linear_wrap,
                &plan,
            )?;
            let scaled_world = spec.world * Mat4::from_scale(Vec3::splat(plan.effective_scale));
            let bounds = if min_b.is_finite() && max_b.is_finite() && min_b.x <= max_b.x {
                CharacterBounds::from_local_aabb(min_b, max_b, scaled_world)
            } else {
                CharacterBounds::from_fallback_height(1.7, 0.35, scaled_world)
            };
            let cb_plan =
                CharacterActorCbPlan::from_customize(rt.res.cmp.as_ref(), &plan.customize);
            Ok(LiveCharacterActor {
                handle,
                user_tag: spec.user_tag,
                world: spec.world,
                prev_world: spec.world,
                effective_scale: plan.effective_scale,
                visible: spec.visible,
                cast_shadows: spec.cast_shadows,
                anim: spec.anim.clone(),
                bounds,
                rig,
                bone_skin_map,
                cb_plan,
                draws,
            })
        })();

        self.scene_gpu.characters = Some(rt);
        built
    }

    pub(in crate::renderer) fn spawn_initial_characters(
        mut self,
        assets: &mut GameAssets,
        specs: &[CharacterSpawnSpec],
    ) -> Result<Self> {
        for spec in specs {
            self.spawn_character(assets, spec)?;
        }
        Ok(self)
    }

    pub fn spawn_character(
        &mut self,
        assets: &mut GameAssets,
        spec: &CharacterSpawnSpec,
    ) -> Result<(CharacterActorHandle, CharacterBounds)> {
        let handle = self.ensure_character_runtime(assets)?.alloc_handle();
        let actor = self.build_live_actor(assets, handle, spec)?;
        let bounds = actor.bounds;
        let cast_bounds = (actor.visible && actor.cast_shadows).then_some(bounds.world_aabb);
        let rt = self
            .scene_gpu
            .characters
            .as_mut()
            .ok_or_else(|| anyhow!("Character runtime missing"))?;
        rt.actors.push(actor);
        if cast_bounds.is_some() {
            self.scene_gpu.cached_dir_shadow = None;
            self.scene_gpu
                .shadow_changes
                .caster(None, None, cast_bounds);
        }
        Ok((handle, bounds))
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn replace_character(
        &mut self,
        assets: &mut GameAssets,
        handle: CharacterActorHandle,
        appearance: &CharacterAppearanceSpec,
        anim: &CharacterAnimSpec,
    ) -> Result<CharacterBounds> {
        let (world, visible, cast_shadows, user_tag, prev_bounds) = {
            let rt = self
                .scene_gpu
                .characters
                .as_ref()
                .ok_or_else(|| anyhow!("Character handle {handle:?} not found"))?;
            let existing = rt
                .actors
                .iter()
                .find(|a| a.handle == handle)
                .ok_or_else(|| anyhow!("Character handle {handle:?} not found"))?;
            (
                existing.world,
                existing.visible,
                existing.cast_shadows,
                existing.user_tag,
                (existing.visible && existing.cast_shadows).then_some(existing.bounds.world_aabb),
            )
        };
        // Atomic prepare-then-publish: if preparation fails, existing actor stays intact.
        let spec = CharacterSpawnSpec {
            appearance: appearance.clone(),
            anim: anim.clone(),
            world,
            visible,
            cast_shadows,
            user_tag,
        };
        let replacement = self.build_live_actor(assets, handle, &spec)?;
        let bounds = replacement.bounds;
        let next_bounds = (visible && cast_shadows).then_some(bounds.world_aabb);
        if let Some(rt) = self.scene_gpu.characters.as_mut()
            && let Some(slot) = rt.actors.iter_mut().find(|a| a.handle == handle)
        {
            *slot = replacement;
        }
        if prev_bounds.is_some() || next_bounds.is_some() {
            self.scene_gpu.cached_dir_shadow = None;
            self.scene_gpu
                .shadow_changes
                .caster(None, prev_bounds, next_bounds);
        }
        Ok(bounds)
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn remove_character(&mut self, handle: CharacterActorHandle) -> bool {
        let Some(rt) = self.scene_gpu.characters.as_mut() else {
            return false;
        };
        let prev_bounds = rt
            .actors
            .iter()
            .find(|a| a.handle == handle && a.visible && a.cast_shadows)
            .map(|a| a.bounds.world_aabb);
        let before = rt.actors.len();
        rt.actors.retain(|a| a.handle != handle);
        let removed = rt.actors.len() != before;
        if rt.actors.is_empty() {
            self.scene_gpu.has_chara_stencil = false;
        }
        if prev_bounds.is_some() {
            self.scene_gpu.cached_dir_shadow = None;
            self.scene_gpu
                .shadow_changes
                .caster(None, prev_bounds, None);
        }
        removed
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn set_character_transform(
        &mut self,
        handle: CharacterActorHandle,
        world: Mat4,
        teleport: bool,
    ) -> Option<CharacterBounds> {
        let (bounds, prev_cast, next_cast) = {
            let rt = self.scene_gpu.characters.as_mut()?;
            let actor = rt.actors.iter_mut().find(|a| a.handle == handle)?;
            let prev_cast =
                (actor.visible && actor.cast_shadows).then_some(actor.bounds.world_aabb);
            actor.world = world;
            if teleport {
                actor.prev_world = world;
            }
            let scaled = actor.scaled_world();
            actor.bounds = actor.bounds.with_world(scaled);
            let next_cast =
                (actor.visible && actor.cast_shadows).then_some(actor.bounds.world_aabb);
            (actor.bounds, prev_cast, next_cast)
        };
        if prev_cast.is_some() || next_cast.is_some() {
            self.scene_gpu.cached_dir_shadow = None;
            self.scene_gpu
                .shadow_changes
                .caster(None, prev_cast, next_cast);
        }
        Some(bounds)
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn set_character_visible(&mut self, handle: CharacterActorHandle, visible: bool) {
        let shadow_change = self.scene_gpu.characters.as_mut().and_then(|rt| {
            let actor = rt.actors.iter_mut().find(|a| a.handle == handle)?;
            let prev = (actor.visible && actor.cast_shadows).then_some(actor.bounds.world_aabb);
            actor.visible = visible;
            let next = (actor.visible && actor.cast_shadows).then_some(actor.bounds.world_aabb);
            (prev != next).then_some((prev, next))
        });
        if let Some((prev, next)) = shadow_change {
            self.scene_gpu.cached_dir_shadow = None;
            self.scene_gpu.shadow_changes.caster(None, prev, next);
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn set_character_anim(
        &mut self,
        _assets: &mut GameAssets,
        handle: CharacterActorHandle,
        anim: &CharacterAnimSpec,
    ) -> Result<()> {
        let rt = self
            .scene_gpu
            .characters
            .as_mut()
            .ok_or_else(|| anyhow!("Character handle {handle:?} not found"))?;
        let actor = rt
            .actors
            .iter_mut()
            .find(|a| a.handle == handle)
            .ok_or_else(|| anyhow!("Character handle {handle:?} not found"))?;
        actor.anim = anim.clone();
        Ok(())
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn character_bounds(&self, handle: CharacterActorHandle) -> Option<CharacterBounds> {
        let rt = self.scene_gpu.characters.as_ref()?;
        rt.actors
            .iter()
            .find(|a| a.handle == handle)
            .map(|a| a.bounds)
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn raycast_characters(&self, origin: Vec3, dir: Vec3) -> Vec<CharacterRayHit> {
        let Some(rt) = self.scene_gpu.characters.as_ref() else {
            return Vec::new();
        };
        let mut hits = Vec::new();
        for actor in &rt.actors {
            if !actor.visible {
                continue;
            }
            if let Some((distance, world_pos, world_normal)) =
                ray_character_bounds(origin, dir, actor.scaled_world(), &actor.bounds)
            {
                hits.push(CharacterRayHit {
                    handle: actor.handle,
                    user_tag: actor.user_tag,
                    distance,
                    world_pos,
                    world_normal,
                });
            }
        }
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Public core character lifecycle API wired in M4")
    )]
    pub fn character_count(&self) -> usize {
        self.scene_gpu
            .characters
            .as_ref()
            .map_or(0, |rt| rt.actors.len())
    }

    #[cfg(test)]
    pub(crate) fn has_chara_stencil(&self) -> bool {
        self.scene_gpu.has_chara_stencil
    }
}

#[cfg(test)]
pub(crate) struct PinnedCharaAssets {
    pub(crate) mdls: HashSet<String>,
    pub(crate) mtrls: HashSet<(String, bool, bool)>,
    pub(crate) texs: HashSet<String>,
}

#[cfg(test)]
pub(crate) struct CharaDrawDiag {
    pub(crate) mdl_path: String,
    pub(crate) mtrl_path: String,
    pub(crate) stage: crate::scene::character::material_plan::CharaDrawStage,
    pub(crate) total_indices: u32,
    pub(crate) has_pbd_deform: bool,
}

#[cfg(test)]
impl Renderer {
    pub(crate) fn character_pinned_assets(&self) -> PinnedCharaAssets {
        let mut out = PinnedCharaAssets {
            mdls: HashSet::new(),
            mtrls: HashSet::new(),
            texs: HashSet::new(),
        };
        if let Some(rt) = self.scene_gpu.characters.as_ref() {
            rt.collect_pinned_asset_paths(&mut out.mdls, &mut out.mtrls, &mut out.texs);
        }
        out
    }

    pub(crate) fn character_draw_diagnostics(
        &self,
        handle: CharacterActorHandle,
    ) -> Vec<CharaDrawDiag> {
        let Some(rt) = self.scene_gpu.characters.as_ref() else {
            return Vec::new();
        };
        let Some(actor) = rt.actors.iter().find(|a| a.handle == handle) else {
            return Vec::new();
        };
        actor
            .draws
            .iter()
            .map(|d| CharaDrawDiag {
                mdl_path: d.mdl_path.clone(),
                mtrl_path: d.mat.mtrl_path.clone(),
                stage: d.mat.stage,
                total_indices: d.index_spans.iter().map(|&(_, c)| c).sum(),
                has_pbd_deform: d.pbd_deform.is_some(),
            })
            .collect()
    }

    pub(crate) fn character_base_bone_count(&self, handle: CharacterActorHandle) -> usize {
        self.scene_gpu
            .characters
            .as_ref()
            .and_then(|rt| rt.actors.iter().find(|a| a.handle == handle))
            .map_or(0, |a| a.rig.base.bones.len())
    }
}
