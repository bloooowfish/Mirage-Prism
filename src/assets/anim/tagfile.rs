use std::collections::HashMap;

use anyhow::{Result, bail};

use super::ByteCursor;

const TAGFILE_SIG1: u32 = 0xCAB0_0D1E;
const TAGFILE_SIG2: u32 = 0xD011_FACE;
const PACKFILE_SIG1: u32 = 0x57E0_E057;
const PACKFILE_SIG2: u32 = 0x10C0_C010;
const MAX_ARRAY_LEN: usize = 64 * 1024 * 1024;
const MAX_NESTING_DEPTH: usize = 64;

const BASE_EMPTY: u8 = 0;
const BASE_BYTE: u8 = 1;
const BASE_INT: u8 = 2;
const BASE_REAL: u8 = 3;
const BASE_VEC4: u8 = 4;
const BASE_VEC8: u8 = 5;
const BASE_VEC12: u8 = 6;
const BASE_VEC16: u8 = 7;
const BASE_OBJECT: u8 = 8;
const BASE_STRUCT: u8 = 9;
const BASE_STRING: u8 = 10;

const FLAG_ARRAY: u32 = 0x10;
const FLAG_TUPLE: u32 = 0x20;

#[derive(Clone, Debug)]
struct HkTypeMember {
    name: String,
    base_type: u8,
    is_array: bool,
    is_tuple: bool,
    tuple_size: usize,
    class_name: Option<String>,
}

#[derive(Clone, Debug)]
struct HkType {
    name: String,
    /// Flattened member list (`all_members(parent) ++ own_members`), supporting arbitrary inheritance depth.
    all_members: Vec<HkTypeMember>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HkValue {
    Int(i64),
    Real(f32),
    Bytes(Vec<u8>),
    VecF32(Vec<f32>),
    String(String),
    Array(Vec<HkValue>),
    /// Resolved arena index into `Tagfile::objects`, or `None` for null.
    Object(Option<usize>),
    /// Temporary index into `remembered_objects` before deferred reference resolution.
    PendingRef(usize),
}

impl HkValue {
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Real(v) => Some(*v),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_vec_f32(&self) -> Option<&[f32]> {
        match self {
            Self::VecF32(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_array(&self) -> Option<&[HkValue]> {
        match self {
            Self::Array(arr) => Some(arr.as_slice()),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_object_id(&self) -> Option<usize> {
        match self {
            Self::Object(id) => *id,
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct HkObject {
    type_name: String,
    fields: HashMap<String, HkValue>,
}

impl HkObject {
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Used in M3 PAP animation class dispatch")
    )]
    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    #[must_use]
    pub fn get(&self, field: &str) -> Option<&HkValue> {
        self.fields.get(field)
    }

    #[must_use]
    pub fn get_str(&self, field: &str) -> Option<&str> {
        self.get(field)?.as_str()
    }

    #[must_use]
    pub fn get_i64(&self, field: &str) -> Option<i64> {
        self.get(field)?.as_i64()
    }

    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Used in M3 hkaSplineCompressedAnimation parsing")
    )]
    pub fn get_f32(&self, field: &str) -> Option<f32> {
        self.get(field)?.as_f32()
    }

    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Used in M3 hkaSplineCompressedAnimation parsing")
    )]
    pub fn get_bytes(&self, field: &str) -> Option<&[u8]> {
        self.get(field)?.as_bytes()
    }

    #[must_use]
    pub fn get_array(&self, field: &str) -> Option<&[HkValue]> {
        self.get(field)?.as_array()
    }

    #[must_use]
    pub fn get_object_id(&self, field: &str) -> Option<usize> {
        self.get(field)?.as_object_id()
    }
}

/// Parsed Havok Binary Tagfile v3 (`0xCAB00D1E 0xD011FACE`) object graph.
#[derive(Clone, Debug)]
pub struct Tagfile {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Retained for diagnostics and M3 tests")
    )]
    pub file_version: u8,
    root_id: Option<usize>,
    objects: Vec<HkObject>,
}

impl Tagfile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 8 {
            bail!("Havok tagfile too small ({} bytes)", data.len());
        }
        let mut cur = ByteCursor::new(data);
        let sig1 = cur.read_u32_le()?;
        let sig2 = cur.read_u32_le()?;
        if sig1 == PACKFILE_SIG1 && sig2 == PACKFILE_SIG2 {
            bail!("Havok Packfile container is not supported (expected Binary Tagfile v3)");
        }
        if sig1 != TAGFILE_SIG1 || sig2 != TAGFILE_SIG2 {
            bail!("Invalid Havok Tagfile magic: 0x{sig1:08X} 0x{sig2:08X}");
        }

        let mut state = ParserState::new(cur);
        state.parse_stream()?;
        state.finish()
    }

    #[must_use]
    pub fn root_object(&self) -> Option<&HkObject> {
        self.objects.get(self.root_id?)
    }

    #[must_use]
    pub fn object(&self, id: usize) -> Option<&HkObject> {
        self.objects.get(id)
    }

    pub fn objects_of_type<'a>(&'a self, type_name: &'a str) -> impl Iterator<Item = &'a HkObject> {
        self.objects
            .iter()
            .filter(move |obj| obj.type_name == type_name)
    }

    /// Finds the first `namedVariants` entry on `hkRootLevelContainer` matching `class_name`.
    #[must_use]
    pub fn find_variant(&self, class_name: &str) -> Option<&HkObject> {
        let root = self.root_object()?;
        let variants = root.get_array("namedVariants")?;
        for entry in variants {
            let Some(var_id) = entry.as_object_id() else {
                continue;
            };
            let Some(var_obj) = self.object(var_id) else {
                continue;
            };
            if var_obj.get_str("className") == Some(class_name) {
                let target_id = var_obj.get_object_id("variant")?;
                return self.object(target_id);
            }
        }
        None
    }
}

struct ParserState<'a> {
    cur: ByteCursor<'a>,
    file_version: u8,
    strings: Vec<String>,
    types: Vec<HkType>,
    remembered_objects: Vec<Option<usize>>,
    arena: Vec<HkObject>,
}

impl<'a> ParserState<'a> {
    fn new(cur: ByteCursor<'a>) -> Self {
        Self {
            cur,
            file_version: 0,
            strings: vec!["string".to_owned(), String::new()],
            types: vec![HkType {
                name: "object".to_owned(),
                all_members: Vec::new(),
            }],
            remembered_objects: Vec::new(),
            arena: Vec::new(),
        }
    }

    fn parse_stream(&mut self) -> Result<()> {
        while self.cur.remaining() > 0 {
            let tag = self.read_packed_int()?;
            match tag {
                1 => {
                    let ver = self.read_packed_int()?;
                    if ver != 3 {
                        bail!("Unsupported Havok Tagfile version {ver} (expected 3)");
                    }
                    self.file_version = 3;
                    self.remembered_objects.push(None);
                }
                2 => {
                    let ty = self.read_type()?;
                    self.types.push(ty);
                }
                3 => {
                    let _ = self.read_object(0)?;
                }
                4 => {
                    let id = self.read_object(0)?;
                    self.remembered_objects.push(Some(id));
                }
                6 => {
                    self.remembered_objects.push(None);
                }
                7 | -1 => break,
                other => bail!(
                    "Unsupported Havok Tagfile tag {other} at offset {}",
                    self.cur.pos()
                ),
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Tagfile> {
        let remembered = self.remembered_objects;
        for obj in &mut self.arena {
            for val in obj.fields.values_mut() {
                resolve_value_refs(val, &remembered)?;
            }
        }
        let root_id = remembered.get(1).copied().flatten();
        Ok(Tagfile {
            file_version: self.file_version,
            root_id,
            objects: self.arena,
        })
    }

    fn read_packed_int(&mut self) -> Result<i64> {
        let mut b = self.cur.read_u8()?;
        let neg = (b & 1) != 0;
        let mut acc = u64::from((b & 0x7F) >> 1);
        let mut shift = 6u32;
        while (b & 0x80) != 0 {
            if shift >= 63 {
                bail!("Havok packed integer overflow at offset {}", self.cur.pos());
            }
            b = self.cur.read_u8()?;
            acc |= u64::from(b & 0x7F) << shift;
            shift += 7;
        }
        let signed = i64::try_from(acc)
            .map_err(|_| anyhow::anyhow!("Havok packed integer out of i64 range"))?;
        Ok(if neg { -signed } else { signed })
    }

    fn read_non_neg_usize(&mut self, label: &str) -> Result<usize> {
        let raw = self.read_packed_int()?;
        usize::try_from(raw).map_err(|_| anyhow::anyhow!("Negative Havok {label} ({raw})"))
    }

    fn read_string(&mut self) -> Result<String> {
        let len = self.read_packed_int()?;
        if len < 0 {
            let idx = usize::try_from(-len)
                .map_err(|_| anyhow::anyhow!("Invalid string backref {len}"))?;
            let Some(cached) = self.strings.get(idx) else {
                bail!(
                    "String backref index {idx} out of bounds ({})",
                    self.strings.len()
                );
            };
            return Ok(cached.clone());
        }
        if len == 0 {
            return Ok(String::new());
        }
        let byte_len = usize::try_from(len)?;
        let bytes = self.cur.read_bytes(byte_len)?;
        let s = String::from_utf8_lossy(bytes).into_owned();
        self.strings.push(s.clone());
        Ok(s)
    }

    fn read_bitfield(&mut self, count: usize) -> Result<Vec<bool>> {
        let nbytes = count.div_ceil(8);
        let raw = self.cur.read_bytes(nbytes)?;
        let mut out = Vec::with_capacity(count);
        for &byte in raw {
            for bit in 0..8 {
                if out.len() < count {
                    out.push(((byte >> bit) & 1) != 0);
                }
            }
        }
        Ok(out)
    }

    fn read_type(&mut self) -> Result<HkType> {
        let name = self.read_string()?;
        let _version = self.read_packed_int()?;
        let parent_idx = self.read_non_neg_usize("parent type index")?;
        let member_count = self.read_non_neg_usize("member count")?;

        let Some(parent) = self.types.get(parent_idx) else {
            bail!("Parent type index {parent_idx} out of bounds");
        };
        let mut all_members = parent.all_members.clone();
        all_members.reserve(member_count);

        for _ in 0..member_count {
            let m_name = self.read_string()?;
            let raw_type = u32::try_from(self.read_packed_int()?)
                .map_err(|_| anyhow::anyhow!("Invalid negative member type"))?;
            let base_type = (raw_type & 0x0F) as u8;
            let is_array = (raw_type & FLAG_ARRAY) != 0;
            let is_tuple = (raw_type & FLAG_TUPLE) != 0;
            let tuple_size = if is_tuple {
                self.read_non_neg_usize("tuple size")?
            } else {
                0
            };
            let class_name = if base_type == BASE_OBJECT || base_type == BASE_STRUCT {
                Some(self.read_string()?)
            } else {
                None
            };
            all_members.push(HkTypeMember {
                name: m_name,
                base_type,
                is_array,
                is_tuple,
                tuple_size,
                class_name,
            });
        }
        Ok(HkType { name, all_members })
    }

    fn find_type_clone(&self, name: &str) -> Result<HkType> {
        self.types
            .iter()
            .rev()
            .find(|t| t.name == name)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Unknown Havok struct type '{name}'"))
    }

    fn read_object(&mut self, depth: usize) -> Result<usize> {
        if depth > MAX_NESTING_DEPTH {
            bail!("Havok object nesting depth exceeded");
        }
        let type_idx = self.read_non_neg_usize("object type index")?;
        let Some(ty) = self.types.get(type_idx).cloned() else {
            bail!("Object type index {type_idx} out of bounds");
        };
        self.read_struct_instance(&ty, depth + 1)
    }

    fn read_struct_instance(&mut self, ty: &HkType, depth: usize) -> Result<usize> {
        let bits = self.read_bitfield(ty.all_members.len())?;
        let mut fields = HashMap::with_capacity(ty.all_members.len());
        for (idx, member) in ty.all_members.iter().enumerate() {
            let val = if bits[idx] {
                self.read_member_value(member, depth)?
            } else {
                default_member_value(member)
            };
            fields.insert(member.name.clone(), val);
        }
        let id = self.arena.len();
        self.arena.push(HkObject {
            type_name: ty.name.clone(),
            fields,
        });
        Ok(id)
    }

    fn read_member_value(&mut self, member: &HkTypeMember, depth: usize) -> Result<HkValue> {
        if member.is_array {
            let count = self.read_non_neg_usize("array length")?;
            if count > MAX_ARRAY_LEN {
                bail!("Havok array length {count} exceeds limit");
            }
            if member.is_tuple {
                let mut rows = Vec::with_capacity(count);
                for _ in 0..count {
                    rows.push(self.read_array_values(member, member.tuple_size, depth)?);
                }
                return Ok(HkValue::Array(rows));
            }
            return self.read_array_values(member, count, depth);
        }
        if member.is_tuple {
            return self.read_array_values(member, member.tuple_size, depth);
        }
        self.read_scalar_value(member, depth)
    }

    fn read_scalar_value(&mut self, member: &HkTypeMember, depth: usize) -> Result<HkValue> {
        match member.base_type {
            BASE_EMPTY => Ok(HkValue::Int(0)),
            BASE_BYTE => Ok(HkValue::Int(i64::from(self.cur.read_u8()?))),
            BASE_INT => Ok(HkValue::Int(self.read_packed_int()?)),
            BASE_REAL => Ok(HkValue::Real(self.cur.read_f32_le()?)),
            BASE_VEC4 | BASE_VEC8 | BASE_VEC12 | BASE_VEC16 => {
                let n = vec_float_count(member.base_type);
                Ok(HkValue::VecF32(self.read_f32_vec(n)?))
            }
            BASE_OBJECT => {
                let rem_idx = self.read_non_neg_usize("object ref")?;
                Ok(HkValue::PendingRef(rem_idx))
            }
            BASE_STRUCT => {
                let cname = member.class_name.as_deref().ok_or_else(|| {
                    anyhow::anyhow!("Struct member '{}' missing class name", member.name)
                })?;
                let st = self.find_type_clone(cname)?;
                let id = self.read_struct_instance(&st, depth + 1)?;
                Ok(HkValue::Object(Some(id)))
            }
            BASE_STRING => Ok(HkValue::String(self.read_string()?)),
            other => bail!("Unsupported Havok base type {other} on '{}'", member.name),
        }
    }

    fn read_array_values(
        &mut self,
        member: &HkTypeMember,
        count: usize,
        depth: usize,
    ) -> Result<HkValue> {
        match member.base_type {
            BASE_EMPTY => Ok(HkValue::Array(vec![HkValue::Int(0); count])),
            BASE_BYTE => Ok(HkValue::Bytes(self.cur.read_bytes(count)?.to_vec())),
            BASE_INT => {
                if self.file_version >= 3 {
                    let _elem_width_hint = self.read_packed_int()?;
                }
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    out.push(HkValue::Int(self.read_packed_int()?));
                }
                Ok(HkValue::Array(out))
            }
            BASE_REAL => {
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    out.push(HkValue::Real(self.cur.read_f32_le()?));
                }
                Ok(HkValue::Array(out))
            }
            BASE_VEC4 | BASE_VEC8 | BASE_VEC12 | BASE_VEC16 => {
                let n = vec_float_count(member.base_type);
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    out.push(HkValue::VecF32(self.read_f32_vec(n)?));
                }
                Ok(HkValue::Array(out))
            }
            BASE_OBJECT => {
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    out.push(HkValue::PendingRef(
                        self.read_non_neg_usize("array object ref")?,
                    ));
                }
                Ok(HkValue::Array(out))
            }
            BASE_STRING => {
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    out.push(HkValue::String(self.read_string()?));
                }
                Ok(HkValue::Array(out))
            }
            BASE_STRUCT => self.read_soa_struct_array(member, count, depth),
            other => bail!(
                "Unsupported Havok array base type {other} on '{}'",
                member.name
            ),
        }
    }

    fn read_soa_struct_array(
        &mut self,
        member: &HkTypeMember,
        count: usize,
        depth: usize,
    ) -> Result<HkValue> {
        if depth > MAX_NESTING_DEPTH {
            bail!("Havok SoA struct nesting depth exceeded");
        }
        let cname = member
            .class_name
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Struct array '{}' missing class name", member.name))?;
        let st = self.find_type_clone(cname)?;
        let bits = self.read_bitfield(st.all_members.len())?;

        let start_id = self.arena.len();
        for _ in 0..count {
            self.arena.push(HkObject {
                type_name: st.name.clone(),
                fields: HashMap::with_capacity(st.all_members.len()),
            });
        }

        for (idx, sm) in st.all_members.iter().enumerate() {
            if !bits[idx] {
                let dv = default_member_value(sm);
                for i in 0..count {
                    self.arena[start_id + i]
                        .fields
                        .insert(sm.name.clone(), dv.clone());
                }
                continue;
            }
            self.read_soa_column(start_id, count, sm, depth + 1)?;
        }

        let refs = (0..count)
            .map(|i| HkValue::Object(Some(start_id + i)))
            .collect();
        Ok(HkValue::Array(refs))
    }

    fn read_soa_column(
        &mut self,
        start_id: usize,
        count: usize,
        sm: &HkTypeMember,
        depth: usize,
    ) -> Result<()> {
        if sm.is_tuple && !sm.is_array {
            for i in 0..count {
                let v = self.read_array_values(sm, sm.tuple_size, depth)?;
                self.arena[start_id + i].fields.insert(sm.name.clone(), v);
            }
            return Ok(());
        }
        if sm.is_array {
            for i in 0..count {
                let v = self.read_member_value(sm, depth)?;
                self.arena[start_id + i].fields.insert(sm.name.clone(), v);
            }
            return Ok(());
        }
        let col = self.read_array_values(sm, count, depth)?;
        match col {
            HkValue::Array(items) => {
                for (i, item) in items.into_iter().enumerate() {
                    self.arena[start_id + i]
                        .fields
                        .insert(sm.name.clone(), item);
                }
            }
            HkValue::Bytes(bytes) => {
                for (i, b) in bytes.into_iter().enumerate() {
                    self.arena[start_id + i]
                        .fields
                        .insert(sm.name.clone(), HkValue::Int(i64::from(b)));
                }
            }
            other => bail!("Unexpected SoA column value for '{}': {other:?}", sm.name),
        }
        Ok(())
    }

    fn read_f32_vec(&mut self, n: usize) -> Result<Vec<f32>> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(self.cur.read_f32_le()?);
        }
        Ok(v)
    }
}

fn vec_float_count(base_type: u8) -> usize {
    match base_type {
        BASE_VEC4 => 4,
        BASE_VEC8 => 8,
        BASE_VEC12 => 12,
        BASE_VEC16 => 16,
        _ => 0,
    }
}

fn default_member_value(member: &HkTypeMember) -> HkValue {
    if member.is_array {
        return if member.base_type == BASE_BYTE && !member.is_tuple {
            HkValue::Bytes(Vec::new())
        } else {
            HkValue::Array(Vec::new())
        };
    }
    if member.is_tuple {
        return HkValue::Array(Vec::new());
    }
    match member.base_type {
        BASE_EMPTY | BASE_BYTE | BASE_INT => HkValue::Int(0),
        BASE_REAL => HkValue::Real(0.0),
        BASE_VEC4 | BASE_VEC8 | BASE_VEC12 | BASE_VEC16 => {
            HkValue::VecF32(vec![0.0; vec_float_count(member.base_type)])
        }
        BASE_OBJECT => HkValue::Object(None),
        BASE_STRING => HkValue::String(String::new()),
        _ => HkValue::Object(None),
    }
}

fn resolve_value_refs(val: &mut HkValue, remembered: &[Option<usize>]) -> Result<()> {
    match val {
        HkValue::PendingRef(rem_idx) => {
            let idx = *rem_idx;
            let Some(&resolved) = remembered.get(idx) else {
                bail!(
                    "Havok object reference index {idx} out of bounds ({})",
                    remembered.len()
                );
            };
            *val = HkValue::Object(resolved);
        }
        HkValue::Array(items) => {
            for item in items {
                resolve_value_refs(item, remembered)?;
            }
        }
        _ => {}
    }
    Ok(())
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

    #[test]
    fn quick_no_assets_havok_tagfile_packed_int_inheritance_soa_and_forward_refs() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&TAGFILE_SIG1.to_le_bytes());
        buf.extend_from_slice(&TAGFILE_SIG2.to_le_bytes());

        // TAG_FILE_INFO (1), version = 3
        push_packed_int(&mut buf, 1);
        push_packed_int(&mut buf, 3);

        // Type 1: BaseA (parent=0, 1 member: tag INT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "BaseA");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "tag");
        push_packed_int(&mut buf, i64::from(BASE_INT));

        // Type 2: MidB (parent=1, 1 member: weight REAL)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "MidB");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "weight");
        push_packed_int(&mut buf, i64::from(BASE_REAL));

        // Type 3: LeafC (parent=2, 2 members: payload ARRAY|BYTE, indices ARRAY|INT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "LeafC");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 2);
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "payload");
        push_packed_int(&mut buf, i64::from(FLAG_ARRAY | u32::from(BASE_BYTE)));
        push_str(&mut buf, "indices");
        push_packed_int(&mut buf, i64::from(FLAG_ARRAY | u32::from(BASE_INT)));

        // Type 4: hkRootLevelContainerNamedVariant (parent=0: name STRING, className STRING, variant OBJECT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkRootLevelContainerNamedVariant");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 3);
        push_str(&mut buf, "name");
        push_packed_int(&mut buf, i64::from(BASE_STRING));
        push_str(&mut buf, "className");
        push_packed_int(&mut buf, i64::from(BASE_STRING));
        push_str(&mut buf, "variant");
        push_packed_int(&mut buf, i64::from(BASE_OBJECT));
        push_str(&mut buf, "object");

        // Type 5: hkRootLevelContainer (parent=0: namedVariants ARRAY|STRUCT)
        push_packed_int(&mut buf, 2);
        push_str(&mut buf, "hkRootLevelContainer");
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 1);
        push_str(&mut buf, "namedVariants");
        push_packed_int(&mut buf, i64::from(FLAG_ARRAY | u32::from(BASE_STRUCT)));
        push_str(&mut buf, "hkRootLevelContainerNamedVariant");

        // ObjectRemember #1: hkRootLevelContainer with FORWARD reference to remembered object #2
        push_packed_int(&mut buf, 4);
        push_packed_int(&mut buf, 5); // type 5
        buf.push(0b1); // namedVariants present
        push_packed_int(&mut buf, 1); // count = 1
        buf.push(0b111); // SoA bits: name, className, variant all present
        push_packed_int(&mut buf, -1); // interned "" backref!
        push_str(&mut buf, "LeafC");
        push_packed_int(&mut buf, 2); // forward ref to remembered #2

        // ObjectRemember #2: LeafC (3-level inheritance: 4 total members)
        push_packed_int(&mut buf, 4);
        push_packed_int(&mut buf, 3); // type 3
        buf.push(0b1111); // all 4 inherited + own members present
        push_packed_int(&mut buf, -123456); // BaseA::tag (negative multi-byte packed int)
        buf.extend_from_slice(&2.5f32.to_le_bytes()); // MidB::weight
        push_packed_int(&mut buf, 3); // payload len
        buf.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
        push_packed_int(&mut buf, 3); // indices len
        push_packed_int(&mut buf, 4); // v3 ARRAYINT element-width hint
        push_packed_int(&mut buf, -1);
        push_packed_int(&mut buf, 0);
        push_packed_int(&mut buf, 263);

        // TAG_FILE_END (7)
        push_packed_int(&mut buf, 7);

        let tf = Tagfile::parse(&buf).expect("parse synthetic tagfile");
        assert_eq!(tf.file_version, 3);
        let leaf = tf.find_variant("LeafC").expect("forward-ref variant");
        assert_eq!(leaf.type_name(), "LeafC");
        assert_eq!(leaf.get_i64("tag"), Some(-123456));
        assert_eq!(leaf.get_f32("weight"), Some(2.5));
        assert_eq!(leaf.get_bytes("payload"), Some(&[0xAA, 0xBB, 0xCC][..]));
        let idxs: Vec<i64> = leaf
            .get_array("indices")
            .unwrap()
            .iter()
            .filter_map(HkValue::as_i64)
            .collect();
        assert_eq!(idxs, vec![-1, 0, 263]);
    }

    #[test]
    fn quick_no_assets_havok_tagfile_rejects_packfile_and_corrupt_data() {
        assert!(Tagfile::parse(&[]).is_err());
        assert!(Tagfile::parse(b"short").is_err());

        let mut packfile = Vec::new();
        packfile.extend_from_slice(&PACKFILE_SIG1.to_le_bytes());
        packfile.extend_from_slice(&PACKFILE_SIG2.to_le_bytes());
        let err = Tagfile::parse(&packfile).unwrap_err();
        assert!(err.to_string().contains("Packfile"));

        let mut bad_ver = Vec::new();
        bad_ver.extend_from_slice(&TAGFILE_SIG1.to_le_bytes());
        bad_ver.extend_from_slice(&TAGFILE_SIG2.to_le_bytes());
        push_packed_int(&mut bad_ver, 1);
        push_packed_int(&mut bad_ver, 4);
        assert!(Tagfile::parse(&bad_ver).is_err());
    }
}
