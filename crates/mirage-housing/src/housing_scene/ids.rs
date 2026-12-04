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

    pub const UI_ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::Apartment];

    #[must_use]
    pub const fn canonical_ui(self) -> Self {
        match self {
            Self::FcRoom => Self::Apartment,
            other => other,
        }
    }

    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Apartment => "apartment",
            Self::FcRoom => "fc_room",
        }
    }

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
            Self::Apartment | Self::FcRoom => 150,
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

    /// `HousingPreset` `PlaceName` row IDs associated with this residential district.
    pub const fn preset_place_name_ids(self) -> &'static [u16] {
        match self {
            Self::Mist => &[22],
            Self::LavenderBeds => &[23],
            Self::Goblet => &[24],
            Self::Shirogane => &[2402],
            Self::Empyreum => &[3712, 25],
        }
    }
}

/// Phase 2 exterior fixture part categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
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

impl ExteriorFixtureKind {
    pub const ALL: [Self; 8] = [
        Self::Roof,
        Self::Wall,
        Self::Window,
        Self::Door,
        Self::RoofDecor,
        Self::WallDecor,
        Self::Signboard,
        Self::Fence,
    ];

    pub const fn exd_category(self) -> u8 {
        match self {
            Self::Roof => 1,
            Self::Wall => 2,
            Self::Window => 3,
            Self::Door => 4,
            Self::RoofDecor => 5,
            Self::WallDecor => 6,
            Self::Signboard => 7,
            Self::Fence => 8,
        }
    }

    pub const fn from_sgb_part_index(idx: u32) -> Option<Self> {
        match idx {
            0 => Some(Self::Roof),
            1 => Some(Self::Wall),
            2 => Some(Self::Window),
            3 => Some(Self::Door),
            4 => Some(Self::RoofDecor),
            5 => Some(Self::WallDecor),
            6 => Some(Self::Signboard),
            7 => Some(Self::Fence),
            _ => None,
        }
    }
}

/// Real in-game plot entrance (gate) layouts across S/M/L residential plots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExteriorEntrance {
    #[default]
    FrontCenter,
    FrontLeft,
    FrontRight,
    FrontFarRight,
    RightSideFront,
    RightSideCenter,
    LeftSideCenter,
    LeftSideFront,
}

impl ExteriorEntrance {
    pub const SMALL_VARIANTS: [Self; 5] = [
        Self::FrontCenter,
        Self::FrontLeft,
        Self::FrontRight,
        Self::RightSideFront,
        Self::RightSideCenter,
    ];
    pub const MEDIUM_VARIANTS: [Self; 4] = [
        Self::FrontCenter,
        Self::FrontLeft,
        Self::FrontRight,
        Self::FrontFarRight,
    ];
    pub const LARGE_VARIANTS: [Self; 5] = [
        Self::FrontCenter,
        Self::RightSideFront,
        Self::RightSideCenter,
        Self::LeftSideCenter,
        Self::LeftSideFront,
    ];

    pub const fn variants_for_size(size: HouseSize) -> &'static [Self] {
        match size {
            HouseSize::Small => &Self::SMALL_VARIANTS,
            HouseSize::Medium => &Self::MEDIUM_VARIANTS,
            HouseSize::Large => &Self::LARGE_VARIANTS,
            HouseSize::Apartment | HouseSize::FcRoom => &[],
        }
    }

    pub const fn is_valid_for_size(self, size: HouseSize) -> bool {
        let variants = Self::variants_for_size(size);
        let mut idx = 0;
        while idx < variants.len() {
            if matches!(
                (variants[idx], self),
                (Self::FrontCenter, Self::FrontCenter)
                    | (Self::FrontLeft, Self::FrontLeft)
                    | (Self::FrontRight, Self::FrontRight)
                    | (Self::FrontFarRight, Self::FrontFarRight)
                    | (Self::RightSideFront, Self::RightSideFront)
                    | (Self::RightSideCenter, Self::RightSideCenter)
                    | (Self::LeftSideCenter, Self::LeftSideCenter)
                    | (Self::LeftSideFront, Self::LeftSideFront)
            ) {
                return true;
            }
            idx += 1;
        }
        false
    }

    pub const fn clamp_for_size(self, size: HouseSize) -> Self {
        if self.is_valid_for_size(size) {
            self
        } else {
            Self::FrontCenter
        }
    }

    pub const fn plot_size_index(size: HouseSize) -> Option<u8> {
        match size {
            HouseSize::Small => Some(0),
            HouseSize::Medium => Some(1),
            HouseSize::Large => Some(2),
            HouseSize::Apartment | HouseSize::FcRoom => None,
        }
    }

    pub const fn representative_plot_sgb(self, size: HouseSize) -> Option<&'static str> {
        let clamped = self.clamp_for_size(size);
        match (size, clamped) {
            (HouseSize::Small, Self::FrontCenter) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_03_s_house.sgb")
            }
            (HouseSize::Small, Self::FrontLeft) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_16_s_house.sgb")
            }
            (HouseSize::Small, Self::FrontRight) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_08_s_house.sgb")
            }
            (HouseSize::Small, Self::RightSideFront) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_09_s_house.sgb")
            }
            (HouseSize::Small, Self::RightSideCenter) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_18_s_house.sgb")
            }
            (HouseSize::Medium, Self::FrontCenter) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_01_m_house.sgb")
            }
            (HouseSize::Medium, Self::FrontLeft) => {
                Some("bg/ffxiv/wil_w1/hou/dyna/house/w1h0_04_m_house.sgb")
            }
            (HouseSize::Medium, Self::FrontRight) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_04_m_house.sgb")
            }
            (HouseSize::Medium, Self::FrontFarRight) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_14_m_house.sgb")
            }
            (HouseSize::Large, Self::FrontCenter) => {
                Some("bg/ffxiv/sea_s1/hou/dyna/house/s1h0_02_l_house.sgb")
            }
            (HouseSize::Large, Self::RightSideFront) => {
                Some("bg/ffxiv/fst_f1/hou/dyna/house/f1h0_03_l_house.sgb")
            }
            (HouseSize::Large, Self::RightSideCenter) => {
                Some("bg/ffxiv/wil_w1/hou/dyna/house/w1h0_05_l_house.sgb")
            }
            (HouseSize::Large, Self::LeftSideCenter) => {
                Some("bg/ffxiv/fst_f1/hou/dyna/house/f1h0_28_l_house.sgb")
            }
            (HouseSize::Large, Self::LeftSideFront) => {
                Some("bg/ffxiv/wil_w1/hou/dyna/house/w1h0_13_l_house.sgb")
            }
            _ => None,
        }
    }
}

/// Surrounding environment rendered behind the estate in Exterior scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExteriorSurroundings {
    /// Procedural rolling grassy hills and SqPack forest trees surrounding the estate clearing.
    #[default]
    MeadowStudio,
    /// Neutral flat studio platform with outdoor sky and atmospheric lighting (no surroundings).
    FlatStudio,
    /// Full residential ward terrain and neighborhood props, with all neighboring house plots empty.
    Ward {
        district: HousingDistrict,
        /// 1-based FFXIV housing plot index (1..=60).
        plot_number: u8,
    },
}

/// Discovered housing plot metadata in a residential ward (`bg.lgb`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WardPlotMeta {
    pub plot_number: u8,
    pub size: HouseSize,
}

/// Identifies a hot-swappable interior or exterior architectural fixture slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SceneOwner {
    #[default]
    Shell,
    Fixture(FixtureSlot),
    Placed(ObjectId),
}

const PLACED_OWNER_TAG_BIT: u64 = 1u64 << 63;

impl FixtureSlot {
    const fn to_owner_tag_index(self) -> u64 {
        match self {
            Self::GroundWalls => 1,
            Self::GroundFloor => 2,
            Self::GroundChandelier => 3,
            Self::TopWalls => 4,
            Self::TopFloor => 5,
            Self::TopChandelier => 6,
            Self::CellarWalls => 7,
            Self::CellarFloor => 8,
            Self::CellarChandelier => 9,
            Self::GrandChandelier => 10,
            Self::InteriorWindow => 11,
            Self::InteriorDoor => 12,
            Self::Exterior(ExteriorFixtureKind::Roof) => 13,
            Self::Exterior(ExteriorFixtureKind::Wall) => 14,
            Self::Exterior(ExteriorFixtureKind::Window) => 15,
            Self::Exterior(ExteriorFixtureKind::Door) => 16,
            Self::Exterior(ExteriorFixtureKind::RoofDecor) => 17,
            Self::Exterior(ExteriorFixtureKind::WallDecor) => 18,
            Self::Exterior(ExteriorFixtureKind::Signboard) => 19,
            Self::Exterior(ExteriorFixtureKind::Fence) => 20,
        }
    }

    const fn from_owner_tag_index(idx: u64) -> Option<Self> {
        match idx {
            1 => Some(Self::GroundWalls),
            2 => Some(Self::GroundFloor),
            3 => Some(Self::GroundChandelier),
            4 => Some(Self::TopWalls),
            5 => Some(Self::TopFloor),
            6 => Some(Self::TopChandelier),
            7 => Some(Self::CellarWalls),
            8 => Some(Self::CellarFloor),
            9 => Some(Self::CellarChandelier),
            10 => Some(Self::GrandChandelier),
            11 => Some(Self::InteriorWindow),
            12 => Some(Self::InteriorDoor),
            13 => Some(Self::Exterior(ExteriorFixtureKind::Roof)),
            14 => Some(Self::Exterior(ExteriorFixtureKind::Wall)),
            15 => Some(Self::Exterior(ExteriorFixtureKind::Window)),
            16 => Some(Self::Exterior(ExteriorFixtureKind::Door)),
            17 => Some(Self::Exterior(ExteriorFixtureKind::RoofDecor)),
            18 => Some(Self::Exterior(ExteriorFixtureKind::WallDecor)),
            19 => Some(Self::Exterior(ExteriorFixtureKind::Signboard)),
            20 => Some(Self::Exterior(ExteriorFixtureKind::Fence)),
            _ => None,
        }
    }
}

impl SceneOwner {
    /// Maps a housing `SceneOwner` bijectively onto a core `OwnerTag` while preserving `Ord`.
    pub const fn to_owner_tag(self) -> crate::scene::OwnerTag {
        match self {
            Self::Shell => crate::scene::OwnerTag::WORLD,
            Self::Fixture(slot) => crate::scene::OwnerTag(slot.to_owner_tag_index()),
            Self::Placed(id) => crate::scene::OwnerTag(PLACED_OWNER_TAG_BIT | id.0.get()),
        }
    }

    /// Recovers a housing `SceneOwner` from a core `OwnerTag`.
    pub const fn from_owner_tag(tag: crate::scene::OwnerTag) -> Option<Self> {
        let raw = tag.0;
        if raw == 0 {
            return Some(Self::Shell);
        }
        if (raw & PLACED_OWNER_TAG_BIT) != 0 {
            match NonZeroU64::new(raw & !PLACED_OWNER_TAG_BIT) {
                Some(nz) => Some(Self::Placed(ObjectId(nz))),
                None => None,
            }
        } else {
            match FixtureSlot::from_owner_tag_index(raw) {
                Some(slot) => Some(Self::Fixture(slot)),
                None => None,
            }
        }
    }
}
