use anyhow::Result;
use glam::Mat4;
use windows::Win32::Graphics::Direct3D11::D3D11_SAMPLER_DESC;

use crate::assets::avfx::ApricotRenderBucket;
use crate::renderer::omni_shadow::BakedLocalShadow;
use crate::renderer::{RenderOptions, Renderer};
use crate::scene::{OwnerTag, SceneLight};

#[derive(Clone, Copy, Debug)]
pub struct OwnerFirstEffectState {
    pub light_y: f32,
    pub vfx_y: f32,
    pub light_finite: bool,
    pub vfx_finite: bool,
    pub light_visible: bool,
    pub vfx_visible: bool,
}

impl Renderer {
    pub fn stage4_prepare_mixed_decal_budget_test(
        &mut self,
        early: ApricotRenderBucket,
        late: ApricotRenderBucket,
    ) -> Result<()> {
        self.vfx
            .stage4_prepare_mixed_decal_budget_test(&self.gpu.device, early, late)
    }

    pub fn invalidate_hiz_for_test(&mut self) {
        self.scene_gpu.hiz.invalidate();
    }

    pub fn owner_effect_snapshot(&self, owner: OwnerTag) -> (Vec<f32>, [usize; 4]) {
        let lights = self
            .scene_gpu
            .scene_lights
            .iter()
            .filter(|l| l.owner == owner)
            .map(|l| l.position.y)
            .collect();
        (lights, self.vfx.owner_slot_counts_for_test(owner))
    }

    pub fn step_animated_effects_for_test(&mut self, time: f32, options: RenderOptions) {
        self.scene_gpu.update_animated_instances(
            time,
            false,
            options,
            &mut self.scratch.anim_evals,
        );
        self.vfx.update_animated_transforms(time, 12.0, true);
    }

    pub fn owner_first_effect_state(&self, owner: OwnerTag) -> OwnerFirstEffectState {
        let light = self
            .scene_gpu
            .scene_lights
            .iter()
            .find(|l| l.owner == owner)
            .expect("owner light");
        let (vfx_y, vfx_finite, vfx_visible) = self.vfx.owner_first_parent_state_for_test(owner);
        OwnerFirstEffectState {
            light_y: light.position.y,
            vfx_y,
            light_finite: light.world.is_finite(),
            vfx_finite,
            light_visible: light.visible,
            vfx_visible,
        }
    }

    pub fn owner_first_effect_roots(&self, owner: OwnerTag) -> (Mat4, Mat4) {
        let light_root = self
            .scene_gpu
            .scene_lights
            .iter()
            .find(|l| l.owner == owner)
            .expect("owner light")
            .root_world;
        let vfx_root = self.vfx.owner_first_parent_root_for_test(owner);
        (light_root, vfx_root)
    }

    pub fn set_owner_first_effect_roots(
        &mut self,
        owner: OwnerTag,
        light_root: Mat4,
        vfx_root: Mat4,
    ) {
        let light = self
            .scene_gpu
            .scene_lights
            .iter_mut()
            .find(|l| l.owner == owner)
            .expect("owner light");
        light.root_world = light_root;
        self.vfx
            .set_owner_first_parent_root_for_test(owner, vfx_root);
    }

    pub fn scene_lights_for_test(&self) -> &[SceneLight] {
        &self.scene_gpu.scene_lights
    }

    pub fn omni_shadow_for_light(&self, light_idx: usize) -> Option<&BakedLocalShadow> {
        self.omni_shadows.get_for_light(light_idx)
    }

    pub fn omni_shadow_ready_entries(&self) -> Vec<&BakedLocalShadow> {
        self.omni_shadows.ready_entries()
    }

    pub fn omni_shadow_last_bake_count(&self) -> usize {
        self.omni_shadows.last_bake_count()
    }

    pub fn omni_shadow_has_pending_refresh(&self) -> bool {
        self.omni_shadows.has_pending_refresh()
    }

    pub fn projected_light_sampler_desc_for_test(&self) -> D3D11_SAMPLER_DESC {
        let mut desc = D3D11_SAMPLER_DESC::default();
        // SAFETY: The live device sampler writes its descriptor into our local value.
        unsafe { self.states.projected_light_sampler.GetDesc(&mut desc) };
        desc
    }
}
