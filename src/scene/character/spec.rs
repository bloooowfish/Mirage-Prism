use std::num::NonZeroU64;

use glam::{Mat4, Vec3};

/// Opaque, non-zero generational handle allocated by the rendering core for a live character actor.
/// Independent of housing `ObjectId` or `SceneOwner`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CharacterActorHandle(pub NonZeroU64);

impl CharacterActorHandle {
    pub fn new(raw: u64) -> Option<Self> {
        NonZeroU64::new(raw).map(Self)
    }

    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// Generic single armor or accessory equipment slot descriptor (Global FFXIV 7.58, 2-channel dye).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EquipmentSlotSpec {
    pub model_id: u16,
    pub variant: u8,
    /// Dye channel 0 (`Stain` ID; `0` = undyed / material default).
    pub stain0: u8,
    /// Dawntrail 7.x dye channel 1 (`Stain` ID; `0` = undyed / material default).
    pub stain1: u8,
}

impl EquipmentSlotSpec {
    pub const fn is_empty(self) -> bool {
        self.model_id == 0
    }
}

/// Ten wearable human/demihuman equipment slots (5 armor + 5 accessory).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HumanEquipmentSet {
    pub head: EquipmentSlotSpec,
    pub body: EquipmentSlotSpec,
    pub hands: EquipmentSlotSpec,
    pub legs: EquipmentSlotSpec,
    pub feet: EquipmentSlotSpec,
    pub ears: EquipmentSlotSpec,
    pub neck: EquipmentSlotSpec,
    pub wrists: EquipmentSlotSpec,
    pub right_ring: EquipmentSlotSpec,
    pub left_ring: EquipmentSlotSpec,
}

/// Generic main-hand or off-hand weapon descriptor (`chara/weapon/wXXXX/obj/body/bYYYY`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WeaponModelSpec {
    pub skeleton_id: u16,
    pub model_id: u16,
    pub variant: u16,
    pub stain0: u8,
    pub stain1: u8,
}

impl WeaponModelSpec {
    pub const fn is_empty(self) -> bool {
        self.skeleton_id == 0
    }
}

/// Humanoid appearance specification (`ModelChara.Type == 1`, `chara/human/cXXXX`).
#[derive(Clone, Debug, PartialEq)]
pub struct HumanAppearanceSpec {
    /// Race/gender skeleton code (e.g. `101` = `c0101` .. `1801` = `c1801`).
    pub skeleton_id: u16,
    /// Raw 26-byte retail 7.58 customize block (`ENpcBase` columns `36..=61`).
    pub customize: [u8; 26],
    /// Actor uniform scale multiplier (`ENpcBase.Scale`; `1.0` default).
    pub scale: f32,
    pub equipment: HumanEquipmentSet,
    /// Dawntrail 7.0+ facewear / glasses IDs (`ENpcBase` columns `103..=104`).
    pub glasses: [u16; 2],
    pub main_hand: Option<WeaponModelSpec>,
    pub off_hand: Option<WeaponModelSpec>,
    pub visor_toggled: bool,
    pub hat_hidden: bool,
}

impl Default for HumanAppearanceSpec {
    fn default() -> Self {
        Self {
            skeleton_id: 101,
            customize: [0; 26],
            scale: 1.0,
            equipment: HumanEquipmentSet::default(),
            glasses: [0; 2],
            main_hand: None,
            off_hand: None,
            visor_toggled: false,
            hat_hidden: false,
        }
    }
}

/// Demihuman multi-part appearance specification (`ModelChara.Type == 2`, `chara/demihuman/dXXXX`).
#[derive(Clone, Debug, PartialEq)]
pub struct DemihumanAppearanceSpec {
    pub model_id: u16,
    pub base_id: u16,
    pub variant_id: u16,
    /// Actor uniform scale multiplier (e.g. `0.85` for Loporrits).
    pub scale: f32,
    pub equipment: HumanEquipmentSet,
    pub main_hand: Option<WeaponModelSpec>,
    pub off_hand: Option<WeaponModelSpec>,
}

/// Monster rig appearance specification (`ModelChara.Type == 3`, `chara/monster/mXXXX`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonsterAppearanceSpec {
    pub model_id: u16,
    pub base_id: u16,
    pub variant_id: u16,
    pub scale: f32,
}

/// Generic FFXIV character appearance lineage consumed by the rendering core.
#[derive(Clone, Debug, PartialEq)]
pub enum CharacterAppearanceSpec {
    Human(HumanAppearanceSpec),
    Demihuman(DemihumanAppearanceSpec),
    Monster(MonsterAppearanceSpec),
}

impl CharacterAppearanceSpec {
    /// Returns a sanitized positive uniform scale factor (`1.0` fallback for non-finite/non-positive).
    pub fn effective_scale(&self) -> f32 {
        let raw = match self {
            Self::Human(h) => h.scale,
            Self::Demihuman(d) => d.scale,
            Self::Monster(m) => m.scale,
        };
        if raw.is_finite() && raw > 1e-4 {
            raw
        } else {
            1.0
        }
    }
}

/// Generic character animation playback contract.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum CharacterAnimSpec {
    /// Static bind pose (M1 spike & deterministic visual parity tests).
    #[default]
    BindPose,
    /// Loop a single animation clip (`pap_path: None` resolves `timeline_key` or canonical
    /// resident idle via `paploadtable.plt`).
    LoopClip {
        pap_path: Option<String>,
        /// Optional `ActionTimeline.Key` (e.g. `"event_base/event_base_waiter"`, resolved under
        /// `"bt_common"` via `paploadtable.plt` with resident-idle fallback).
        timeline_key: Option<String>,
        clip_name: Option<String>,
        speed: f32,
        phase_offset_sec: f32,
    },
    /// Deterministic frozen sample at `time_sec` (headless PNG regression tests).
    SampleAt {
        pap_path: Option<String>,
        /// Optional `ActionTimeline.Key` resolved under `"bt_common"` via `paploadtable.plt`.
        timeline_key: Option<String>,
        clip_name: Option<String>,
        time_sec: f32,
    },
}

/// Complete character actor spawn specification passed from any client application into core.
#[derive(Clone, Debug, PartialEq)]
pub struct CharacterSpawnSpec {
    pub appearance: CharacterAppearanceSpec,
    pub anim: CharacterAnimSpec,
    pub world: Mat4,
    pub visible: bool,
    pub cast_shadows: bool,
    /// Opaque caller-defined tag (e.g. housing `ObjectId.0.get()`; core never interprets it).
    pub user_tag: u64,
}

/// Spatial bounding box & upright picking capsule maintained by core for culling, selection, and picking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterBounds {
    pub local_aabb: (Vec3, Vec3),
    pub world_aabb: (Vec3, Vec3),
    /// Upright Y-axis local capsule `(base_y, top_y, radius)` where `base_y..top_y` is total height.
    pub local_capsule: (f32, f32, f32),
}

/// Pure `glam` raycast hit against a live character actor (independent of `editor::picking`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterRayHit {
    pub handle: CharacterActorHandle,
    pub user_tag: u64,
    pub distance: f32,
    pub world_pos: Vec3,
    pub world_normal: Vec3,
}
