use std::collections::HashSet;
use std::f32::consts::{PI, TAU};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::db::{FurnitureObjectData, StoredHouseExterior, StoredHouseInterior};
use crate::housing_scene::ids::{
    ExteriorEntrance, ExteriorSurroundings, GroupId, HouseSize, HousingDistrict, ObjectId,
    ZoneScope,
};

pub const PRESET_FORMAT_TAG: &str = "mirage-prism-preset";
pub const PRESET_SCHEMA_VERSION: u32 = 1;

/// Validated filesystem-safe preset identifier (`[a-z0-9_-]{1,64}`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PresetId(String);

impl Default for PresetId {
    fn default() -> Self {
        Self("untitled".to_owned())
    }
}

impl PresetId {
    pub fn new(raw: &str) -> Result<Self> {
        if raw.is_empty() || raw.len() > 64 {
            bail!("PresetId length must be 1..=64 bytes, got {}", raw.len());
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            bail!("PresetId '{raw}' contains invalid characters (allowed: a-z, 0-9, -, _)");
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn from_name_slug(name: &str, suffix: Option<&str>) -> Self {
        let mut slug = String::with_capacity(48);
        let mut prev_dash = false;
        for ch in name.chars() {
            if slug.len() >= 40 {
                break;
            }
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
                prev_dash = false;
            } else if !prev_dash && !slug.is_empty() {
                slug.push('-');
                prev_dash = true;
            }
        }
        while slug.ends_with('-') {
            slug.pop();
        }
        if slug.is_empty() {
            slug.push_str("preset");
        }
        if let Some(sfx) = suffix {
            let clean: String = sfx
                .bytes()
                .filter(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_'
                })
                .map(|b| b as char)
                .collect();
            if !clean.is_empty() {
                let avail = 64usize.saturating_sub(clean.len() + 1);
                slug.truncate(avail);
                while slug.ends_with('-') {
                    slug.pop();
                }
                if slug.is_empty() {
                    slug.push('p');
                }
                slug.push('-');
                slug.push_str(&clean);
            }
        }
        Self::new(&slug).unwrap_or_default()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Normalizes a Y-axis yaw angle (in radians) into `(-PI, PI]`. Non-finite inputs become `0.0`.
pub fn normalize_yaw(rad: f32) -> f32 {
    if !rad.is_finite() {
        return 0.0;
    }
    if rad > -PI && rad <= PI {
        return if rad == -0.0 { 0.0 } else { rad };
    }
    let mut wrapped = (rad + PI).rem_euclid(TAU) - PI;
    if wrapped <= -PI {
        wrapped += TAU;
    }
    if wrapped == -0.0 { 0.0 } else { wrapped }
}

pub fn sanitize_finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PresetSource {
    Blank,
    WorldDb {
        land_ident: i64,
        imported_at_unix: u64,
    },
    ImportedFile,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetMetadata {
    pub id: PresetId,
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub created_at_unix: u64,
    pub updated_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PresetSource>,
}

impl Default for PresetMetadata {
    fn default() -> Self {
        Self {
            id: PresetId::default(),
            name: "Untitled Preset".to_owned(),
            description: String::new(),
            tags: Vec::new(),
            created_at_unix: 0,
            updated_at_unix: 0,
            source: Some(PresetSource::Blank),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstateShellConfig {
    pub active_scope: ZoneScope,
    pub size: HouseSize,
    pub district: HousingDistrict,
    /// `0` = district/size default renovation; `1..=21` = `HousingRenovation` row ID.
    pub renovation_row_id: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub territory_override: Option<u16>,
}

impl Default for EstateShellConfig {
    fn default() -> Self {
        Self {
            active_scope: ZoneScope::Interior,
            size: HouseSize::Large,
            district: HousingDistrict::LavenderBeds,
            renovation_row_id: 0,
            territory_override: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AtmosphereSettings {
    /// `0..=5` (`0` = brightest, `5` = dimmest).
    pub light_level: u8,
    pub enable_ssao: bool,
    pub eorzea_hour: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_id: Option<u16>,
}

impl Default for AtmosphereSettings {
    fn default() -> Self {
        Self {
            light_level: 0,
            enable_ssao: true,
            eorzea_hour: 12.0,
            weather_id: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InteriorSection {
    pub fixtures: StoredHouseInterior,
    pub furniture: Vec<PlacedObject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<ObjectGroup>,
}

/// Exterior yard section (fixtures, entrance gate layout, yard objects, groups).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExteriorSection {
    pub fixtures: StoredHouseExterior,
    #[serde(default)]
    pub entrance: ExteriorEntrance,
    #[serde(default)]
    pub surroundings: ExteriorSurroundings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot_index: Option<u8>,
    pub furniture: Vec<PlacedObject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<ObjectGroup>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform3D {
    pub pos: [f32; 3],
    pub rotation_rad: f32,
}

impl Transform3D {
    pub fn sanitized(self) -> Self {
        Self {
            pos: [
                sanitize_finite(self.pos[0], 0.0),
                sanitize_finite(self.pos[1], 0.0),
                sanitize_finite(self.pos[2], 0.0),
            ],
            rotation_rad: normalize_yaw(self.rotation_rad),
        }
    }

    pub fn to_mat4(self) -> glam::Mat4 {
        glam::Mat4::from_translation(glam::Vec3::from_array(self.pos))
            * glam::Mat4::from_rotation_y(self.rotation_rad)
    }
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacedObject {
    pub id: ObjectId,
    pub catalog_id: u16,
    pub item_id: u32,
    pub transform: Transform3D,
    pub stain: u8,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub material_item_key: u16,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub sgb_state: u8,
    #[serde(default, skip_serializing_if = "FurnitureObjectData::is_empty")]
    pub object_data: FurnitureObjectData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<GroupId>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vfx_disabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

impl Default for PlacedObject {
    fn default() -> Self {
        Self {
            id: ObjectId::new(1).expect("1 is non-zero"),
            catalog_id: 0,
            item_id: 0,
            transform: Transform3D::default(),
            stain: 0,
            material_item_key: 0,
            sgb_state: 0,
            object_data: FurnitureObjectData::default(),
            group_id: None,
            locked: false,
            hidden: false,
            vfx_disabled: false,
            label: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ObjectGroup {
    pub id: GroupId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<GroupId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_rgb: Option<[u8; 3]>,
    pub locked: bool,
    pub hidden: bool,
    pub collapsed: bool,
}

impl Default for ObjectGroup {
    fn default() -> Self {
        Self {
            id: GroupId::new(1).expect("1 is non-zero"),
            name: "Group".to_owned(),
            parent_id: None,
            color_rgb: None,
            locked: false,
            hidden: false,
            collapsed: false,
        }
    }
}

/// Returns `root` plus all descendant group IDs in `groups`, safely bounded against cycles.
pub fn group_subtree_ids(groups: &[ObjectGroup], root: GroupId) -> HashSet<GroupId> {
    let mut subtree = HashSet::new();
    subtree.insert(root);
    for _ in 0..groups.len() {
        let mut added = false;
        for g in groups {
            if let Some(pid) = g.parent_id
                && subtree.contains(&pid)
                && subtree.insert(g.id)
            {
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    subtree
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraBookmark {
    pub id: u64,
    pub name: String,
    pub pos: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub hfov_deg: f32,
}

impl Default for CameraBookmark {
    fn default() -> Self {
        Self {
            id: 1,
            name: "Default".to_owned(),
            pos: [0.0, 2.5, 8.0],
            yaw_rad: 0.0,
            pitch_rad: -0.1,
            hfov_deg: 72.3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetDocument {
    pub format: String,
    pub schema_version: u32,
    pub meta: PresetMetadata,
    pub shell: EstateShellConfig,
    pub atmosphere: AtmosphereSettings,
    pub interior: InteriorSection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exterior: Option<ExteriorSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cameras: Vec<CameraBookmark>,
    pub next_object_id: u64,
    pub next_group_id: u64,
}

impl Default for PresetDocument {
    fn default() -> Self {
        Self {
            format: PRESET_FORMAT_TAG.to_owned(),
            schema_version: PRESET_SCHEMA_VERSION,
            meta: PresetMetadata::default(),
            shell: EstateShellConfig::default(),
            atmosphere: AtmosphereSettings::default(),
            interior: InteriorSection::default(),
            exterior: None,
            cameras: Vec::new(),
            next_object_id: 1,
            next_group_id: 1,
        }
    }
}

impl PresetDocument {
    pub fn new_blank(
        id: PresetId,
        name: String,
        size: HouseSize,
        district: HousingDistrict,
        now_unix: u64,
    ) -> Self {
        Self {
            meta: PresetMetadata {
                id,
                name,
                description: String::new(),
                tags: Vec::new(),
                created_at_unix: now_unix,
                updated_at_unix: now_unix,
                source: Some(PresetSource::Blank),
            },
            shell: EstateShellConfig {
                active_scope: ZoneScope::Interior,
                size,
                district,
                renovation_row_id: 0,
                territory_override: None,
            },
            ..Self::default()
        }
    }

    pub fn scope_objects(&self, scope: ZoneScope) -> &[PlacedObject] {
        match scope {
            ZoneScope::Interior => &self.interior.furniture,
            ZoneScope::Exterior => self
                .exterior
                .as_ref()
                .map(|e| e.furniture.as_slice())
                .unwrap_or(&[]),
        }
    }

    pub fn scope_objects_mut(&mut self, scope: ZoneScope) -> &mut Vec<PlacedObject> {
        match scope {
            ZoneScope::Interior => &mut self.interior.furniture,
            ZoneScope::Exterior => {
                &mut self.exterior.get_or_insert_with(Default::default).furniture
            }
        }
    }

    pub fn scope_groups(&self, scope: ZoneScope) -> &[ObjectGroup] {
        match scope {
            ZoneScope::Interior => &self.interior.groups,
            ZoneScope::Exterior => self
                .exterior
                .as_ref()
                .map(|e| e.groups.as_slice())
                .unwrap_or(&[]),
        }
    }

    pub fn scope_groups_mut(&mut self, scope: ZoneScope) -> &mut Vec<ObjectGroup> {
        match scope {
            ZoneScope::Interior => &mut self.interior.groups,
            ZoneScope::Exterior => &mut self.exterior.get_or_insert_with(Default::default).groups,
        }
    }

    pub fn reserve_ids(&self) -> ReservedIds {
        ReservedIds {
            next_object_id: self.next_object_id,
            next_group_id: self.next_group_id,
        }
    }

    pub fn allocate_object_id(&mut self) -> ObjectId {
        ObjectId(advance_id(&mut self.next_object_id))
    }

    pub fn allocate_group_id(&mut self) -> GroupId {
        GroupId(advance_id(&mut self.next_group_id))
    }

    pub fn validate_and_sanitize(&mut self) -> Result<()> {
        if self.format.is_empty() {
            self.format = PRESET_FORMAT_TAG.to_owned();
        } else if self.format != PRESET_FORMAT_TAG {
            bail!(
                "Unsupported preset format '{}' (expected '{}')",
                self.format,
                PRESET_FORMAT_TAG
            );
        }
        if self.schema_version == 0 || self.schema_version > PRESET_SCHEMA_VERSION {
            bail!(
                "Unsupported preset schema_version {} (max supported: {})",
                self.schema_version,
                PRESET_SCHEMA_VERSION
            );
        }
        PresetId::new(self.meta.id.as_str())?;
        if self.meta.name.trim().is_empty() {
            self.meta.name = self.meta.id.as_str().to_owned();
        }
        self.atmosphere.light_level = self.atmosphere.light_level.min(5);
        self.atmosphere.eorzea_hour =
            sanitize_finite(self.atmosphere.eorzea_hour, 12.0).rem_euclid(24.0);
        if self.shell.size.is_single_room() && self.shell.active_scope == ZoneScope::Exterior {
            self.shell.active_scope = ZoneScope::Interior;
        }
        for cam in &mut self.cameras {
            for c in &mut cam.pos {
                *c = sanitize_finite(*c, 0.0);
            }
            cam.yaw_rad = normalize_yaw(cam.yaw_rad);
            cam.pitch_rad = sanitize_finite(cam.pitch_rad, 0.0).clamp(-1.55, 1.55);
            cam.hfov_deg = sanitize_finite(cam.hfov_deg, 72.3).clamp(50.0, 120.0);
        }

        let mut max_obj = 0u64;
        let mut max_grp = 0u64;
        let mut seen_objs = HashSet::new();
        let mut seen_grps = HashSet::new();
        sanitize_section(
            &mut self.interior.furniture,
            &mut self.interior.groups,
            &mut max_obj,
            &mut max_grp,
            &mut seen_objs,
            &mut seen_grps,
        )?;
        if let Some(ext) = &mut self.exterior {
            ext.entrance = ext.entrance.clamp_for_size(self.shell.size);
            if let ExteriorSurroundings::Ward { plot_number, .. } = &mut ext.surroundings {
                *plot_number = (*plot_number).clamp(1, 60);
            }
            sanitize_section(
                &mut ext.furniture,
                &mut ext.groups,
                &mut max_obj,
                &mut max_grp,
                &mut seen_objs,
                &mut seen_grps,
            )?;
        }
        self.next_object_id = self.next_object_id.max(max_obj.saturating_add(1)).max(1);
        self.next_group_id = self.next_group_id.max(max_grp.saturating_add(1)).max(1);
        Ok(())
    }
}

fn sanitize_section(
    objects: &mut [PlacedObject],
    groups: &mut [ObjectGroup],
    max_obj: &mut u64,
    max_grp: &mut u64,
    seen_objs: &mut HashSet<ObjectId>,
    seen_grps: &mut HashSet<GroupId>,
) -> Result<()> {
    let mut local_grps = HashSet::with_capacity(groups.len());
    for g in groups.iter() {
        if !seen_grps.insert(g.id) {
            bail!("Duplicate GroupId {}", g.id.0);
        }
        local_grps.insert(g.id);
        *max_grp = (*max_grp).max(g.id.0.get());
    }
    break_group_cycles(groups, &local_grps);

    for obj in objects.iter_mut() {
        if !seen_objs.insert(obj.id) {
            bail!("Duplicate ObjectId {}", obj.id.0);
        }
        *max_obj = (*max_obj).max(obj.id.0.get());
        obj.transform = obj.transform.sanitized();
        if let Some(gid) = obj.group_id
            && !local_grps.contains(&gid)
        {
            obj.group_id = None;
        }
    }
    Ok(())
}

fn break_group_cycles(groups: &mut [ObjectGroup], valid_ids: &HashSet<GroupId>) {
    let parent_map: std::collections::HashMap<GroupId, Option<GroupId>> = groups
        .iter()
        .map(|g| {
            (
                g.id,
                g.parent_id.filter(|p| valid_ids.contains(p) && *p != g.id),
            )
        })
        .collect();
    for g in groups.iter_mut() {
        let mut cur = g.parent_id.filter(|p| valid_ids.contains(p) && *p != g.id);
        let mut steps = 0usize;
        let mut cyclic = false;
        while let Some(pid) = cur {
            if pid == g.id || steps > parent_map.len() {
                cyclic = true;
                break;
            }
            steps += 1;
            cur = parent_map.get(&pid).copied().flatten();
        }
        g.parent_id = if cyclic {
            None
        } else {
            g.parent_id.filter(|p| valid_ids.contains(p) && *p != g.id)
        };
    }
}

/// Stage ID allocations alongside the operations that will consume them.
pub struct ReservedIds {
    next_object_id: u64,
    next_group_id: u64,
}

fn advance_id(next: &mut u64) -> std::num::NonZeroU64 {
    let id = std::num::NonZeroU64::new((*next).max(1)).expect("ID is at least one");
    *next = id.get().saturating_add(1);
    id
}

impl ReservedIds {
    pub fn allocate_object_id(&mut self) -> ObjectId {
        ObjectId(advance_id(&mut self.next_object_id))
    }

    pub fn allocate_group_id(&mut self) -> GroupId {
        GroupId(advance_id(&mut self.next_group_id))
    }

    pub fn commit(self, doc: &mut PresetDocument) {
        doc.next_object_id = self.next_object_id;
        doc.next_group_id = self.next_group_id;
    }
}
