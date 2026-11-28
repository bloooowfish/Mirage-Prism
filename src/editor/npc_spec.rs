//! Housing Editor adapter translating resolved employment NPC permits into generic
//! `scene::character::CharacterSpawnSpec` payloads for the core character renderer.

use anyhow::{Result, bail};
use glam::Mat4;

use crate::assets::GameAssets;
use crate::assets::housing_npc::EmploymentNpcListTable;
use crate::db::EmploymentNpcVariant;
use crate::scene::character::assemble::resolve_enpc_appearance_and_timeline;
use crate::scene::character::spec::{CharacterAnimSpec, CharacterSpawnSpec};

pub use crate::assets::housing_npc::deterministic_idle_phase;

/// Builds a generic live-idle `CharacterSpawnSpec` for an `ENpcBase` row ID with its retail
/// `ENpcBase.col[0]` (`+0xBC`) standing idle `ActionTimeline` and a deterministic per-actor idle
/// phase offset in `[0.0, 2.5)` seconds.
pub fn build_character_spawn_for_enpc(
    assets: &mut GameAssets,
    enpc_base_id: u32,
    world: Mat4,
    visible: bool,
    user_tag: u64,
) -> Result<CharacterSpawnSpec> {
    let (appearance, timeline_key) = resolve_enpc_appearance_and_timeline(assets, enpc_base_id)?;
    Ok(CharacterSpawnSpec {
        appearance,
        anim: CharacterAnimSpec::LoopClip {
            pap_path: None,
            timeline_key,
            clip_name: None,
            speed: 1.0,
            phase_offset_sec: deterministic_idle_phase(user_tag),
        },
        world,
        visible,
        cast_shadows: true,
        user_tag,
    })
}

/// Resolves a housing employment NPC permit (`npc_list_id` + optional `EmploymentNpcVariant`)
/// into a generic live-idle `CharacterSpawnSpec`.
pub fn build_character_spawn_for_permit(
    assets: &mut GameAssets,
    lists: &EmploymentNpcListTable,
    npc_list_id: u32,
    variant: Option<EmploymentNpcVariant>,
    world: Mat4,
    visible: bool,
    user_tag: u64,
) -> Result<CharacterSpawnSpec> {
    let (race_id, gender, explicit_id) = match variant {
        Some(v) => (Some(v.race_id), Some(v.gender), v.enpc_base_id),
        None => (None, None, 0),
    };
    let Some(resolved) = lists.resolve(npc_list_id, race_id, gender, explicit_id) else {
        bail!("No employment NPC variation found for npc_list_id={npc_list_id}");
    };
    build_character_spawn_for_enpc(assets, resolved.enpc_base_id, world, visible, user_tag)
}
