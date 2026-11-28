//! Pure Global 7.58 path builders for Human (`cXXXX`), Demihuman (`dXXXX`),
//! Monster (`mXXXX`), shared skin/hair material redirects, and DX11 texture prefixes.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EquipSlot {
    Met,
    Top,
    Glv,
    Dwn,
    Sho,
}

impl EquipSlot {
    #[must_use]
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::Top => "top",
            Self::Glv => "glv",
            Self::Dwn => "dwn",
            Self::Sho => "sho",
        }
    }

    #[must_use]
    pub fn imc_part_slot(self) -> u8 {
        match self {
            Self::Met => 0,
            Self::Top => 1,
            Self::Glv => 2,
            Self::Dwn => 3,
            Self::Sho => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccessorySlot {
    Ear,
    Nek,
    Wrs,
    Rir,
    Ril,
}

impl AccessorySlot {
    #[must_use]
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Ear => "ear",
            Self::Nek => "nek",
            Self::Wrs => "wrs",
            Self::Rir => "rir",
            Self::Ril => "ril",
        }
    }

    #[must_use]
    pub fn imc_part_slot(self) -> u8 {
        match self {
            Self::Ear => 0,
            Self::Nek => 1,
            Self::Wrs => 2,
            Self::Rir => 3,
            Self::Ril => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EstKind {
    Face,
    Hair,
    Met,
    Top,
}

impl EstKind {
    #[must_use]
    pub fn path(self) -> &'static str {
        match self {
            Self::Face => "chara/xls/charadb/faceskeletontemplate.est",
            Self::Hair => "chara/xls/charadb/hairskeletontemplate.est",
            Self::Met => "chara/xls/charadb/extra_met.est",
            Self::Top => "chara/xls/charadb/extra_top.est",
        }
    }
}

/// Maps retail `CustomizeData` `(race, tribe, sex, body_type)` to the `cXXXX` skeleton code.
#[must_use]
pub fn human_race_code(race: u8, tribe: u8, sex: u8, body_type: u8) -> u16 {
    let is_female = sex != 0;
    let is_child = body_type == 4;
    match race {
        // Hyur: Midlander (tribe 1) vs Highlander (tribe 2)
        1 => match (tribe == 2, is_female, is_child) {
            (false, false, false) => 101,
            (false, false, true) => 104,
            (false, true, false) => 201,
            (false, true, true) => 204,
            (true, false, _) => 301,
            (true, true, _) => 401,
        },
        // Elezen
        2 => match (is_female, is_child) {
            (false, false) => 501,
            (false, true) => 504,
            (true, false) => 601,
            (true, true) => 604,
        },
        // Lalafell
        3 => {
            if is_female {
                1201
            } else {
                1101
            }
        }
        // Miqo'te
        4 => match (is_female, is_child) {
            (false, false) => 701,
            (false, true) => 704,
            (true, false) => 801,
            (true, true) => 804,
        },
        // Roegadyn
        5 => {
            if is_female {
                1001
            } else {
                901
            }
        }
        // Au Ra
        6 => match (is_female, is_child) {
            (false, false) => 1301,
            (false, true) => 1304,
            (true, false) => 1401,
            (true, true) => 1404,
        },
        // Hrothgar
        7 => {
            if is_female {
                1601
            } else {
                1501
            }
        }
        // Viera
        8 => {
            if is_female {
                1801
            } else {
                1701
            }
        }
        _ => 101,
    }
}

#[must_use]
pub fn human_has_tail(race_code: u16) -> bool {
    matches!(
        race_code,
        701 | 704 | 801 | 804 | 1301 | 1304 | 1401 | 1404 | 1501 | 1601
    )
}

#[must_use]
pub fn human_has_zear(race_code: u16) -> bool {
    matches!(race_code, 1701 | 1801)
}

/// Resolves `(mdl_face_id, mtrl_face_id)` applying verified 7.58 racial face rules:
/// - Highlander (`tribe == 2`) `1..=4` -> `(+100, +100)` (`f0101..f0104`)
/// - Au Ra Xaela (`tribe == 12`) `101..=104` -> `(-100, raw)` (geometry `f0001..f0004`, materials `f0101..f0104`)
#[must_use]
pub fn resolve_face_ids(tribe: u8, raw_face: u8) -> (u16, u16) {
    let f = u16::from(raw_face);
    if tribe == 2 && (1..=4).contains(&f) {
        (f + 100, f + 100)
    } else if tribe == 12 && (101..=104).contains(&f) {
        (f - 100, f)
    } else {
        (f, f)
    }
}

#[must_use]
pub fn human_base_sklb(race_code: u16) -> String {
    format!("chara/human/c{race_code:04}/skeleton/base/b0001/skl_c{race_code:04}b0001.sklb")
}

#[must_use]
pub fn human_extra_sklb(race_code: u16, kind: EstKind, extra_id: u16) -> String {
    let (dir, prefix) = match kind {
        EstKind::Face => ("face", 'f'),
        EstKind::Hair => ("hair", 'h'),
        EstKind::Met => ("met", 'm'),
        EstKind::Top => ("top", 't'),
    };
    format!(
        "chara/human/c{race_code:04}/skeleton/{dir}/{prefix}{extra_id:04}/skl_c{race_code:04}{prefix}{extra_id:04}.sklb"
    )
}

#[must_use]
pub fn human_body_mdl(race_code: u16, body_id: u16, slot: EquipSlot) -> String {
    let s = slot.suffix();
    format!(
        "chara/human/c{race_code:04}/obj/body/b{body_id:04}/model/c{race_code:04}b{body_id:04}_{s}.mdl"
    )
}

#[must_use]
pub fn human_body_mtrl_dir(race_code: u16, body_id: u16) -> String {
    format!("chara/human/c{race_code:04}/obj/body/b{body_id:04}/material/v0001")
}

/// Maps human `cXXXX` race codes that do not ship their own `b0001` skin material in
/// Global 7.58 SqPack to their retail shared body-skin parent race code:
/// - `c0501` (Elezen M), `c0701` (Miqo'te M) -> `c0101` (Midlander M)
/// - `c0601` (Elezen F), `c0801` (Miqo'te F), `c1001` (Roegadyn F) -> `c0201` (Midlander F)
/// - `c1201` (Lalafell F) -> `c1101` (Lalafell M)
/// - `c0204`, `c0504`, `c0604`, `c0704` (child variants) -> `c0104`
#[must_use]
pub fn human_skin_race_code(race_code: u16) -> u16 {
    match race_code {
        501 | 701 => 101,
        601 | 801 | 1001 => 201,
        1201 => 1101,
        204 | 504 | 604 | 704 => 104,
        _ => race_code,
    }
}

#[must_use]
pub fn human_face_mdl(race_code: u16, face_id: u16) -> String {
    format!(
        "chara/human/c{race_code:04}/obj/face/f{face_id:04}/model/c{race_code:04}f{face_id:04}_fac.mdl"
    )
}

/// Human face materials have NO `v0001/` folder.
#[must_use]
pub fn human_face_mtrl_dir(race_code: u16, face_id: u16) -> String {
    format!("chara/human/c{race_code:04}/obj/face/f{face_id:04}/material")
}

#[must_use]
pub fn human_hair_mdl(race_code: u16, hair_id: u16) -> String {
    format!(
        "chara/human/c{race_code:04}/obj/hair/h{hair_id:04}/model/c{race_code:04}h{hair_id:04}_hir.mdl"
    )
}

#[must_use]
pub fn human_hair_mtrl_dir(race_code: u16, hair_id: u16) -> String {
    format!("chara/human/c{race_code:04}/obj/hair/h{hair_id:04}/material/v0001")
}

#[must_use]
pub fn human_tail_mdl(race_code: u16, tail_id: u16) -> String {
    format!(
        "chara/human/c{race_code:04}/obj/tail/t{tail_id:04}/model/c{race_code:04}t{tail_id:04}_til.mdl"
    )
}

#[must_use]
pub fn human_zear_mdl(race_code: u16, zear_id: u16) -> String {
    format!(
        "chara/human/c{race_code:04}/obj/zear/z{zear_id:04}/model/c{race_code:04}z{zear_id:04}_zer.mdl"
    )
}

#[must_use]
pub fn human_equip_mdl(race_code: u16, equip_id: u16, slot: EquipSlot) -> String {
    let s = slot.suffix();
    format!("chara/equipment/e{equip_id:04}/model/c{race_code:04}e{equip_id:04}_{s}.mdl")
}

#[must_use]
pub fn human_equip_imc(equip_id: u16) -> String {
    format!("chara/equipment/e{equip_id:04}/e{equip_id:04}.imc")
}

#[must_use]
pub fn human_equip_mtrl_dir(equip_id: u16, material_id: u8) -> String {
    let v = if material_id == 0 { 1 } else { material_id };
    format!("chara/equipment/e{equip_id:04}/material/v{v:04}")
}

#[must_use]
pub fn human_acc_mdl(race_code: u16, acc_id: u16, slot: AccessorySlot) -> String {
    let s = slot.suffix();
    format!("chara/accessory/a{acc_id:04}/model/c{race_code:04}a{acc_id:04}_{s}.mdl")
}

#[must_use]
pub fn human_acc_imc(acc_id: u16) -> String {
    format!("chara/accessory/a{acc_id:04}/a{acc_id:04}.imc")
}

#[must_use]
pub fn human_acc_mtrl_dir(acc_id: u16, material_id: u8) -> String {
    let v = if material_id == 0 { 1 } else { material_id };
    format!("chara/accessory/a{acc_id:04}/material/v{v:04}")
}

#[must_use]
pub fn demihuman_sklb(model_id: u16) -> String {
    format!("chara/demihuman/d{model_id:04}/skeleton/base/b0001/skl_d{model_id:04}b0001.sklb")
}

#[must_use]
pub fn demihuman_equip_mdl(model_id: u16, equip_id: u16, slot: EquipSlot) -> String {
    let s = slot.suffix();
    format!(
        "chara/demihuman/d{model_id:04}/obj/equipment/e{equip_id:04}/model/d{model_id:04}e{equip_id:04}_{s}.mdl"
    )
}

#[must_use]
pub fn demihuman_equip_imc(model_id: u16, equip_id: u16) -> String {
    format!("chara/demihuman/d{model_id:04}/obj/equipment/e{equip_id:04}/e{equip_id:04}.imc")
}

#[must_use]
pub fn demihuman_equip_mtrl_dir(model_id: u16, equip_id: u16, material_id: u8) -> String {
    let v = if material_id == 0 { 1 } else { material_id };
    format!("chara/demihuman/d{model_id:04}/obj/equipment/e{equip_id:04}/material/v{v:04}")
}

#[must_use]
pub fn monster_sklb(model_id: u16, base_id: u16) -> String {
    format!(
        "chara/monster/m{model_id:04}/skeleton/base/b{base_id:04}/skl_m{model_id:04}b{base_id:04}.sklb"
    )
}

#[must_use]
pub fn monster_body_mdl(model_id: u16, base_id: u16) -> String {
    format!(
        "chara/monster/m{model_id:04}/obj/body/b{base_id:04}/model/m{model_id:04}b{base_id:04}.mdl"
    )
}

#[must_use]
pub fn monster_body_imc(model_id: u16, base_id: u16) -> String {
    format!("chara/monster/m{model_id:04}/obj/body/b{base_id:04}/b{base_id:04}.imc")
}

#[must_use]
pub fn monster_body_mtrl_dir(model_id: u16, base_id: u16, material_id: u8) -> String {
    let v = if material_id == 0 { 1 } else { material_id };
    format!("chara/monster/m{model_id:04}/obj/body/b{base_id:04}/material/v{v:04}")
}

fn parse_4_digits(s: &str) -> Option<u16> {
    if s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse::<u16>().ok()
    } else {
        None
    }
}

/// Resolves an `.mdl` material name (e.g. `/mt_c0101b0001_a.mtrl`, `/mt_c0201h0010_hir_a.mtrl`,
/// `/mt_c0101e0084_top_a.mtrl`) to its full SqPack `.mtrl` path:
/// - Shared body skin materials (`/mt_cXXXXbYYYY_<rest>`) redirect to the wearing character's
///   `chara/human/c{owner_race:04}/obj/body/b{owner_body:04}/material/v0001/mt_c{owner_race:04}b{owner_body:04}_<rest>`.
/// - Cross-race hair materials (`/mt_cXXXXhYYYY_<rest>`) route to
///   `chara/human/c{mat_race:04}/obj/hair/h{mat_hair:04}/material/v0001/<file>`.
/// - Split-face materials (e.g. Au Ra Xaela `mtrl_face_override = Some(101)`) rewrite `fXXXX`
///   to `f{override:04}` under `default_dir`.
#[must_use]
pub fn resolve_mdl_material_path(
    raw_mat_name: &str,
    owner_race: u16,
    owner_body: u16,
    default_dir: &str,
    mtrl_face_override: Option<u16>,
) -> String {
    let trimmed = raw_mat_name.trim().trim_start_matches('/');
    if let Some(after_mt) = trimmed.strip_prefix("mt_c")
        && after_mt.len() >= 10
        && let Some(mat_race) = parse_4_digits(&after_mt[0..4])
        && let Some(kind_char) = after_mt.as_bytes().get(4).copied()
        && let Some(part_id) = parse_4_digits(&after_mt[5..9])
        && after_mt.as_bytes().get(9) == Some(&b'_')
    {
        let suffix = &after_mt[10..];
        if kind_char == b'b' {
            let skin_race = human_skin_race_code(owner_race);
            return format!(
                "{}/mt_c{skin_race:04}b{owner_body:04}_{suffix}",
                human_body_mtrl_dir(skin_race, owner_body)
            );
        }
        if kind_char == b'h' {
            return format!("{}/{trimmed}", human_hair_mtrl_dir(mat_race, part_id));
        }
        if (kind_char == b'f' || kind_char == b't')
            && let Some(target_part) = mtrl_face_override
            && target_part != part_id
        {
            let dir = default_dir.trim_end_matches('/');
            let kind = char::from(kind_char);
            return format!("{dir}/mt_c{mat_race:04}{kind}{target_part:04}_{suffix}");
        }
    }
    let dir = default_dir.trim_end_matches('/');
    format!("{dir}/{trimmed}")
}

/// When `.mtrl` texture `flags` has bit 15 (`0x8000`, `IsDX11`) set, returns the
/// `--`-prefixed DX11 texture path (`dir/--filename.tex`) to probe before `tex_path`.
#[must_use]
pub fn dx11_prefixed_texture_path(tex_path: &str, tex_flags: u16) -> Option<String> {
    if (tex_flags & 0x8000) == 0 {
        return None;
    }
    let normalized = tex_path.trim().trim_start_matches('/');
    match normalized.rsplit_once('/') {
        Some((dir, file)) => {
            if file.starts_with("--") {
                Some(normalized.to_string())
            } else {
                Some(format!("{dir}/--{file}"))
            }
        }
        None => {
            if normalized.starts_with("--") {
                Some(normalized.to_string())
            } else {
                Some(format!("--{normalized}"))
            }
        }
    }
}
