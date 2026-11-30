use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::path::Path;
use std::ptr;

use crate::logging::ClassifiedError;
use anyhow::{Context, Result, bail};
use libsqlite3_sys as sqlite;
use serde::{Deserialize, Serialize};

use crate::housing_scene::ids::ExteriorFixtureKind;

/// Safe wrapper for converting an optional SQLite C string pointer.
unsafe fn cstr_to_string(ptr: *const std::os::raw::c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: The caller supplies a live NUL-terminated SQLite column until the next step or finalize.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredHouseInterior {
    pub renovation_row_id: u16,
    pub window_style: u16,
    pub window_stain: u8,
    pub door_style: u16,
    pub door_stain: u8,
    pub ground_walls: u32,
    pub ground_floor: u32,
    pub ground_chandelier: u32,
    pub top_walls: u32,
    pub top_floor: u32,
    pub top_chandelier: u32,
    pub cellar_walls: u32,
    pub cellar_floor: u32,
    pub cellar_chandelier: u32,
    pub grand_chandelier: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredHouseExterior {
    #[serde(alias = "roof")]
    pub roof_id: u32,
    #[serde(alias = "walls")]
    pub walls_id: u32,
    #[serde(alias = "windows")]
    pub windows_id: u32,
    #[serde(alias = "door")]
    pub door_id: u32,
    #[serde(alias = "roof_decor")]
    pub roof_fixture_id: u32,
    #[serde(alias = "wall_decor")]
    pub wall_fixture_id: u32,
    #[serde(alias = "signboard")]
    pub above_door_banner_id: u32,
    #[serde(alias = "fence")]
    pub fence_id: u32,
    pub roof_stain: u8,
    pub walls_stain: u8,
    pub windows_stain: u8,
    pub door_stain: u8,
    #[serde(alias = "roof_decor_stain")]
    pub roof_fixture_stain: u8,
    #[serde(alias = "wall_decor_stain")]
    pub wall_fixture_stain: u8,
    #[serde(alias = "signboard_stain")]
    pub above_door_banner_stain: u8,
    pub fence_stain: u8,
}

impl StoredHouseExterior {
    pub const fn part_id(&self, kind: ExteriorFixtureKind) -> u32 {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_id,
            ExteriorFixtureKind::Wall => self.walls_id,
            ExteriorFixtureKind::Window => self.windows_id,
            ExteriorFixtureKind::Door => self.door_id,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_id,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_id,
            ExteriorFixtureKind::Signboard => self.above_door_banner_id,
            ExteriorFixtureKind::Fence => self.fence_id,
        }
    }

    pub const fn part_stain(&self, kind: ExteriorFixtureKind) -> u8 {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_stain,
            ExteriorFixtureKind::Wall => self.walls_stain,
            ExteriorFixtureKind::Window => self.windows_stain,
            ExteriorFixtureKind::Door => self.door_stain,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_stain,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_stain,
            ExteriorFixtureKind::Signboard => self.above_door_banner_stain,
            ExteriorFixtureKind::Fence => self.fence_stain,
        }
    }

    pub fn set_part_id(&mut self, kind: ExteriorFixtureKind, id: u32) {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_id = id,
            ExteriorFixtureKind::Wall => self.walls_id = id,
            ExteriorFixtureKind::Window => self.windows_id = id,
            ExteriorFixtureKind::Door => self.door_id = id,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_id = id,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_id = id,
            ExteriorFixtureKind::Signboard => self.above_door_banner_id = id,
            ExteriorFixtureKind::Fence => self.fence_id = id,
        }
    }

    pub fn set_part_stain(&mut self, kind: ExteriorFixtureKind, stain: u8) {
        match kind {
            ExteriorFixtureKind::Roof => self.roof_stain = stain,
            ExteriorFixtureKind::Wall => self.walls_stain = stain,
            ExteriorFixtureKind::Window => self.windows_stain = stain,
            ExteriorFixtureKind::Door => self.door_stain = stain,
            ExteriorFixtureKind::RoofDecor => self.roof_fixture_stain = stain,
            ExteriorFixtureKind::WallDecor => self.wall_fixture_stain = stain,
            ExteriorFixtureKind::Signboard => self.above_door_banner_stain = stain,
            ExteriorFixtureKind::Fence => self.fence_stain = stain,
        }
    }

    pub fn apply_united_parts(&mut self, part_ids: [u32; 8]) {
        self.roof_id = part_ids[0];
        self.walls_id = part_ids[1];
        self.windows_id = part_ids[2];
        self.door_id = part_ids[3];
        self.roof_fixture_id = part_ids[4];
        self.wall_fixture_id = part_ids[5];
        self.above_door_banner_id = part_ids[6];
        self.fence_id = part_ids[7];
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AquariumObjectState {
    pub trim_item_id: u32,
    pub water_param: u16,
    pub fish_item_ids: [u32; 4],
    pub fish_params: [u16; 4],
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// Persisted race/style & gender selection for an indoor housing employment NPC permit
/// (`UsageType == 3`, `HousingEmploymentNpcList`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct EmploymentNpcVariant {
    /// `HousingEmploymentNpcRace` row ID (`0..=15`).
    pub race_id: u8,
    /// `0` = Male / Unisex, `1` = Female.
    pub gender: u8,
    /// Optional explicit `ENpcBase` row ID pin (`0` omitted from JSON).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub enpc_base_id: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FurnitureObjectData {
    pub aquarium: Option<AquariumObjectState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc_variant: Option<EmploymentNpcVariant>,
    pub values: Vec<u16>,
    pub param_a: Vec<u8>,
    pub param_b: Vec<u8>,
    pub param_c: Vec<u8>,
}

impl FurnitureObjectData {
    pub fn is_empty(&self) -> bool {
        self.aquarium.is_none()
            && self.npc_variant.is_none()
            && self.values.is_empty()
            && self.param_a.is_empty()
            && self.param_b.is_empty()
            && self.param_c.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct EstateRow {
    pub land_ident: i64,
    pub territory_type_id: u16,
    pub plot_size: i32,
    pub is_apartment: bool,
    pub light_level: u8,
    pub enable_ssao: bool,
    pub interior: StoredHouseInterior,
}

#[derive(Clone, Debug)]
pub struct FurnitureRow {
    pub slot: i32,
    pub item_id: u32,
    pub catalog_id: u16,
    pub material_item_key: u16,
    pub stain: u8,
    pub pos: [f32; 3],
    pub rotation: f32,
    pub object_data: FurnitureObjectData,
}

#[derive(Clone, Debug)]
pub struct EstateData {
    pub estate: EstateRow,
    pub furniture: Vec<FurnitureRow>,
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub struct EstateSummaryRow {
    pub land_ident: i64,
    pub territory_type_id: u16,
    pub plot_size: i32,
    pub is_apartment: bool,
    pub is_fc_room: bool,
    pub renovation_row_id: u16,
    pub estate_name: String,
    pub owner_name: String,
    pub ward_index: Option<i32>,
    pub plot_index: Option<i32>,
    pub room_number: Option<i32>,
    pub indoor_count: usize,
    pub outdoor_count: usize,
}

#[derive(Clone, Debug)]
pub struct FullEstateData {
    pub estate: EstateRow,
    pub estate_name: String,
    pub is_fc_room: bool,
    pub exterior: Option<StoredHouseExterior>,
    pub indoor_furniture: Vec<FurnitureRow>,
    pub outdoor_furniture: Vec<FurnitureRow>,
}

struct SqliteDb(*mut sqlite::sqlite3);
impl Drop for SqliteDb {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: This guard owns the connection, and both query helpers drop their statements before it.
            unsafe {
                sqlite::sqlite3_close(self.0);
            }
        }
    }
}

struct SqliteStmt<'db> {
    raw: *mut sqlite::sqlite3_stmt,
    db: &'db SqliteDb,
    query: &'static str,
    land_ident: i64,
}

impl Drop for SqliteStmt<'_> {
    fn drop(&mut self) {
        // SAFETY: The guard owns one prepared statement on the still-open connection.
        unsafe { sqlite::sqlite3_finalize(self.raw) };
    }
}

fn sqlite_cause(rc: i32, fallback: &'static str, display: String) -> anyhow::Error {
    // Extended SQLite error codes use the low byte for the primary result.
    let kind = match rc & 0xff {
        sqlite::SQLITE_CANTOPEN => "sqlite_cannot_open",
        sqlite::SQLITE_NOTADB => "sqlite_not_database",
        sqlite::SQLITE_CORRUPT => "sqlite_corrupt",
        sqlite::SQLITE_SCHEMA => "sqlite_schema_changed",
        sqlite::SQLITE_BUSY => "sqlite_busy",
        sqlite::SQLITE_LOCKED => "sqlite_locked",
        sqlite::SQLITE_READONLY => "sqlite_read_only",
        sqlite::SQLITE_IOERR => "sqlite_io_error",
        sqlite::SQLITE_PERM | sqlite::SQLITE_AUTH => "sqlite_permission_denied",
        sqlite::SQLITE_FULL => "sqlite_storage_full",
        _ => fallback,
    };
    ClassifiedError::new(kind, display)
        .with_sqlite_code(rc)
        .into()
}

impl SqliteDb {
    fn error(&self, rc: i32, query: &str, operation: &str, land_ident: i64) -> anyhow::Error {
        // SAFETY: The connection is open, and the error text is copied before any subsequent SQLite call.
        let message = unsafe { cstr_to_string(sqlite::sqlite3_errmsg(self.0)) };
        let fallback = match operation {
            "prepare" => "sqlite_prepare_error",
            "bind" => "sqlite_bind_error",
            _ => "sqlite_step_error",
        };
        sqlite_cause(
            rc,
            fallback,
            format!("{query} {operation} failed for land_ident={land_ident} (rc={rc}): {message}"),
        )
    }

    fn prepare_for_land(
        &self,
        text: &str,
        query: &'static str,
        land_ident: i64,
    ) -> Result<SqliteStmt<'_>> {
        let stmt = self.prepare_unbound(text, query, land_ident)?;
        // SAFETY: Both queries contain one integer parameter at index 1; stmt owns this prepared statement.
        let rc = unsafe { sqlite::sqlite3_bind_int64(stmt.raw, 1, land_ident) };
        if rc != sqlite::SQLITE_OK {
            return Err(self.error(rc, query, "bind", land_ident));
        }
        Ok(stmt)
    }

    fn prepare_unbound(
        &self,
        text: &str,
        query: &'static str,
        land_ident: i64,
    ) -> Result<SqliteStmt<'_>> {
        let sql = CString::new(text)?;
        let mut raw = ptr::null_mut();
        // SAFETY: The guard keeps the connection open, sql is NUL-terminated, and raw is a writable output.
        let rc = unsafe {
            sqlite::sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut raw, ptr::null_mut())
        };
        if rc != sqlite::SQLITE_OK {
            return Err(self.error(rc, query, "prepare", land_ident));
        }
        Ok(SqliteStmt {
            raw,
            db: self,
            query,
            land_ident,
        })
    }
}

fn open_readonly(db_path: &Path) -> Result<SqliteDb> {
    let c_path = CString::new(db_path.to_string_lossy().as_bytes())?;
    let mut raw_db: *mut sqlite::sqlite3 = ptr::null_mut();
    // SAFETY: The path stays NUL-terminated during the call, raw_db is writable, and a null VFS selects the default.
    let rc = unsafe {
        sqlite::sqlite3_open_v2(
            c_path.as_ptr(),
            &mut raw_db,
            sqlite::SQLITE_OPEN_READONLY,
            ptr::null(),
        )
    };
    let db = SqliteDb(raw_db);
    if rc != sqlite::SQLITE_OK {
        return Err(sqlite_cause(
            rc,
            "sqlite_open_error",
            format!(
                "Failed to open world.db read-only (rc={rc}): {}",
                db_path.display()
            ),
        ));
    }
    Ok(db)
}

impl SqliteStmt<'_> {
    fn json_column<T: serde::de::DeserializeOwned>(&self, index: i32) -> Result<Option<T>> {
        // SAFETY: The statement holds a live row. SQLite's UTF-8 text and byte count refer to
        // the same column, and we finish parsing before stepping or converting that column again.
        let bytes = unsafe {
            if sqlite::sqlite3_column_type(self.raw, index) == sqlite::SQLITE_NULL {
                return Ok(None);
            }
            let ptr = sqlite::sqlite3_column_text(self.raw, index);
            if ptr.is_null() {
                bail!("SQLite could not read JSON text");
            }
            let len = usize::try_from(sqlite::sqlite3_column_bytes(self.raw, index))?;
            std::slice::from_raw_parts(ptr, len)
        };
        let text = std::str::from_utf8(bytes)?;
        let whitespace = [' ', '\t', '\r', '\n'];
        let trimmed = text.trim_matches(whitespace);
        if text.trim().is_empty() || matches!(trimmed, "null" | "\"\"") {
            return Ok(None);
        }
        let Some(members) = trimmed.strip_prefix('{') else {
            bail!("expected a JSON object");
        };
        if members
            .strip_suffix('}')
            .is_some_and(|inner| inner.trim_matches(whitespace).is_empty())
        {
            return Ok(None);
        }
        // A serde type error can include a field value. Report the location without copying it.
        serde_json::from_str(trimmed).map(Some).map_err(|err| {
            anyhow::anyhow!(
                "invalid JSON ({:?}) at line {}, column {}",
                err.classify(),
                err.line(),
                err.column()
            )
        })
    }

    fn estate_interior(&self, land_ident: i64) -> Result<StoredHouseInterior> {
        Ok(self
            .json_column(4)
            .with_context(|| format!("Invalid interior_json for land_ident={land_ident}"))?
            .unwrap_or_default())
    }

    fn next_row(&mut self) -> Result<bool> {
        // SAFETY: The statement and its connection are live; no column pointer survives this step.
        match unsafe { sqlite::sqlite3_step(self.raw) } {
            sqlite::SQLITE_ROW => Ok(true),
            sqlite::SQLITE_DONE => Ok(false),
            rc => Err(self.db.error(rc, self.query, "step", self.land_ident)),
        }
    }
}

pub fn load_estate(db_path: &Path, land_ident: i64) -> Result<EstateData> {
    let db = open_readonly(db_path)?;
    let estate = query_estate(&db, land_ident)?
        .with_context(|| format!("Estate land_ident={land_ident} not found in world.db"))?;
    let furniture = query_furniture(&db, land_ident)?;
    Ok(EstateData { estate, furniture })
}

#[cfg(test)]
pub fn list_estates(db_path: &Path) -> Result<Vec<EstateSummaryRow>> {
    let db = open_readonly(db_path)?;
    let cols = estate_table_columns(&db)?;
    let counts = query_furniture_counts(&db)?;
    let opt = |name: &str, fallback: &str| {
        if cols.contains(name) {
            format!("COALESCE({name}, {fallback})")
        } else {
            fallback.to_owned()
        }
    };
    let sql = format!(
        "SELECT land_ident, territory_type_id, plot_size, is_apartment, interior_json, {}, {}, {}, {}, {} \
         FROM housing_estates ORDER BY land_ident",
        opt("estate_name", "''"),
        opt("owner_name", "''"),
        opt("ward_index", "NULL"),
        opt("plot_index", "NULL"),
        opt("room_number", "NULL"),
    );
    let mut stmt = db.prepare_unbound(&sql, "list_estates", 0)?;
    let mut out = Vec::new();
    while stmt.next_row()? {
        out.push(read_summary_row(&stmt, &counts)?);
    }
    Ok(out)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn load_estate_full(db_path: &Path, land_ident: i64) -> Result<FullEstateData> {
    find_estate_full(db_path, land_ident)?
        .with_context(|| format!("Estate land_ident={land_ident} not found in world.db"))
}

pub fn find_estate_full(db_path: &Path, land_ident: i64) -> Result<Option<FullEstateData>> {
    let db = open_readonly(db_path)?;
    let cols = estate_table_columns(&db)?;
    let Some(estate) = query_estate(&db, land_ident)? else {
        return Ok(None);
    };
    let (estate_name, room_number, exterior) = query_estate_extras(&db, &cols, land_ident)?;
    let is_fc_room = !estate.is_apartment && room_number.is_some_and(|r| r > 0);
    let indoor_furniture = query_furniture(&db, land_ident)?;
    let outdoor_furniture = query_furniture_range(
        &db,
        land_ident,
        &format!("container_type IN ({FIRST_OUTDOOR_PLACED}, {EXTERIOR_YARD_CONTAINER})"),
    )?;
    Ok(Some(FullEstateData {
        estate,
        estate_name,
        is_fc_room,
        exterior,
        indoor_furniture,
        outdoor_furniture,
    }))
}

fn query_estate(db: &SqliteDb, land_ident: i64) -> Result<Option<EstateRow>> {
    let mut stmt = db.prepare_for_land(
        "SELECT territory_type_id, plot_size, is_apartment, light_level, interior_json, enable_ssao \
         FROM housing_estates WHERE land_ident = ?1",
        "estate", land_ident,
    )?;
    if !stmt.next_row()? {
        return Ok(None);
    }
    // SAFETY: next_row returned ROW for this six-column SELECT. Text is copied while the row is current.
    unsafe {
        let territory_type_id = sqlite::sqlite3_column_int(stmt.raw, 0) as u16;
        let plot_size = sqlite::sqlite3_column_int(stmt.raw, 1);
        let is_apartment = sqlite::sqlite3_column_int(stmt.raw, 2) != 0;
        let light_level = sqlite::sqlite3_column_int(stmt.raw, 3).clamp(0, 5) as u8;
        let interior = stmt.estate_interior(land_ident)?;
        let enable_ssao = sqlite::sqlite3_column_int(stmt.raw, 5) != 0;
        Ok(Some(EstateRow {
            land_ident,
            territory_type_id,
            plot_size,
            is_apartment,
            light_level,
            enable_ssao,
            interior,
        }))
    }
}

// Foundation HousingInteriorPlacedItems1 through HousingInteriorPlacedItems12.
const FIRST_INDOOR_PLACED: i32 = 25003;
const LAST_INDOOR_PLACED: i32 = 25014;
// Foundation HousingExteriorPlacedItems / yard placed item containers.
const FIRST_OUTDOOR_PLACED: i32 = 25001;
const EXTERIOR_YARD_CONTAINER: i32 = 25200;

fn estate_table_columns(db: &SqliteDb) -> Result<HashSet<String>> {
    let mut stmt = db.prepare_unbound("PRAGMA table_info(housing_estates)", "table_info", 0)?;
    let mut cols = HashSet::new();
    while stmt.next_row()? {
        // SAFETY: PRAGMA table_info returns column name at index 1 while next_row holds ROW.
        let name = unsafe { cstr_to_string(sqlite::sqlite3_column_text(stmt.raw, 1).cast()) };
        if !name.is_empty() {
            cols.insert(name);
        }
    }
    Ok(cols)
}

#[cfg(test)]
fn query_furniture_counts(db: &SqliteDb) -> Result<std::collections::HashMap<i64, (usize, usize)>> {
    let sql = format!(
        "SELECT land_ident, \
         SUM(CASE WHEN container_type BETWEEN {FIRST_INDOOR_PLACED} AND {LAST_INDOOR_PLACED} THEN 1 ELSE 0 END), \
         SUM(CASE WHEN container_type IN ({FIRST_OUTDOOR_PLACED}, {EXTERIOR_YARD_CONTAINER}) THEN 1 ELSE 0 END) \
         FROM housing_furniture WHERE placed != 0 GROUP BY land_ident"
    );
    let mut stmt = db.prepare_unbound(&sql, "furniture_counts", 0)?;
    let mut counts = std::collections::HashMap::new();
    while stmt.next_row()? {
        // SAFETY: SELECT returns 3 integer columns while next_row holds ROW.
        unsafe {
            let land = sqlite::sqlite3_column_int64(stmt.raw, 0);
            let indoor = sqlite::sqlite3_column_int64(stmt.raw, 1).max(0) as usize;
            let outdoor = sqlite::sqlite3_column_int64(stmt.raw, 2).max(0) as usize;
            counts.insert(land, (indoor, outdoor));
        }
    }
    Ok(counts)
}

fn optional_col_i32(stmt: &SqliteStmt<'_>, idx: i32) -> Option<i32> {
    // SAFETY: Caller verified column index for active ROW before invoking.
    unsafe {
        if sqlite::sqlite3_column_type(stmt.raw, idx) == sqlite::SQLITE_NULL {
            None
        } else {
            Some(sqlite::sqlite3_column_int(stmt.raw, idx))
        }
    }
}

#[cfg(test)]
fn read_summary_row(
    stmt: &SqliteStmt<'_>,
    counts: &std::collections::HashMap<i64, (usize, usize)>,
) -> Result<EstateSummaryRow> {
    // SAFETY: list_estates selects ten columns in fixed order while stmt holds ROW.
    unsafe {
        let land_ident = sqlite::sqlite3_column_int64(stmt.raw, 0);
        let territory_type_id = sqlite::sqlite3_column_int(stmt.raw, 1) as u16;
        let plot_size = sqlite::sqlite3_column_int(stmt.raw, 2);
        let is_apartment = sqlite::sqlite3_column_int(stmt.raw, 3) != 0;
        let interior = stmt.estate_interior(land_ident)?;
        let estate_name = cstr_to_string(sqlite::sqlite3_column_text(stmt.raw, 5).cast());
        let owner_name = cstr_to_string(sqlite::sqlite3_column_text(stmt.raw, 6).cast());
        let ward_index = optional_col_i32(stmt, 7);
        let plot_index = optional_col_i32(stmt, 8);
        let room_number = optional_col_i32(stmt, 9);
        let is_fc_room = !is_apartment && room_number.is_some_and(|r| r > 0);
        let (indoor_count, outdoor_count) = counts.get(&land_ident).copied().unwrap_or((0, 0));
        Ok(EstateSummaryRow {
            land_ident,
            territory_type_id,
            plot_size,
            is_apartment,
            is_fc_room,
            renovation_row_id: interior.renovation_row_id,
            estate_name,
            owner_name,
            ward_index,
            plot_index,
            room_number,
            indoor_count,
            outdoor_count,
        })
    }
}

fn query_estate_extras(
    db: &SqliteDb,
    cols: &HashSet<String>,
    land_ident: i64,
) -> Result<(String, Option<i32>, Option<StoredHouseExterior>)> {
    let name_col = if cols.contains("estate_name") {
        "COALESCE(estate_name, '')"
    } else {
        "''"
    };
    let room_col = if cols.contains("room_number") {
        "room_number"
    } else {
        "NULL"
    };
    let ext_col = if cols.contains("exterior_json") {
        "COALESCE(exterior_json, '')"
    } else {
        "''"
    };
    let sql = format!(
        "SELECT {name_col}, {room_col}, {ext_col} FROM housing_estates WHERE land_ident = ?1"
    );
    let mut stmt = db.prepare_for_land(&sql, "estate_extras", land_ident)?;
    if !stmt.next_row()? {
        return Ok((String::new(), None, None));
    }
    // SAFETY: SELECT returns 3 columns while next_row holds ROW.
    unsafe {
        let estate_name = cstr_to_string(sqlite::sqlite3_column_text(stmt.raw, 0).cast());
        let room_number = optional_col_i32(&stmt, 1);
        let exterior = stmt
            .json_column(2)
            .with_context(|| format!("Invalid exterior_json for land_ident={land_ident}"))?;
        Ok((estate_name, room_number, exterior))
    }
}

fn query_furniture(db: &SqliteDb, land_ident: i64) -> Result<Vec<FurnitureRow>> {
    query_furniture_range(
        db,
        land_ident,
        &format!("container_type BETWEEN {FIRST_INDOOR_PLACED} AND {LAST_INDOOR_PLACED}"),
    )
}

fn query_furniture_range(
    db: &SqliteDb,
    land_ident: i64,
    container_filter: &str,
) -> Result<Vec<FurnitureRow>> {
    let mut stmt = db.prepare_for_land(
        &format!(
            "SELECT slot, item_id, catalog_id, material_item_key, stain, pos_x, pos_y, pos_z, rotation, object_data_json, container_type \
             FROM housing_furniture WHERE land_ident = ?1 AND placed != 0 \
             AND {container_filter} ORDER BY container_type, slot"
        ),
        "furniture",
        land_ident,
    )?;
    let mut rows = Vec::new();
    while stmt.next_row()? {
        // SAFETY: The query selected eleven columns and returned ROW. All fields are read before the next step.
        unsafe {
            let slot = sqlite::sqlite3_column_int(stmt.raw, 0);
            let container = sqlite::sqlite3_column_int(stmt.raw, 10);
            let object_data = stmt.json_column(9)
                .with_context(|| format!("Invalid object_data_json for land_ident={land_ident} container_type={container} slot={slot}"))?
                .unwrap_or_default();
            rows.push(FurnitureRow {
                slot,
                item_id: sqlite::sqlite3_column_int(stmt.raw, 1) as u32,
                catalog_id: sqlite::sqlite3_column_int(stmt.raw, 2) as u16,
                material_item_key: sqlite::sqlite3_column_int(stmt.raw, 3).max(0) as u16,
                stain: sqlite::sqlite3_column_int(stmt.raw, 4).clamp(0, 255) as u8,
                pos: [
                    sqlite::sqlite3_column_double(stmt.raw, 5) as f32,
                    sqlite::sqlite3_column_double(stmt.raw, 6) as f32,
                    sqlite::sqlite3_column_double(stmt.raw, 7) as f32,
                ],
                rotation: sqlite::sqlite3_column_double(stmt.raw, 8) as f32,
                object_data,
            });
        }
    }
    Ok(rows)
}
