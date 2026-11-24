use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

/// Non-zero monotonic identifier for a placed object inside a preset document or live scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectId(pub NonZeroU64);

impl ObjectId {
    pub fn new(raw: u64) -> Option<Self> {
        NonZeroU64::new(raw).map(Self)
    }
}

/// Non-zero monotonic identifier for an editor group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GroupId(pub NonZeroU64);

impl GroupId {
    pub fn new(raw: u64) -> Option<Self> {
        NonZeroU64::new(raw).map(Self)
    }
}

/// Editing/rendering scope within an estate preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneScope {
    #[default]
    Interior,
    Exterior,
}

/// FFXIV housing plot or private-chamber category.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum HouseSize {
    Small,
    Medium,
    #[default]
    Large,
    Apartment,
    FcRoom,
}

impl HouseSize {
    pub const ALL: [Self; 5] = [
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::Apartment,
        Self::FcRoom,
    ];

    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Apartment => "apartment",
            Self::FcRoom => "fc_room",
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by CLI/UI size selector and preset tests")
    )]
    pub fn from_dir_name(name: &str) -> Option<Self> {
        match name {
            "small" => Some(Self::Small),
            "medium" => Some(Self::Medium),
            "large" => Some(Self::Large),
            "apartment" => Some(Self::Apartment),
            "fc_room" => Some(Self::FcRoom),
            _ => None,
        }
    }

    /// Official FFXIV 7.58 indoor furniture placement limit.
    pub const fn interior_slot_cap(self) -> usize {
        match self {
            Self::Small => 300,
            Self::Medium => 450,
            Self::Large => 600,
            Self::Apartment | Self::FcRoom => 100,
        }
    }

    /// Official FFXIV 7.58 outdoor yard furnishing placement limit (Phase 2).
    pub const fn exterior_slot_cap(self) -> usize {
        match self {
            Self::Small => 40,
            Self::Medium => 60,
            Self::Large => 80,
            Self::Apartment | Self::FcRoom => 0,
        }
    }

    pub const fn is_single_room(self) -> bool {
        matches!(self, Self::Apartment | Self::FcRoom)
    }
}

/// Five FFXIV residential districts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HousingDistrict {
    Mist,
    #[default]
    LavenderBeds,
    Goblet,
    Shirogane,
    Empyreum,
}

impl HousingDistrict {
    pub const fn ward_territory_id(self) -> u16 {
        match self {
            Self::Mist => 339,
            Self::LavenderBeds => 340,
            Self::Goblet => 341,
            Self::Shirogane => 641,
            Self::Empyreum => 979,
        }
    }

    pub fn from_ward_territory(territory_id: u16) -> Option<Self> {
        match territory_id {
            339 => Some(Self::Mist),
            340 => Some(Self::LavenderBeds),
            341 => Some(Self::Goblet),
            641 => Some(Self::Shirogane),
            979 => Some(Self::Empyreum),
            _ => None,
        }
    }
}

/// Phase 2 exterior fixture part categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExteriorFixtureKind {
    Roof,
    Wall,
    Window,
    Door,
    RoofDecor,
    WallDecor,
    Signboard,
    Fence,
}

/// Identifies a hot-swappable interior or exterior architectural fixture slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixtureSlot {
    GroundWalls,
    GroundFloor,
    GroundChandelier,
    TopWalls,
    TopFloor,
    TopChandelier,
    CellarWalls,
    CellarFloor,
    CellarChandelier,
    GrandChandelier,
    InteriorWindow,
    InteriorDoor,
    Exterior(ExteriorFixtureKind),
}

/// Ownership tag attached to GPU instances, lights, and VFX emitters for O(1) incremental updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "wired into SceneGpuData reverse index in M2")
)]
pub enum SceneOwner {
    #[default]
    Shell,
    Fixture(FixtureSlot),
    Placed(ObjectId),
}
