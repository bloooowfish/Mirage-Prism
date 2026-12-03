use super::SceneEmitters;
use crate::renderer::vfx::native_apricot::{
    ApricotNeededKinds, ApricotShpkKind, NativeApricotShaders,
};
use crate::renderer::vfx::shapes::is_shape_emitter;
use crate::renderer::vfx::submit_native::build_apricot_request;
use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

impl SceneEmitters {
    pub(in crate::vfx) fn has_draws(&self) -> bool {
        !self.model_draws.is_empty()
            || !self.quad_emitters.is_empty()
            || !self.decal_draws.is_empty()
    }

    pub(super) fn needed_kinds(&self) -> ApricotNeededKinds {
        ApricotNeededKinds {
            powder: self.quad_emitters.iter().any(|em| !is_shape_emitter(em)),
            shape: self.quad_emitters.iter().any(is_shape_emitter),
            model: self.model_draws.iter().any(|md| !md.is_light_model),
            light_model: self.model_draws.iter().any(|md| md.is_light_model),
            decal: self.decal_draws.iter().any(|dd| !dd.gbuffer_decal),
            gbuffer_decal: self.decal_draws.iter().any(|dd| dd.gbuffer_decal),
        }
    }

    pub(in crate::vfx) fn prepare_apricot(
        &self,
        native: &mut NativeApricotShaders,
        device: &ID3D11Device,
    ) -> Result<()> {
        use ApricotShpkKind::{Decal, GBufferDecal, LightModel, Model, Powder, Shape};
        for em in &self.quad_emitters {
            let shape = is_shape_emitter(em);
            let request = build_apricot_request(&em.desc, &em.extra, false, 0, shape);
            native.prepare_variant(device, if shape { Shape } else { Powder }, request)?;
        }
        for dd in &self.decal_draws {
            let request = build_apricot_request(&dd.desc, &dd.extra, false, 0, false);
            native.prepare_variant(
                device,
                if dd.gbuffer_decal {
                    GBufferDecal
                } else {
                    Decal
                },
                request,
            )?;
        }
        for md in &self.model_draws {
            // Light selection happens at the model's animated world position on the draw frame.
            // Prepare the base selector here; a newly encountered nonzero count can fail per effect.
            let request = build_apricot_request(
                &md.desc,
                &md.extra,
                md.desc.render.dir_light_enabled,
                0,
                false,
            );
            native.prepare_variant(
                device,
                if md.is_light_model { LightModel } else { Model },
                request,
            )?;
        }
        Ok(())
    }
}
