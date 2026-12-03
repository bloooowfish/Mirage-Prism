use std::collections::HashSet;

use anyhow::Result;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11SamplerState, ID3D11ShaderResourceView,
};

use crate::assets::GameAssets;

use super::GpuCache;
use super::textures::{Decoded2dTex, create_2d_tex_from_bytes, create_aniso_sampler};

impl GpuCache {
    pub(super) fn bump_gen(&mut self) -> u64 {
        self.use_gen = self.use_gen.wrapping_add(1);
        self.use_gen
    }

    pub fn gc_unreferenced(
        &mut self,
        active_mdls: &HashSet<&str>,
        active_mtrls: &HashSet<(&str, bool, bool)>,
        active_texs: &HashSet<&str>,
        max_tex_bytes: usize,
    ) -> usize {
        if self.total_tex_bytes <= max_tex_bytes {
            return 0;
        }
        self.materials
            .retain(|(p, d, m), _| active_mtrls.contains(&(p.as_str(), *d, *m)));
        self.material_last_used
            .retain(|k, _| self.materials.contains_key(k));
        self.models.retain(|p, _| active_mdls.contains(p.as_str()));
        self.model_last_used
            .retain(|k, _| self.models.contains_key(k));

        let mut candidates: Vec<(u64, String, usize)> = self
            .textures
            .keys()
            .filter(|k| !active_texs.contains(k.as_str()))
            .map(|k| {
                let (bytes, last_gen) = self.texture_meta.get(k).copied().unwrap_or((0, 0));
                (last_gen, k.clone(), bytes)
            })
            .collect();
        candidates.sort_by_key(|(last_gen, _, _)| *last_gen);

        let mut evicted = 0usize;
        for (_, key, bytes) in candidates {
            if self.total_tex_bytes <= max_tex_bytes {
                break;
            }
            if self.textures.remove(&key).is_some() {
                self.texture_meta.remove(&key);
                self.total_tex_bytes = self.total_tex_bytes.saturating_sub(bytes);
                evicted += 1;
            }
        }
        evicted
    }

    pub fn material_has_additional_data(&self, assets: &mut GameAssets, mtrl_path: &str) -> bool {
        if let Some(mtrl) = self.prefetched_mtrls.get(mtrl_path) {
            return mtrl.has_additional_data;
        }
        assets
            .try_read_bytes(mtrl_path)
            .and_then(|b| b.get(15).copied())
            .is_some_and(|sz| sz >= 4)
    }

    pub fn set_anisotropy(&mut self, device: &ID3D11Device, max_anisotropy: u32) -> Result<()> {
        let clamped = max_anisotropy.clamp(1, 16);
        if self.max_anisotropy == clamped {
            return Ok(());
        }
        self.max_anisotropy = clamped;
        self.samplers.clear();
        self.default_wrap_sampler = create_aniso_sampler(device, 0, 0, clamped)?;
        self.samplers
            .insert((0, 0), self.default_wrap_sampler.clone());
        Ok(())
    }

    pub fn get_or_create_sampler(
        &mut self,
        device: &ID3D11Device,
        u_mode: u8,
        v_mode: u8,
    ) -> Result<ID3D11SamplerState> {
        let key = (u_mode & 0x3, v_mode & 0x3);
        if let Some(s) = self.samplers.get(&key) {
            return Ok(s.clone());
        }
        let s = create_aniso_sampler(device, key.0, key.1, self.max_anisotropy)?;
        self.samplers.insert(key, s.clone());
        Ok(s)
    }

    pub(super) fn insert_decoded_texture(
        &mut self,
        tex_path: String,
        decoded: Option<Decoded2dTex>,
        generation: u64,
    ) -> ID3D11ShaderResourceView {
        match decoded {
            Some(Decoded2dTex::Created { srv, gpu_bytes }) => {
                self.total_tex_bytes += gpu_bytes;
                self.texture_meta
                    .insert(tex_path.clone(), (gpu_bytes, generation));
                self.textures.insert(tex_path, srv.clone());
                srv
            }
            Some(Decoded2dTex::UnsupportedFormat(raw_fmt)) => {
                self.texture_fallbacks.unsupported(raw_fmt);
                self.texture_meta.insert(tex_path.clone(), (0, generation));
                self.textures.insert(tex_path, self.white_srv.clone());
                self.white_srv.clone()
            }
            Some(Decoded2dTex::EmptyMip0) => {
                self.texture_fallbacks.truncated();
                self.texture_meta.insert(tex_path.clone(), (0, generation));
                self.textures.insert(tex_path, self.white_srv.clone());
                self.white_srv.clone()
            }
            None => {
                self.texture_fallbacks.missing();
                self.texture_meta.insert(tex_path.clone(), (0, generation));
                self.textures.insert(tex_path, self.white_srv.clone());
                self.white_srv.clone()
            }
        }
    }

    pub fn get_or_load_texture(
        &mut self,
        device: &ID3D11Device,
        assets: &mut GameAssets,
        tex_path: &str,
    ) -> Result<ID3D11ShaderResourceView> {
        if tex_path.is_empty() {
            return Ok(self.white_srv.clone());
        }
        let generation = self.bump_gen();
        if let Some(srv) = self.textures.get(tex_path).cloned() {
            if let Some((_, last_gen)) = self.texture_meta.get_mut(tex_path) {
                *last_gen = generation;
            }
            return Ok(srv);
        }

        let Some(bytes) = assets.try_read_uncached(tex_path) else {
            return Ok(self.insert_decoded_texture(tex_path.to_string(), None, generation));
        };
        let decoded = create_2d_tex_from_bytes(device, tex_path, &bytes)?;
        Ok(self.insert_decoded_texture(tex_path.to_string(), Some(decoded), generation))
    }
}
