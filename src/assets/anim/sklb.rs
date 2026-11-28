use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use glam::{Mat4, Quat, Vec3};

use super::tagfile::{HkObject, HkValue, Tagfile};
use crate::assets::{read_u16, read_u32};

const SKLB_MAGIC: &[u8; 4] = b"blks";
const SKLB_VER_0021: u32 = 0x3132_3030;
const SKLB_VER_0031: u32 = 0x3133_3030;
const SKLB_VER_1031: u32 = 0x3133_3031;

/// `.sklb` header layout version observed in Global FFXIV 7.58.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SklbVersion {
    /// Legacy V1 (`0x31323030`, ASCII `"0021"`, 16-bit layer/hkx offsets).
    V1_0021,
    /// Standard V2 (`0x31333030`, ASCII `"0031"`, 32-bit offsets + single `connect_bone_index`).
    V2_0031,
    /// Dawntrail V2.1 (`0x31333031`, ASCII `"1031"`, 32-bit offsets + multi-anchor `connect_bone_ids[4]`).
    V2_1031,
}

/// Local bone transform in Havok `hkQsTransformf` TRS representation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoneTrs {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl BoneTrs {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    #[must_use]
    pub fn to_mat4(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

/// Single bone in a parsed `.sklb` skeleton (unbounded count — supports 264-bone `m0966` Felyne).
#[derive(Clone, Debug)]
pub struct SkeletonBone {
    pub name: String,
    pub parent_index: i16,
    pub local_bind_trs: BoneTrs,
    pub local_bind: Mat4,
    pub model_bind: Mat4,
    pub inv_bind: Mat4,
}

/// Single bone-to-bone mapping entry from an embedded Havok `hkaSkeletonMapper`
/// (`source_bone -> target_bone` plus model-space `aFromBTransform` rotation offset).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimpleBoneMapping {
    pub bone_a: u16,
    pub bone_b: u16,
    pub a_from_b_rot: Quat,
}

/// Embedded `hkaSkeletonMapper` simple bone mapping (`source_char_id -> target`).
#[derive(Clone, Debug, PartialEq)]
pub struct SkeletonMapper {
    pub source_char_id: u32,
    pub simple_mappings: Vec<SimpleBoneMapping>,
}

/// Parsed `.sklb` skeleton preserving V1/V2/V2.1 connect metadata and embedded `hkaSkeletonMapper`s.
#[derive(Clone, Debug)]
pub struct SkeletonAsset {
    pub version: SklbVersion,
    pub character_id: u32,
    pub connect_bone_index: Option<u16>,
    pub connect_bone_ids: [u16; 4],
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Used in M3 redirected PAP mapper lookup")
    )]
    pub skeleton_mapper_ids: [u32; 4],
    pub bones: Vec<SkeletonBone>,
    pub bone_name_to_index: HashMap<String, usize>,
    pub mappers: Vec<SkeletonMapper>,
}

struct ParsedSklbHeader {
    version: SklbVersion,
    hkx_offset: usize,
    character_id: u32,
    connect_bone_index: Option<u16>,
    connect_bone_ids: [u16; 4],
    skeleton_mapper_ids: [u32; 4],
}

impl SkeletonAsset {
    pub fn parse_sklb(data: &[u8]) -> Result<Self> {
        let hdr = parse_sklb_header(data)?;
        let hkx_slice = data
            .get(hdr.hkx_offset..)
            .context("SKLB Havok offset out of bounds")?;
        let tagfile = Tagfile::parse(hkx_slice).context("Parsing SKLB embedded Havok Tagfile")?;
        let container = tagfile
            .find_variant("hkaAnimationContainer")
            .context("SKLB missing hkaAnimationContainer")?;
        let skel_id = container
            .get_array("skeletons")
            .and_then(|arr| arr.first())
            .and_then(HkValue::as_object_id)
            .context("SKLB hkaAnimationContainer missing skeletons[0]")?;
        let skel_obj = tagfile
            .object(skel_id)
            .context("SKLB skeleton object reference invalid")?;

        let (bones, bone_name_to_index) = extract_bones(&tagfile, skel_obj)?;
        let mappers = extract_mappers(&tagfile, &hdr.skeleton_mapper_ids);

        Ok(Self {
            version: hdr.version,
            character_id: hdr.character_id,
            connect_bone_index: hdr.connect_bone_index,
            connect_bone_ids: hdr.connect_bone_ids,
            skeleton_mapper_ids: hdr.skeleton_mapper_ids,
            bones,
            bone_name_to_index,
            mappers,
        })
    }

    #[must_use]
    pub fn mapper_for_source(&self, source_char_id: u32) -> Option<&SkeletonMapper> {
        self.mappers
            .iter()
            .find(|m| m.source_char_id == source_char_id)
    }
}

fn parse_sklb_header(data: &[u8]) -> Result<ParsedSklbHeader> {
    if data.len() < 16 || &data[0..4] != SKLB_MAGIC {
        bail!("Invalid SKLB header magic or truncated file");
    }
    let raw_ver = read_u32(data, 4)?;
    match raw_ver {
        SKLB_VER_0021 => {
            let layer_off = usize::from(read_u16(data, 8)?);
            let hkx_offset = usize::from(read_u16(data, 10)?);
            let hdr_end = layer_off.min(hkx_offset);
            let character_id = if hdr_end >= 16 {
                read_u32(data, 12)?
            } else {
                0
            };
            let skeleton_mapper_ids = if hdr_end >= 32 {
                [
                    read_u32(data, 16)?,
                    read_u32(data, 20)?,
                    read_u32(data, 24)?,
                    read_u32(data, 28)?,
                ]
            } else {
                [u32::MAX; 4]
            };
            Ok(ParsedSklbHeader {
                version: SklbVersion::V1_0021,
                hkx_offset,
                character_id,
                connect_bone_index: None,
                connect_bone_ids: [u16::MAX; 4],
                skeleton_mapper_ids,
            })
        }
        SKLB_VER_0031 | SKLB_VER_1031 => {
            if data.len() < 0x30 {
                bail!("SKLB V2 header truncated ({} bytes)", data.len());
            }
            let version = if raw_ver == SKLB_VER_1031 {
                SklbVersion::V2_1031
            } else {
                SklbVersion::V2_0031
            };
            let hkx_offset = read_u32(data, 0x0C)? as usize;
            let raw_conn = read_u16(data, 0x10)?;
            let character_id = read_u32(data, 0x14)?;
            let skeleton_mapper_ids = [
                read_u32(data, 0x18)?,
                read_u32(data, 0x1C)?,
                read_u32(data, 0x20)?,
                read_u32(data, 0x24)?,
            ];
            let (connect_bone_index, connect_bone_ids) = if version == SklbVersion::V2_1031 {
                (
                    None,
                    [
                        read_u16(data, 0x28)?,
                        read_u16(data, 0x2A)?,
                        read_u16(data, 0x2C)?,
                        read_u16(data, 0x2E)?,
                    ],
                )
            } else {
                ((raw_conn != u16::MAX).then_some(raw_conn), [u16::MAX; 4])
            };
            Ok(ParsedSklbHeader {
                version,
                hkx_offset,
                character_id,
                connect_bone_index,
                connect_bone_ids,
                skeleton_mapper_ids,
            })
        }
        other => bail!("Unsupported SKLB version 0x{other:08X}"),
    }
}

fn extract_bones(
    tagfile: &Tagfile,
    skel_obj: &HkObject,
) -> Result<(Vec<SkeletonBone>, HashMap<String, usize>)> {
    let raw_bones = skel_obj
        .get_array("bones")
        .context("hkaSkeleton missing bones")?;
    let raw_parents = skel_obj
        .get_array("parentIndices")
        .context("hkaSkeleton missing parentIndices")?;
    let raw_ref_pose = skel_obj
        .get_array("referencePose")
        .context("hkaSkeleton missing referencePose")?;

    let count = raw_bones.len();
    if raw_parents.len() != count || raw_ref_pose.len() != count {
        bail!(
            "hkaSkeleton array length mismatch: bones={}, parents={}, ref_pose={}",
            count,
            raw_parents.len(),
            raw_ref_pose.len()
        );
    }

    let mut names = Vec::with_capacity(count);
    let mut parents = Vec::with_capacity(count);
    let mut trs_list = Vec::with_capacity(count);
    let mut local_mats = Vec::with_capacity(count);
    let mut bone_name_to_index = HashMap::with_capacity(count);

    for i in 0..count {
        let bone_id = raw_bones[i]
            .as_object_id()
            .context("hkaSkeleton bone element is not an object")?;
        let name = tagfile
            .object(bone_id)
            .and_then(|o| o.get_str("name"))
            .unwrap_or("")
            .to_owned();
        let parent_index = raw_parents[i].as_i64().unwrap_or(-1) as i16;
        let trs = parse_qs_transform(raw_ref_pose[i].as_vec_f32())?;
        let local = trs.to_mat4();

        bone_name_to_index.entry(name.clone()).or_insert(i);
        names.push(name);
        parents.push(parent_index);
        trs_list.push(trs);
        local_mats.push(local);
    }

    let model_mats = compute_model_matrices(&parents, &local_mats);
    let bones = (0..count)
        .map(|i| {
            let model_bind = model_mats[i];
            let inv_bind = if model_bind.determinant().abs() > 1e-12 {
                model_bind.inverse()
            } else {
                Mat4::IDENTITY
            };
            SkeletonBone {
                name: names[i].clone(),
                parent_index: parents[i],
                local_bind_trs: trs_list[i],
                local_bind: local_mats[i],
                model_bind,
                inv_bind,
            }
        })
        .collect();

    Ok((bones, bone_name_to_index))
}

fn parse_qs_transform(vec: Option<&[f32]>) -> Result<BoneTrs> {
    let Some(v) = vec else {
        bail!("hkaSkeleton referencePose entry is not a VEC12");
    };
    if v.len() < 11 {
        bail!(
            "hkaSkeleton referencePose VEC12 truncated ({} floats)",
            v.len()
        );
    }
    let translation = Vec3::new(v[0], v[1], v[2]);
    let raw_rot = Quat::from_xyzw(v[4], v[5], v[6], v[7]);
    let rotation = if raw_rot.length_squared() > 1e-12 {
        raw_rot.normalize()
    } else {
        Quat::IDENTITY
    };
    let scale = Vec3::new(v[8], v[9], v[10]);
    Ok(BoneTrs {
        translation,
        rotation,
        scale,
    })
}

pub(crate) fn compute_model_matrices(parents: &[i16], locals: &[Mat4]) -> Vec<Mat4> {
    let n = locals.len();
    let mut out = vec![None; n];
    for i in 0..n {
        resolve_model_matrix(i, parents, locals, &mut out, 0);
    }
    out.into_iter()
        .enumerate()
        .map(|(i, m)| m.unwrap_or(locals[i]))
        .collect()
}

fn resolve_model_matrix(
    idx: usize,
    parents: &[i16],
    locals: &[Mat4],
    out: &mut [Option<Mat4>],
    depth: usize,
) -> Mat4 {
    if let Some(m) = out[idx] {
        return m;
    }
    let m = if depth < locals.len()
        && let Ok(p) = usize::try_from(parents[idx])
        && p < locals.len()
        && p != idx
    {
        resolve_model_matrix(p, parents, locals, out, depth + 1) * locals[idx]
    } else {
        locals[idx]
    };
    out[idx] = Some(m);
    m
}

fn extract_mappers(tagfile: &Tagfile, hdr_mapper_ids: &[u32; 4]) -> Vec<SkeletonMapper> {
    let hkx_mappers: Vec<&HkObject> = tagfile.objects_of_type("hkaSkeletonMapper").collect();
    let valid_ids: Vec<u32> = hdr_mapper_ids
        .iter()
        .copied()
        .filter(|&id| id != u32::MAX)
        .collect();

    let mut out = Vec::with_capacity(valid_ids.len());
    for (slot_idx, source_char_id) in valid_ids.into_iter().enumerate() {
        // Each valid header mapper ID corresponds to 2 embedded hkaSkeletonMapper objects;
        // slot_idx * 2 is the source -> target mapper.
        let Some(&mapper_obj) = hkx_mappers.get(slot_idx * 2) else {
            break;
        };
        let Some(mapping_id) = mapper_obj.get_object_id("mapping") else {
            continue;
        };
        let Some(mapping_obj) = tagfile.object(mapping_id) else {
            continue;
        };
        let Some(simple_arr) = mapping_obj.get_array("simpleMappings") else {
            continue;
        };
        let mut simple_mappings = Vec::with_capacity(simple_arr.len());
        for entry in simple_arr {
            let Some(entry_id) = entry.as_object_id() else {
                continue;
            };
            let Some(entry_obj) = tagfile.object(entry_id) else {
                continue;
            };
            let Some(a) = entry_obj
                .get_i64("boneA")
                .and_then(|v| u16::try_from(v).ok())
            else {
                continue;
            };
            let Some(b) = entry_obj
                .get_i64("boneB")
                .and_then(|v| u16::try_from(v).ok())
            else {
                continue;
            };
            let a_from_b_rot = entry_obj
                .get("aFromBTransform")
                .and_then(HkValue::as_vec_f32)
                .filter(|v| v.len() >= 8)
                .map_or(Quat::IDENTITY, |v| {
                    let q = Quat::from_xyzw(v[4], v[5], v[6], v[7]);
                    if q.length_squared() > 1e-12 {
                        q.normalize()
                    } else {
                        Quat::IDENTITY
                    }
                });
            simple_mappings.push(SimpleBoneMapping {
                bone_a: a,
                bone_b: b,
                a_from_b_rot,
            });
        }
        out.push(SkeletonMapper {
            source_char_id,
            simple_mappings,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_packed_int(out: &mut Vec<u8>, v: i64) {
        let neg = v < 0;
        let mut mag = v.unsigned_abs();
        let mut first = (((mag & 0x3F) as u8) << 1) | u8::from(neg);
        mag >>= 6;
        if mag != 0 {
            first |= 0x80;
        }
        out.push(first);
        while mag != 0 {
            let mut b = (mag & 0x7F) as u8;
            mag >>= 7;
            if mag != 0 {
                b |= 0x80;
            }
            out.push(b);
        }
    }

    fn push_str(out: &mut Vec<u8>, s: &str) {
        push_packed_int(out, s.len() as i64);
        out.extend_from_slice(s.as_bytes());
    }

    fn build_minimal_hkx_skeleton(bones: &[(&str, i16, Vec3)]) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&0xCAB0_0D1Eu32.to_le_bytes());
        buf.extend_from_slice(&0xD011_FACEu32.to_le_bytes());
        push_packed_int(&mut buf, 1);
        push_packed_int(&mut buf, 3);

        // Type 1: hkaBone (name STRING)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkaBone");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "name");
        push_packed_int(&mut buf, 10);

        // Type 2: hkaSkeleton (parentIndices ARRAY|INT, bones ARRAY|STRUCT, referencePose ARRAY|VEC12)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkaSkeleton");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 3);
        push_str(&mut buf, "parentIndices");
        push_packed_int(&mut buf, 0x10 | 2);
        push_str(&mut buf, "bones");
        push_packed_int(&mut buf, 0x10 | 9);
        push_str(&mut buf, "hkaBone");
        push_str(&mut buf, "referencePose");
        push_packed_int(&mut buf, 0x10 | 6);

        // Type 3: hkaAnimationContainer (skeletons ARRAY|OBJECT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkaAnimationContainer");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "skeletons");
        push_packed_int(&mut buf, 0x10 | 8);
        push_str(&mut buf, "hkaSkeleton");

        // Type 4: hkRootLevelContainerNamedVariant
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkRootLevelContainerNamedVariant");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 3);
        push_str(&mut buf, "name");
        push_packed_int(&mut buf, 10);
        push_str(&mut buf, "className");
        push_packed_int(&mut buf, 10);
        push_str(&mut buf, "variant");
        push_packed_int(&mut buf, 8);
        push_str(&mut buf, "object");

        // Type 5: hkRootLevelContainer
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkRootLevelContainer");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "namedVariants");
        push_packed_int(&mut buf, 0x10 | 9);
        push_str(&mut buf, "hkRootLevelContainerNamedVariant");

        // Type 6: hkaSkeletonMapperDataSimpleMapping (boneA INT, boneB INT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkaSkeletonMapperDataSimpleMapping");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "boneA");
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "boneB");
        push_packed_int(&mut buf, 2);

        // Type 7: hkaSkeletonMapperData (simpleMappings ARRAY|STRUCT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkaSkeletonMapperData");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "simpleMappings");
        push_packed_int(&mut buf, 0x10 | 9);
        push_str(&mut buf, "hkaSkeletonMapperDataSimpleMapping");

        // Type 8: hkaSkeletonMapper (mapping STRUCT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkaSkeletonMapper");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "mapping");
        push_packed_int(&mut buf, 9);
        push_str(&mut buf, "hkaSkeletonMapperData");

        // Remembered #1: hkRootLevelContainer -> #2
        push_packed_int(&mut buf, 4);
        push_packed_int(&mut buf, 5);
        buf.push(0b1);
        push_packed_int(&mut buf, 1);
        buf.push(0b111);
        push_packed_int(&mut buf, -1);
        push_str(&mut buf, "hkaAnimationContainer");
        push_packed_int(&mut buf, 2);

        // Remembered #2: hkaAnimationContainer -> #3
        push_packed_int(&mut buf, 4);
        push_packed_int(&mut buf, 3);
        buf.push(0b1);
        push_packed_int(&mut buf, 1);
        push_packed_int(&mut buf, 3);

        // Remembered #3: hkaSkeleton
        push_packed_int(&mut buf, 4);
        push_packed_int(&mut buf, 2);
        buf.push(0b111);
        push_packed_int(&mut buf, bones.len() as i64);
        push_packed_int(&mut buf, 4); // ARRAYINT hint
        for &(_, p, _) in bones {
            push_packed_int(&mut buf, i64::from(p));
        }
        push_packed_int(&mut buf, bones.len() as i64);
        buf.push(0b1); // hkaBone.name present
        for &(name, _, _) in bones {
            push_str(&mut buf, name);
        }
        push_packed_int(&mut buf, bones.len() as i64);
        for &(_, _, t) in bones {
            for f in [t.x, t.y, t.z, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0] {
                buf.extend_from_slice(&f.to_le_bytes());
            }
        }

        // Remembered #4: hkaSkeletonMapper (source -> target simpleMappings: [(0, 1)])
        push_packed_int(&mut buf, 4);
        push_packed_int(&mut buf, 8);
        buf.push(0b1); // mapping present
        buf.push(0b1); // simpleMappings present
        push_packed_int(&mut buf, 1); // count = 1
        buf.push(0b11); // boneA, boneB present
        push_packed_int(&mut buf, 4); // boneA ARRAYINT hint
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 4); // boneB ARRAYINT hint
        push_packed_int(&mut buf, 1);

        push_packed_int(&mut buf, 7);
        buf
    }

    #[test]
    fn quick_no_assets_havok_sklb_parses_v1_v2_and_v2_1031_headers() {
        assert_eq!(BoneTrs::IDENTITY.to_mat4(), Mat4::IDENTITY);
        let hkx = build_minimal_hkx_skeleton(&[
            ("j_kao", -1, Vec3::new(0.0, 1.6, 0.04)),
            ("j_ago", 0, Vec3::new(0.0, -0.05, 0.01)),
        ]);

        // V1 (0021)
        let mut v1 = vec![0u8; 0x30];
        v1[0..4].copy_from_slice(SKLB_MAGIC);
        v1[4..8].copy_from_slice(&SKLB_VER_0021.to_le_bytes());
        v1[8..10].copy_from_slice(&0x2Eu16.to_le_bytes());
        v1[10..12].copy_from_slice(&0x30u16.to_le_bytes());
        v1[12..16].copy_from_slice(&101u32.to_le_bytes());
        v1[16..32].copy_from_slice(&[0xFF; 16]);
        v1.extend_from_slice(&hkx);
        let s1 = SkeletonAsset::parse_sklb(&v1).expect("parse V1");
        assert_eq!(s1.version, SklbVersion::V1_0021);
        assert_eq!(s1.character_id, 101);
        assert_eq!(s1.connect_bone_index, None);
        assert_eq!(s1.bones.len(), 2);
        assert_eq!(s1.bones[0].name, "j_kao");
        assert_eq!(s1.bones[0].parent_index, -1);
        assert!((s1.bones[0].local_bind_trs.translation.y - 1.6).abs() < 1e-5);
        assert!((s1.bones[0].local_bind.w_axis.y - 1.6).abs() < 1e-5);
        assert!((s1.bones[1].model_bind.w_axis.y - 1.55).abs() < 1e-5);
        assert!(
            (s1.bones[1].inv_bind * s1.bones[1].model_bind - Mat4::IDENTITY)
                .x_axis
                .length()
                < 1e-5
        );
        assert_eq!(s1.bone_name_to_index.get("j_ago"), Some(&1));

        // V2 (0031) with connect_bone_index = 46 and source mapper 101
        let mut v2 = vec![0u8; 0x30];
        v2[0..4].copy_from_slice(SKLB_MAGIC);
        v2[4..8].copy_from_slice(&SKLB_VER_0031.to_le_bytes());
        v2[8..12].copy_from_slice(&0x30u32.to_le_bytes());
        v2[12..16].copy_from_slice(&0x30u32.to_le_bytes());
        v2[16..18].copy_from_slice(&46u16.to_le_bytes());
        v2[20..24].copy_from_slice(&301u32.to_le_bytes());
        v2[24..28].copy_from_slice(&101u32.to_le_bytes());
        v2[28..40].copy_from_slice(&[0xFF; 12]);
        v2.extend_from_slice(&hkx);
        let s2 = SkeletonAsset::parse_sklb(&v2).expect("parse V2");
        assert_eq!(s2.version, SklbVersion::V2_0031);
        assert_eq!(s2.connect_bone_index, Some(46));
        assert_eq!(s2.skeleton_mapper_ids[0], 101);
        assert_eq!(s2.mappers.len(), 1);
        let mapper = s2.mapper_for_source(101).expect("source 101 mapper");
        assert_eq!(mapper.source_char_id, 101);
        assert_eq!(
            mapper.simple_mappings,
            vec![SimpleBoneMapping {
                bone_a: 0,
                bone_b: 1,
                a_from_b_rot: Quat::IDENTITY,
            }]
        );

        // V2.1 (1031) with multi-anchor connect_bone_ids = [46, 51, 0xFFFF, 0xFFFF]
        let mut v21 = v2.clone();
        v21[4..8].copy_from_slice(&SKLB_VER_1031.to_le_bytes());
        v21[16..18].copy_from_slice(&0u16.to_le_bytes());
        v21[40..42].copy_from_slice(&46u16.to_le_bytes());
        v21[42..44].copy_from_slice(&51u16.to_le_bytes());
        v21[44..46].copy_from_slice(&u16::MAX.to_le_bytes());
        v21[46..48].copy_from_slice(&u16::MAX.to_le_bytes());
        let s21 = SkeletonAsset::parse_sklb(&v21).expect("parse V2.1 1031");
        assert_eq!(s21.version, SklbVersion::V2_1031);
        assert_eq!(s21.connect_bone_index, None);
        assert_eq!(s21.connect_bone_ids, [46, 51, u16::MAX, u16::MAX]);
    }
}
