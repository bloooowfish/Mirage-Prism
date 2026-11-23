use std::ffi::CString;
use std::path::Path;
use std::ptr;

use anyhow::{Result, bail};
use libsqlite3_sys as sqlite;
use serde::Deserialize;

use crate::assets::cstr_to_string;

#[derive(Clone, Debug, Default, Deserialize)]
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

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct StoredHouseExterior {
    pub roof_id: u16,
    pub walls_id: u16,
    pub windows_id: u16,
    pub door_id: u16,
    pub roof_fixture_id: u16,
    pub wall_fixture_id: u16,
    pub above_door_banner_id: u16,
    pub fence_id: u16,
    pub roof_stain: u8,
    pub walls_stain: u8,
    pub windows_stain: u8,
    pub door_stain: u8,
    pub roof_fixture_stain: u8,
    pub wall_fixture_stain: u8,
    pub above_door_banner_stain: u8,
    pub fence_stain: u8,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AquariumObjectState {
    pub trim_item_id: u32,
    pub water_param: u16,
    pub fish_item_ids: [u32; 4],
    pub fish_params: [u16; 4],
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct FurnitureObjectData {
    pub aquarium: Option<AquariumObjectState>,
    pub values: Vec<u16>,
    pub param_a: Vec<u8>,
    pub param_b: Vec<u8>,
    pub param_c: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct EstateRow {
    #[expect(dead_code, reason = "preserves the database key of the loaded estate")]
    pub land_ident: i64,
    pub territory_type_id: u16,
    #[expect(
        dead_code,
        reason = "remediation: legacy house layouts use plot size to select the interior"
    )]
    pub plot_size: i32,
    #[expect(
        dead_code,
        reason = "remediation: apartment interiors use a separate district mapping"
    )]
    pub is_apartment: bool,
    pub light_level: u8,
    pub enable_ssao: bool,
    pub interior: StoredHouseInterior,
    pub exterior: StoredHouseExterior,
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

struct SqliteStmt(*mut sqlite::sqlite3_stmt);
impl Drop for SqliteStmt {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: The guard owns one prepared statement on the still-open connection.
            unsafe {
                sqlite::sqlite3_finalize(self.0);
            }
        }
    }
}

pub fn load_estate(db_path: &Path, land_ident: i64) -> Result<EstateData> {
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
        bail!(
            "Failed to open world.db read-only (rc={rc}): {}",
            db_path.display()
        );
    }

    let estate = query_estate(db.0, land_ident)?;
    let furniture = query_furniture(db.0, land_ident)?;
    Ok(EstateData { estate, furniture })
}

fn query_estate(db: *mut sqlite::sqlite3, land_ident: i64) -> Result<EstateRow> {
    let sql = CString::new(
        "SELECT territory_type_id, plot_size, is_apartment, light_level, interior_json, enable_ssao, exterior_json \
         FROM housing_estates WHERE land_ident = ?1",
    )?;
    let mut raw_stmt: *mut sqlite::sqlite3_stmt = ptr::null_mut();
    // SAFETY: load_estate keeps db open, sql is NUL-terminated, and raw_stmt is a writable output.
    let rc =
        unsafe { sqlite::sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut raw_stmt, ptr::null_mut()) };
    if rc != sqlite::SQLITE_OK {
        bail!("sqlite3_prepare_v2 estate failed (rc={rc})");
    }
    let stmt = SqliteStmt(raw_stmt);
    // SAFETY: The SELECT defines bind parameter 1 and columns 0..=6. Text is copied while the row is current.
    unsafe {
        sqlite::sqlite3_bind_int64(stmt.0, 1, land_ident);
        if sqlite::sqlite3_step(stmt.0) != sqlite::SQLITE_ROW {
            bail!("Estate land_ident={land_ident} not found in world.db");
        }
        let territory_type_id = sqlite::sqlite3_column_int(stmt.0, 0) as u16;
        let plot_size = sqlite::sqlite3_column_int(stmt.0, 1);
        let is_apartment = sqlite::sqlite3_column_int(stmt.0, 2) != 0;
        let light_level = sqlite::sqlite3_column_int(stmt.0, 3).clamp(0, 5) as u8;
        let interior_raw = cstr_to_string(sqlite::sqlite3_column_text(stmt.0, 4).cast());
        let interior: StoredHouseInterior = serde_json::from_str(&interior_raw).unwrap_or_default();
        let enable_ssao = sqlite::sqlite3_column_int(stmt.0, 5) != 0;
        let exterior_raw = cstr_to_string(sqlite::sqlite3_column_text(stmt.0, 6).cast());
        let exterior: StoredHouseExterior = serde_json::from_str(&exterior_raw).unwrap_or_default();
        Ok(EstateRow {
            land_ident,
            territory_type_id,
            plot_size,
            is_apartment,
            light_level,
            enable_ssao,
            interior,
            exterior,
        })
    }
}

fn query_furniture(db: *mut sqlite::sqlite3, land_ident: i64) -> Result<Vec<FurnitureRow>> {
    let sql = CString::new(
        "SELECT slot, item_id, catalog_id, material_item_key, stain, pos_x, pos_y, pos_z, rotation, object_data_json \
         FROM housing_furniture WHERE land_ident = ?1 AND placed != 0 \
         ORDER BY container_type, slot",
    )?;
    let mut raw_stmt: *mut sqlite::sqlite3_stmt = ptr::null_mut();
    // SAFETY: load_estate keeps db open, sql is NUL-terminated, and raw_stmt is a writable output.
    let rc =
        unsafe { sqlite::sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut raw_stmt, ptr::null_mut()) };
    if rc != sqlite::SQLITE_OK {
        bail!("sqlite3_prepare_v2 furniture failed (rc={rc})");
    }
    let stmt = SqliteStmt(raw_stmt);
    let mut rows = Vec::new();
    // SAFETY: The SELECT defines bind parameter 1 and columns 0..=9. Each text value is copied before the next step.
    unsafe {
        sqlite::sqlite3_bind_int64(stmt.0, 1, land_ident);
        while sqlite::sqlite3_step(stmt.0) == sqlite::SQLITE_ROW {
            let obj_raw = cstr_to_string(sqlite::sqlite3_column_text(stmt.0, 9).cast());
            let object_data: FurnitureObjectData =
                serde_json::from_str(&obj_raw).unwrap_or_default();
            rows.push(FurnitureRow {
                slot: sqlite::sqlite3_column_int(stmt.0, 0),
                item_id: sqlite::sqlite3_column_int(stmt.0, 1) as u32,
                catalog_id: sqlite::sqlite3_column_int(stmt.0, 2) as u16,
                material_item_key: sqlite::sqlite3_column_int(stmt.0, 3).max(0) as u16,
                stain: sqlite::sqlite3_column_int(stmt.0, 4).clamp(0, 255) as u8,
                pos: [
                    sqlite::sqlite3_column_double(stmt.0, 5) as f32,
                    sqlite::sqlite3_column_double(stmt.0, 6) as f32,
                    sqlite::sqlite3_column_double(stmt.0, 7) as f32,
                ],
                rotation: sqlite::sqlite3_column_double(stmt.0, 8) as f32,
                object_data,
            });
        }
    }
    Ok(rows)
}
