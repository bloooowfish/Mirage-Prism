use std::collections::{BTreeMap, HashMap, HashSet};

use glam::Mat4;

use crate::assets::GameAssets;
use crate::assets::anim::pap::{BlendHint, PapFile};
use crate::assets::anim::plt::{PAPLOADTABLE_PATH, PapLoadTable};
use crate::assets::chara::cmp::HumanCmp;
use crate::assets::chara::paths::dx11_prefixed_texture_path;
use crate::assets::exd_fast::ExhLang;
use crate::assets::housing_npc::{EmploymentNpcListTable, load_employment_npc_lists};
use crate::assets::mdl::RawMdl;
use crate::assets::mtrl::MtrlFile;
use crate::catalog::HousingCatalog;
use crate::catalog::types::SpecialBehavior;
use crate::db::EmploymentNpcVariant;
use crate::editor::npc_spec::{build_character_spawn_for_enpc, build_character_spawn_for_permit};
use crate::scene::character::assemble::{
    AssembledCharacterPlan, AssembledPartPlan, CharaAssemblyTables, assemble_character,
    resolve_part_material_paths,
};
use crate::scene::character::pose::resolve_default_idle_candidates;
use crate::scene::character::spec::CharacterAppearanceSpec;
use crate::scene::ids::ZoneScope;
use crate::tests::fixtures::game_dir;

struct AuditCaches {
    pap_cache: HashMap<String, Option<String>>,
    mdl_mat_cache: HashMap<String, Vec<String>>,
    verified_mtrls: HashSet<String>,
}

impl AuditCaches {
    fn new() -> Self {
        Self {
            pap_cache: HashMap::new(),
            mdl_mat_cache: HashMap::new(),
            verified_mtrls: HashSet::new(),
        }
    }
}

struct AuditEnv<'a> {
    assets: &'a mut GameAssets,
    tables: &'a mut CharaAssemblyTables,
    cmp: Option<&'a HumanCmp>,
    plt: &'a PapLoadTable,
    caches: &'a mut AuditCaches,
    missing: &'a mut Vec<String>,
}

fn verify_texture_exists(assets: &GameAssets, tex_path: &str, tex_flags: u16) -> bool {
    let trimmed = tex_path.trim().trim_start_matches('/');
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("dummy.tex") {
        return true;
    }
    if let Some(dx11) = dx11_prefixed_texture_path(trimmed, tex_flags)
        && assets.exists(&dx11)
    {
        return true;
    }
    assets.exists(trimmed)
}

fn collect_37_permit_variations(
    catalog: &HousingCatalog,
    raw_lists: &EmploymentNpcListTable,
) -> BTreeMap<u32, String> {
    let indoor_permits: Vec<(u16, u32, String)> = catalog
        .furniture
        .iter()
        .filter(|e| e.domain == ZoneScope::Interior)
        .filter_map(|e| match e.special {
            SpecialBehavior::NpcPermit { npc_list_id } => {
                Some((e.catalog_id, npc_list_id, e.name.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        indoor_permits.len(),
        37,
        "Global 7.58 must expose exactly 37 indoor employment NPC permits"
    );

    let mut unique_enpcs: BTreeMap<u32, String> = BTreeMap::new();
    let mut total_selectable = 0usize;
    for (cat_id, list_id, permit_name) in &indoor_permits {
        let opts = catalog.employment_npc_options(*list_id);
        assert!(
            !opts.is_empty(),
            "Permit cat={cat_id} '{permit_name}' (list={list_id}) missing options"
        );
        let raw_subrows = raw_lists.get(*list_id).expect("raw list present");
        assert_eq!(opts.len(), raw_subrows.len());

        let default_opt = catalog
            .resolve_permit_variant(*list_id, None)
            .expect("default permit variant");
        assert_eq!(default_opt.race_id, opts[0].race_id);

        for opt in opts {
            assert!(
                !opt.race_name.is_empty() && !opt.race_name.ends_with('.'),
                "Invalid race_name for list={list_id} race={}: {:?}",
                opt.race_id,
                opt.race_name
            );
            for choice in [opt.male.as_ref(), opt.female.as_ref()]
                .into_iter()
                .flatten()
            {
                total_selectable += 1;
                let resolved = catalog
                    .resolve_permit_variant(
                        *list_id,
                        Some(EmploymentNpcVariant {
                            race_id: opt.race_id,
                            gender: choice.gender,
                            enpc_base_id: 0,
                        }),
                    )
                    .expect("explicit race+gender resolves");
                assert_eq!(resolved.enpc_base_id, choice.enpc_base_id);
                assert!(!resolved.resident_name.is_empty());
                unique_enpcs.entry(choice.enpc_base_id).or_insert_with(|| {
                    format!("{permit_name} / {} g={}", opt.race_name, choice.gender)
                });
            }
        }
    }
    assert_eq!(total_selectable, 192);
    assert_eq!(unique_enpcs.len(), 192);
    unique_enpcs
}

fn audit_part_assets(
    env: &mut AuditEnv<'_>,
    plan: &AssembledCharacterPlan,
    part: &AssembledPartPlan,
    enpc_id: u32,
    label: &str,
) {
    let mat_names = if let Some(cached) = env.caches.mdl_mat_cache.get(&part.mdl_path) {
        cached.clone()
    } else {
        let Ok(mdl_bytes) = env.assets.read_uncached(&part.mdl_path) else {
            env.missing.push(format!(
                "MISSING_MDL {} (enpc={enpc_id}, {label})",
                part.mdl_path
            ));
            return;
        };
        let Ok(mdl) = RawMdl::parse(&mdl_bytes) else {
            env.missing.push(format!(
                "INVALID_MDL {} (enpc={enpc_id}, {label})",
                part.mdl_path
            ));
            return;
        };
        env.caches
            .mdl_mat_cache
            .insert(part.mdl_path.clone(), mdl.material_names.clone());
        mdl.material_names
    };

    for mtrl_path in resolve_part_material_paths(plan, part, &mat_names) {
        if !env.caches.verified_mtrls.insert(mtrl_path.clone()) {
            continue;
        }
        let Ok(mtrl_bytes) = env.assets.read_shared(&mtrl_path) else {
            env.missing.push(format!(
                "MISSING_MTRL {mtrl_path} from {} (enpc={enpc_id}, {label})",
                part.mdl_path
            ));
            continue;
        };
        let Ok(mtrl) = MtrlFile::parse(&mtrl_bytes) else {
            env.missing.push(format!(
                "INVALID_MTRL {mtrl_path} (enpc={enpc_id}, {label})"
            ));
            continue;
        };
        for (tex_path, tex_flags) in mtrl.texture_paths.iter().zip(&mtrl.texture_flags) {
            if !verify_texture_exists(env.assets, tex_path, *tex_flags) {
                env.missing.push(format!(
                    "MISSING_TEX {tex_path} (flags=0x{tex_flags:04X}) in {mtrl_path} (enpc={enpc_id}, {label})"
                ));
            }
        }
    }
}

fn audit_idle_pap(
    env: &mut AuditEnv<'_>,
    appearance: &CharacterAppearanceSpec,
    enpc_id: u32,
    label: &str,
) {
    let candidates = resolve_default_idle_candidates(appearance, env.plt);
    if candidates.is_empty() {
        env.missing
            .push(format!("NO_PAP_CANDIDATES (enpc={enpc_id}, {label})"));
        return;
    }
    for cand in &candidates {
        if let Some(cached) = env.caches.pap_cache.get(cand) {
            if cached.is_some() {
                return;
            }
            continue;
        }
        let parsed_clip = env
            .assets
            .try_read_uncached(cand)
            .and_then(|bytes| PapFile::parse(&bytes).ok())
            .and_then(|pap| {
                pap.select_resident_idle_clip(None)
                    .filter(|clip| clip.blend_hint == BlendHint::Normal)
                    .map(|clip| clip.name.clone())
            });
        let found = parsed_clip.is_some();
        env.caches.pap_cache.insert(cand.clone(), parsed_clip);
        if found {
            return;
        }
    }
    env.missing.push(format!(
        "NO_NORMAL_PAP_CLIP in {candidates:?} (enpc={enpc_id}, {label})"
    ));
}

fn audit_single_enpc_variation(env: &mut AuditEnv<'_>, enpc_id: u32, label: &str) -> u8 {
    let spawn = build_character_spawn_for_enpc(
        env.assets,
        enpc_id,
        Mat4::IDENTITY,
        true,
        u64::from(enpc_id),
    )
    .unwrap_or_else(|e| panic!("resolve ENpcBase {enpc_id} ({label}) failed: {e:#}"));
    let kind_bucket = match &spawn.appearance {
        CharacterAppearanceSpec::Human(_) => 0,
        CharacterAppearanceSpec::Demihuman(_) => 1,
        CharacterAppearanceSpec::Monster(_) => 2,
    };

    let plan = assemble_character(env.assets, env.tables, env.cmp, &spawn.appearance)
        .unwrap_or_else(|e| panic!("assemble ENpcBase {enpc_id} ({label}) failed: {e:#}"));
    if !env.assets.exists(&plan.base_sklb_path) {
        env.missing.push(format!(
            "MISSING_SKLB {} (enpc={enpc_id}, {label})",
            plan.base_sklb_path
        ));
    }
    for extra in &plan.extra_sklb_paths {
        if !env.assets.exists(&extra.sklb_path) {
            env.missing.push(format!(
                "MISSING_EXTRA_SKLB {} (enpc={enpc_id}, {label})",
                extra.sklb_path
            ));
        }
    }
    for part in &plan.parts {
        audit_part_assets(env, &plan, part, enpc_id, label);
    }
    audit_idle_pap(env, &spawn.appearance, enpc_id, label);
    kind_bucket
}

#[test]
fn retail_exhaustive_37_permits_192_variations_assets_and_idle_paps() {
    assert!(
        game_dir().exists(),
        "Required fixture missing: {}",
        game_dir().display()
    );
    let mut assets = GameAssets::open(game_dir()).expect("open GameAssets");
    let fast = assets.fast_sqpack();

    let catalog =
        HousingCatalog::build_from_sqpack(&fast, Some(ExhLang::En)).expect("build HousingCatalog");
    let raw_lists = load_employment_npc_lists(&mut assets).expect("load HousingEmploymentNpcList");
    let unique_enpcs = collect_37_permit_variations(&catalog, &raw_lists);

    // Exercise permit-level spawn builder (default + explicit Au Ra Female selection)
    let default_spawn =
        build_character_spawn_for_permit(&mut assets, &raw_lists, 1, None, Mat4::IDENTITY, true, 1)
            .expect("default permit 1 spawn");
    let aura_f_spawn = build_character_spawn_for_permit(
        &mut assets,
        &raw_lists,
        1,
        Some(EmploymentNpcVariant {
            race_id: 5,
            gender: 1,
            enpc_base_id: 0,
        }),
        Mat4::IDENTITY,
        true,
        2,
    )
    .expect("Au Ra F permit 1 spawn");
    assert_ne!(default_spawn.appearance, aura_f_spawn.appearance);

    let mut tables = CharaAssemblyTables::load(&mut assets);
    let cmp = assets
        .try_read_bytes("chara/xls/charamake/human.cmp")
        .and_then(|b| HumanCmp::parse(&b).ok());
    let plt_bytes = assets
        .read_bytes(PAPLOADTABLE_PATH)
        .expect("read paploadtable.plt");
    let plt = PapLoadTable::parse(&plt_bytes).expect("parse paploadtable.plt");

    let mut caches = AuditCaches::new();
    let mut missing = Vec::new();
    let mut counts = [0usize; 3];
    let mut env = AuditEnv {
        assets: &mut assets,
        tables: &mut tables,
        cmp: cmp.as_ref(),
        plt: &plt,
        caches: &mut caches,
        missing: &mut missing,
    };
    for (&enpc_id, label) in &unique_enpcs {
        let bucket = audit_single_enpc_variation(&mut env, enpc_id, label);
        counts[usize::from(bucket)] += 1;
    }
    assert!(
        missing.is_empty(),
        "Found {} missing/invalid assets across 192 variations:\n{}",
        missing.len(),
        missing.join("\n")
    );
    assert_eq!(
        counts,
        [156, 16, 20],
        "Expected 156 Human + 16 Demihuman + 20 Monster variations across all 37 permits"
    );
}
