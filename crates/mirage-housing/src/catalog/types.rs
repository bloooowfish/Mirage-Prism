use crate::db::{StoredHouseExterior, StoredHouseInterior};
use crate::housing_scene::ids::{HouseSize, ZoneScope};

/// Authoritative FFXIV placement class derived from `HousingItemCategory` (`12..=17`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlacementCategory {
    Floor,
    Table,
    Tabletop,
    WallMounted,
    Rug,
    OutdoorFurnishing,
}

impl PlacementCategory {
    pub const fn from_housing_item_category(raw: u8) -> Option<Self> {
        match raw {
            12 => Some(Self::Floor),
            13 => Some(Self::Table),
            14 => Some(Self::Tabletop),
            15 => Some(Self::WallMounted),
            16 => Some(Self::Rug),
            17 => Some(Self::OutdoorFurnishing),
            _ => None,
        }
    }

    pub const fn scope(self) -> ZoneScope {
        match self {
            Self::Floor | Self::Table | Self::Tabletop | Self::WallMounted | Self::Rug => {
                ZoneScope::Interior
            }
            Self::OutdoorFurnishing => ZoneScope::Exterior,
        }
    }
}

/// Interactive or special functional behavior derived from `UsageType`, `UsageParameter`,
/// `AquariumTier`, and `CustomTalk`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpecialBehavior {
    None,
    /// `CustomTalk == 721037` toggleable lamps & interactive switches.
    InteractiveSwitch,
    /// `UsageType == 3` (`HousingEmploymentNpcList` permit).
    NpcPermit {
        npc_list_id: u32,
    },
    /// `UsageType == 4` crafting facility.
    CraftingFacility {
        class_param: u32,
    },
    /// `UsageType == 7` meal / consumable food.
    Food,
    /// `UsageType == 8` aetherial wheel stand.
    AetherialWheel {
        grade: u8,
    },
    /// `UsageType == 9` Triple Triad board.
    TripleTriad,
    /// `UsageType == 10` Orchestrion.
    Orchestrion,
    /// `UsageType == 11` Flowerpot.
    Flowerpot,
    /// `UsageType == 12`; `vase_kind` (`1..=7`) indexes `Vase` (`1`=Flower, `2`=Painting,
    /// `3`=Wallpaper, `4..=7`=Angler's Canvas).
    MaterialSlot {
        vase_kind: u8,
    },
    /// `UsageType == 13`; `tier` (`1..=4`).
    Aquarium {
        tier: u8,
    },
    /// `UsageType == 14` message book stand.
    MessageBook,
    /// `UsageType == 15` mannequin.
    Mannequin,
    /// Phase 2 Yard `UsageType == 2`.
    GardenPatch,
    /// Phase 2 Yard `UsageType == 5`.
    ChocoboStable,
    /// Phase 2 Yard `UsageType == 16` (`HousingTrainingDoll`).
    StrikingDummy {
        training_doll_id: u32,
    },
}

/// High-level functional role taxonomy for indoor/outdoor catalog filtering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CatalogRole {
    Structure,         // 1 << 0: 건축·구조 (실내)
    WindowsDrapes,     // 1 << 1: 창문·채광 (실내)
    Lighting,          // 1 << 2: 조명·광원 (실내)
    SeatingBeds,       // 1 << 3: 좌석·침구 (실내)
    TablesStorage,     // 1 << 4: 테이블·수납 (실내)
    NatureGreenery,    // 1 << 5: 식물·자연 (실내)
    WallFabric,        // 1 << 6: 벽장식·패브릭 (실내)
    FoodProps,         // 1 << 7: 음식·소품 (실내)
    FunctionalNpc,     // 1 << 8: 기능·NPC (실내)
    YardStructure,     // 1 << 9: 건축·구조 (실외)
    YardFlora,         // 1 << 10: 수목·화초 (실외)
    YardWaterStone,    // 1 << 11: 수경·정원석 (실외)
    YardLighting,      // 1 << 12: 조명·화기 (실외)
    YardSeatingDining, // 1 << 13: 휴식·야외가구 (실외)
    YardDecor,         // 1 << 14: 조형·장식 (실외)
    YardUtility,       // 1 << 15: 기능·시설 (실외)
}

impl CatalogRole {
    pub const INDOOR_MASK: u16 = 0x01FF;
    pub const OUTDOOR_MASK: u16 = 0xFE00;

    pub const INDOOR: [Self; 9] = [
        Self::Structure,
        Self::WindowsDrapes,
        Self::Lighting,
        Self::SeatingBeds,
        Self::TablesStorage,
        Self::NatureGreenery,
        Self::WallFabric,
        Self::FoodProps,
        Self::FunctionalNpc,
    ];

    pub const OUTDOOR: [Self; 7] = [
        Self::YardStructure,
        Self::YardFlora,
        Self::YardWaterStone,
        Self::YardLighting,
        Self::YardSeatingDining,
        Self::YardDecor,
        Self::YardUtility,
    ];

    pub const ALL: [Self; 16] = [
        Self::Structure,
        Self::WindowsDrapes,
        Self::Lighting,
        Self::SeatingBeds,
        Self::TablesStorage,
        Self::NatureGreenery,
        Self::WallFabric,
        Self::FoodProps,
        Self::FunctionalNpc,
        Self::YardStructure,
        Self::YardFlora,
        Self::YardWaterStone,
        Self::YardLighting,
        Self::YardSeatingDining,
        Self::YardDecor,
        Self::YardUtility,
    ];

    pub const fn for_scope(scope: ZoneScope) -> &'static [Self] {
        match scope {
            ZoneScope::Interior => &Self::INDOOR,
            ZoneScope::Exterior => &Self::OUTDOOR,
        }
    }

    pub const fn scope(self) -> ZoneScope {
        match self {
            Self::Structure
            | Self::WindowsDrapes
            | Self::Lighting
            | Self::SeatingBeds
            | Self::TablesStorage
            | Self::NatureGreenery
            | Self::WallFabric
            | Self::FoodProps
            | Self::FunctionalNpc => ZoneScope::Interior,
            Self::YardStructure
            | Self::YardFlora
            | Self::YardWaterStone
            | Self::YardLighting
            | Self::YardSeatingDining
            | Self::YardDecor
            | Self::YardUtility => ZoneScope::Exterior,
        }
    }

    pub const fn bit(self) -> u16 {
        1u16 << (self as u8)
    }
}

/// Bitmask constants for pure-CPU architectural sub-tags inferred from localized item names.
pub struct FurnitureSubTags;

impl FurnitureSubTags {
    pub const NONE: u16 = 0;
    pub const LOFT: u16 = 1 << 0;
    pub const PARTITION: u16 = 1 << 1;
    pub const LIGHTING: u16 = 1 << 2;
    pub const FAUX_WINDOW: u16 = 1 << 3;
    pub const STAGE: u16 = 1 << 4;
    pub const SEATING: u16 = 1 << 5;
}

/// Retail FFXIV 7.58 `HousingPileLimit` EXD row (sheet 719, IDs `0..=5`).
/// Dimensions are in centimeters; `compat[id - 1]` is true if overlap with `pile_limit_id == id` is allowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HousingPileLimitRow {
    pub id: u8,
    pub width_cm: u16,
    pub depth_cm: u16,
    pub height_cm: u16,
    pub compat: [bool; 5],
}

/// Semantic presentation mode for a binary (`alt_count == 1`) SGB switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwitchPolarity {
    /// Generic default <-> alternate state (VFX swaps, animations, sound triggers).
    #[default]
    Toggle,
    /// `sgb_state == 0` is Closed; activating `primary_alt_state()` opens the door/gate.
    ClosedToOpen,
    /// `sgb_state == 0` is Off; activating `primary_alt_state()` turns it On.
    OffToOn,
    /// `sgb_state == 0` is On; activating `primary_alt_state()` turns it Off.
    OnToOff,
}

/// Unified indoor (`HousingFurniture`) and outdoor (`HousingYardObject`) catalog item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SgbSwitchSpec {
    /// Number of distinct non-default `sgb_state` choices (`0` = none, `1` = binary toggle, `2+` = multi-state).
    pub alt_count: u8,
    /// Distinct non-default `sgb_state` values (`1..=16`) in slot order.
    pub alt_states: [u8; 8],
    /// Semantic polarity for binary switches (`alt_count == 1`).
    pub polarity: SwitchPolarity,
}

impl SgbSwitchSpec {
    #[inline]
    pub const fn has_switch(self) -> bool {
        self.alt_count > 0
    }

    #[inline]
    pub fn alt_slice(&self) -> &[u8] {
        &self.alt_states[..usize::from(self.alt_count).min(self.alt_states.len())]
    }

    #[inline]
    pub const fn primary_alt_state(self) -> u8 {
        if self.alt_count > 0 {
            self.alt_states[0]
        } else {
            0
        }
    }
}

#[derive(Clone, Debug)]
pub struct FurnitureEntry {
    pub domain: ZoneScope,
    /// Low 16 bits of `HousingFurniture` (`0x30000 | id`) or `HousingYardObject` (`0x20000 | id`).
    pub catalog_id: u16,
    pub item_id: u32,
    pub model_key: u16,
    pub category: PlacementCategory,
    pub sub_tags: u16,
    pub role_mask: u16,
    pub has_sgb_light: bool,
    pub has_lightshaft: bool,
    pub has_vfx: bool,
    pub sgb_switch: SgbSwitchSpec,
    pub special: SpecialBehavior,
    /// Row index into `HousingPileLimit` (`0` = no pile limit; `1..=5` = restricted footprint).
    pub pile_limit_id: u8,
    pub dye_count: u8,
    pub destroy_on_removal: bool,
    pub allow_storeroom: bool,
    pub icon_id: u32,
    pub sort_key: u16,
    pub name: String,
    pub description: String,
    pub alias_name: String,
    pub name_folded: String,
    pub alias_folded: String,
    pub chosung: String,
}

impl FurnitureEntry {
    pub const fn has_lighting_asset(&self) -> bool {
        self.has_sgb_light || self.has_lightshaft
    }

    pub const fn is_interactive(&self) -> bool {
        !matches!(self.special, SpecialBehavior::None)
    }

    pub fn sgb_path(&self) -> String {
        match self.domain {
            ZoneScope::Interior => format!(
                "bgcommon/hou/indoor/general/{0:04}/asset/fun_b0_m{0:04}.sgb",
                self.model_key
            ),
            ZoneScope::Exterior => format!(
                "bgcommon/hou/outdoor/general/{0:04}/asset/gar_b0_m{0:04}.sgb",
                self.model_key
            ),
        }
    }
}

/// Architectural fixture category across Phase 1 Interior and Phase 2 Exterior.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FixtureSlotKind {
    // Phase 1 Interior
    InteriorWall,
    InteriorFloor,
    Chandelier,
    InteriorWindow,
    InteriorDoor,
    // Phase 2 Exterior
    Roof,
    ExteriorWall,
    ExteriorWindow,
    ExteriorDoor,
    RoofDeco,
    WallDeco,
    Placard,
    Fence,
    UnitedExterior,
}

/// Catalog entry for `HousingInterior`, `HousingExterior`, or `HousingUnitedExterior`.
#[derive(Clone, Debug)]
pub struct FixtureEntry {
    pub domain: ZoneScope,
    pub kind: FixtureSlotKind,
    pub fixture_id: u32,
    pub item_id: u32,
    /// `Some(0/1/2)` for size-specific exterior parts, `None` for universal or interior fixtures.
    pub plot_size: Option<u8>,
    /// Populated for `FixtureSlotKind::UnitedExterior`: `[roof, walls, windows, door, roof_decor, wall_decor, signboard, fence]`.
    pub united_part_ids: Option<[u32; 8]>,
    pub dye_count: u8,
    pub icon_id: u32,
    pub name: String,
    pub alias_name: String,
    pub name_folded: String,
    pub alias_folded: String,
    pub chosung: String,
}

/// Catalog entry for a housing-applicable `Stain` row (including `0` = No Color).
#[derive(Clone, Debug)]
pub struct StainEntry {
    pub id: u8,
    pub shade: u8,
    pub sub_order: u8,
    pub item_id: u32,
    pub srgb: [u8; 3],
    pub linear_rgb: [f32; 3],
    pub is_metallic: bool,
    pub is_housing_applicable: bool,
    pub name: String,
    pub alias_name: String,
    pub name_folded: String,
    pub alias_folded: String,
    pub chosung: String,
}

/// Catalog entry for an `AquariumFish` row joined with its `Item`.
#[derive(Clone, Debug)]
pub struct AquariumFishCatalogEntry {
    pub fish_id: u32,
    pub item_id: u32,
    pub water_kind: u8,
    pub size: u8,
    pub model_key: u16,
    pub icon_id: u32,
    pub name: String,
    pub alias_name: String,
    pub name_folded: String,
    pub alias_folded: String,
    pub chosung: String,
}

/// Catalog entry for an Aquarium Trimming (`Item.FilterGroup == 33`, `AdditionalData` `1..=6`).
#[derive(Clone, Debug)]
pub struct AquariumTrimEntry {
    pub trim_id: u8,
    pub item_id: u32,
    pub icon_id: u32,
    pub name: String,
    pub alias_name: String,
    pub name_folded: String,
    pub alias_folded: String,
    pub chosung: String,
}

/// Displayable material/flower/painting/canvas choice from `VaseFlower`.
#[derive(Clone, Debug)]
pub struct MaterialChoiceEntry {
    pub vase_flower_row_id: u16,
    pub sub_id: u16,
    pub flower_kind: u8,
    pub color_idx: u8,
    pub item_id: u32,
    pub icon_id: u32,
    /// Painting artwork preview (`Picture.Image`, `800x480` BC3) for `Item.FilterGroup == 34`.
    pub preview_picture_icon_id: Option<u32>,
    pub name: String,
    pub alias_name: String,
    pub name_folded: String,
    pub alias_folded: String,
    pub chosung: String,
}

/// Interior architectural renovation theme from `HousingRenovation` (`1..=21`).
#[derive(Clone, Debug)]
pub struct RenovationEntry {
    pub row_id: u16,
    pub territory_id: u16,
    pub house_size: Option<HouseSize>,
    /// `752x336` BC3 preview banner icon ID (`82101..=82121`).
    pub icon_id: u32,
    pub name: String,
    pub description: String,
}

impl RenovationEntry {
    /// Returns `true` if this renovation theme applies to `size`.
    pub fn matches_size(&self, size: HouseSize) -> bool {
        self.house_size.is_none_or(|s| s == size)
    }
}

/// Derives the house size for a `HousingRenovation` row ID (`1 => S`, `2 => M`, `3 => L`, ...).
pub const fn renovation_row_size(row_id: u16) -> Option<HouseSize> {
    if row_id == 0 {
        return None;
    }
    match (row_id - 1) % 3 {
        0 => Some(HouseSize::Small),
        1 => Some(HouseSize::Medium),
        _ => Some(HouseSize::Large),
    }
}

/// District and size default fixture set from `HousingPreset` (`262144..=262200`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DistrictDefaultPreset {
    pub preset_id: u32,
    pub place_name_id: u16,
    pub housing_size: u8,
    pub exterior_items: [u32; 4],
    pub interior_items: [u32; 10],
    pub exterior_fixtures: [u32; 4],
    pub interior_fixtures: [u32; 10],
}

impl DistrictDefaultPreset {
    /// Builds a `StoredHouseInterior` initialized from this preset's resolved fixture IDs.
    pub fn to_stored_interior(&self, renovation_row_id: u16) -> StoredHouseInterior {
        StoredHouseInterior {
            renovation_row_id,
            window_style: self.exterior_fixtures[2] as u16,
            window_stain: 0,
            door_style: self.exterior_fixtures[3] as u16,
            door_stain: 0,
            ground_walls: self.interior_fixtures[0],
            ground_floor: self.interior_fixtures[1],
            ground_chandelier: self.interior_fixtures[2],
            top_walls: self.interior_fixtures[3],
            top_floor: self.interior_fixtures[4],
            top_chandelier: self.interior_fixtures[5],
            cellar_walls: self.interior_fixtures[6],
            cellar_floor: self.interior_fixtures[7],
            cellar_chandelier: self.interior_fixtures[8],
            grand_chandelier: self.interior_fixtures[9],
        }
    }

    /// Builds a `StoredHouseExterior` initialized from this preset's resolved exterior fixture IDs.
    pub fn to_stored_exterior(&self) -> StoredHouseExterior {
        StoredHouseExterior {
            roof_id: self.exterior_fixtures[0],
            walls_id: self.exterior_fixtures[1],
            windows_id: self.exterior_fixtures[2],
            door_id: self.exterior_fixtures[3],
            ..StoredHouseExterior::default()
        }
    }
}
