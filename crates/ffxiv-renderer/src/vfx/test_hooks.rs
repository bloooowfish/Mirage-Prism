use anyhow::Result;
use glam::{Mat4, Vec3};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use super::{VfxRenderer, eval, native_apricot, prepare, submit_native};
use crate::assets::avfx::{ApricotRenderBucket, AvfxParticleDesc};
use crate::renderer::vfx::sim::EmitterPoolState;
use crate::scene::OwnerTag;

pub fn plan_model_draws_for_test(
    desc: &AvfxParticleDesc,
    pool: &EmitterPoolState,
    alpha: f32,
    max: usize,
) -> usize {
    let camera = eval::ModelFrame {
        elapsed_sec: 0.5,
        camera_pos: Vec3::Z,
        cam_right: Vec3::X,
        cam_up: Vec3::Y,
    };
    let model = eval::ModelEmitter {
        index: 4,
        desc,
        pool,
        base_world: Mat4::IDENTITY,
        tint: [1.; 4],
        phase: 0.,
        alpha_scale: alpha,
        has_dist_texture: false,
    };
    let mut out = Vec::new();
    eval::append_model_draws(&mut out, max, &camera, &model);
    out.len()
}

impl VfxRenderer {
    pub(crate) fn stage4_prepare_mixed_decal_budget_test(
        &mut self,
        device: &ID3D11Device,
        early: ApricotRenderBucket,
        late: ApricotRenderBucket,
    ) -> Result<()> {
        assert!(
            self.decal_draws.len() >= 9,
            "fixture provides enough retail emitters"
        );
        for (i, d) in self.decal_draws.iter_mut().enumerate() {
            d.gbuffer_decal = i % 3 == 0;
            d.render_bucket = if i % 3 == 1 { early } else { late };
        }
        for d in self.decal_draws.iter().filter(|d| d.gbuffer_decal) {
            let req = submit_native::build_apricot_request(&d.desc, &d.extra, false, 0, false);
            self.native_apricot.prepare_variant(
                device,
                native_apricot::ApricotShpkKind::GBufferDecal,
                req,
            )?;
        }
        (
            self.scene_state.bucket_mask,
            self.scene_state.bucket_hdr_copy_mask,
            self.scene_state.has_gbuffer_decals_flag,
        ) = prepare::compute_vfx_masks(
            &self.scene_state.model_draws,
            &self.quad_emitters,
            &self.decal_draws,
        );
        Ok(())
    }

    pub(crate) fn owner_slot_counts_for_test(&self, owner: OwnerTag) -> [usize; 4] {
        [
            self.parent_anims
                .iter()
                .filter(|p| p.alive && p.owner == owner)
                .count(),
            self.scene_state
                .model_draws
                .iter()
                .filter(|d| d.owner == owner)
                .count(),
            self.quad_emitters
                .iter()
                .filter(|d| d.owner == owner)
                .count(),
            self.decal_draws.iter().filter(|d| d.owner == owner).count(),
        ]
    }

    pub(crate) fn owner_first_parent_state_for_test(&self, owner: OwnerTag) -> (f32, bool, bool) {
        let p = self
            .parent_anims
            .iter()
            .find(|p| p.owner == owner && p.alive)
            .expect("owner vfx parent");
        (
            p.cur_eff_world.w_axis.y,
            p.cur_eff_world.is_finite(),
            p.visible,
        )
    }

    pub(crate) fn owner_first_parent_root_for_test(&self, owner: OwnerTag) -> Mat4 {
        self.parent_anims
            .iter()
            .find(|p| p.owner == owner && p.alive)
            .expect("owner vfx parent")
            .root_world
    }

    pub(crate) fn set_owner_first_parent_root_for_test(
        &mut self,
        owner: OwnerTag,
        root_world: Mat4,
    ) {
        let p = self
            .parent_anims
            .iter_mut()
            .find(|p| p.owner == owner && p.alive)
            .expect("owner vfx parent");
        p.root_world = root_world;
    }
}
