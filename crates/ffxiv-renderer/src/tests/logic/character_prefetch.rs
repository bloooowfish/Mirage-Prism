use crate::assets::mtrl::{MtrlFile, MtrlSampler};
use crate::renderer::character::prefetch::{sampled_texture_requests, texture_fetch_keys};

fn mtrl_with(textures: &[(&str, u16)], sampler_indices: &[u8]) -> MtrlFile {
    MtrlFile {
        shpk_name: "character.shpk".to_string(),
        texture_paths: textures.iter().map(|(p, _)| (*p).to_string()).collect(),
        texture_flags: textures.iter().map(|(_, f)| *f).collect(),
        shader_keys: Vec::new(),
        constants: Vec::new(),
        samplers: sampler_indices
            .iter()
            .enumerate()
            .map(|(i, &texture_index)| MtrlSampler {
                id: i as u32,
                flags: 0,
                texture_index,
            })
            .collect(),
        shader_values: Vec::new(),
        material_flags: 0,
        has_additional_data: false,
        data_flags: 0,
        data_set: Vec::new(),
    }
}

#[test]
fn prefetch_requests_only_sampled_textures_once() {
    let mtrl = mtrl_with(
        &[
            ("chara/a_base.tex", 0x8000),
            ("chara/unused.tex", 0),
            ("chara/b_norm.tex", 0),
        ],
        &[0, 2, 0, 9],
    );
    assert_eq!(
        sampled_texture_requests(&mtrl),
        vec![
            ("chara/a_base.tex".to_string(), 0x8000),
            ("chara/b_norm.tex".to_string(), 0),
        ]
    );
}

#[test]
fn prefetch_texture_keys_follow_dx11_resolution_order() {
    let none_cached = |_: &str| false;
    assert_eq!(
        texture_fetch_keys("chara/t/a.tex", 0x8000, none_cached),
        vec!["chara/t/--a.tex".to_string(), "chara/t/a.tex".to_string()]
    );
    assert_eq!(
        texture_fetch_keys("chara/t/a.tex", 0, none_cached),
        vec!["chara/t/a.tex".to_string()]
    );
    // An already `--` prefixed path is tried once.
    assert_eq!(
        texture_fetch_keys("chara/t/--a.tex", 0x8000, none_cached),
        vec!["chara/t/--a.tex".to_string()]
    );
    assert!(texture_fetch_keys("", 0x8000, none_cached).is_empty());
}

#[test]
fn prefetch_texture_keys_stop_at_first_cached_key() {
    assert!(texture_fetch_keys("chara/t/a.tex", 0x8000, |k| k == "chara/t/--a.tex").is_empty());
    assert_eq!(
        texture_fetch_keys("chara/t/a.tex", 0x8000, |k| k == "chara/t/a.tex"),
        vec!["chara/t/--a.tex".to_string()]
    );
}
