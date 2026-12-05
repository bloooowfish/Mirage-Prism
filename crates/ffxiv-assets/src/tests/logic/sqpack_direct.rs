use std::io::Cursor;

use physis::Platform;
use physis::sqpack::SqPackData;
use zlib_rs::{DeflateConfig, compress_bound, compress_slice};

use crate::sqpack::{MODEL_HEADER_LEN, ModelLods, read_file_direct};

const BLOCK: usize = 16 * 1024;
/// Bytes of padding before the file inside the synthetic `.dat`, so offsets are non-zero.
const DAT_PREFIX: usize = 384;

/// Deterministic payload with both compressible runs and noisy stretches.
fn payload(len: usize, seed: u32) -> Vec<u8> {
    let mut state = 0x1234_5678u32 ^ seed;
    (0..len)
        .map(|i| {
            if (i / 4096) % 3 == 0 {
                (i % 251) as u8
            } else {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 24) as u8
            }
        })
        .collect()
}

fn raw_deflate(input: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; compress_bound(input.len())];
    let config = DeflateConfig {
        window_bits: -15,
        ..DeflateConfig::default()
    };
    let (packed, code) = compress_slice(&mut out, input, config);
    assert_eq!(code, zlib_rs::ReturnCode::Ok);
    packed.to_vec()
}

/// Appends `data` as 16 KiB SqPack blocks (every third stored uncompressed), each padded to 128
/// bytes. Returns the on-disk size of each block.
fn push_blocks(out: &mut Vec<u8>, data: &[u8], block_index: &mut usize) -> Vec<usize> {
    let mut sizes = Vec::new();
    for chunk in data.chunks(BLOCK) {
        let start = out.len();
        let (x, body) = if *block_index % 3 == 2 {
            (32000i32, chunk.to_vec())
        } else {
            let packed = raw_deflate(chunk);
            (packed.len() as i32, packed)
        };
        *block_index += 1;
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&(chunk.len() as i32).to_le_bytes());
        out.extend_from_slice(&body);
        while !out.len().is_multiple_of(128) {
            out.push(0);
        }
        sizes.push(out.len() - start);
    }
    sizes
}

/// Wraps a file info header (padded to 128) and its data region into a `.dat` image.
fn dat_with(mut info: Vec<u8>, data: &[u8]) -> (Vec<u8>, u64) {
    let header_size = info.len().next_multiple_of(128);
    info[0..4].copy_from_slice(&(header_size as u32).to_le_bytes());
    info.resize(header_size, 0);
    let mut dat = vec![0xEEu8; DAT_PREFIX];
    let offset = dat.len() as u64;
    dat.extend_from_slice(&info);
    dat.extend_from_slice(data);
    (dat, offset)
}

fn file_info_prefix(file_type: u32, file_size: usize) -> Vec<u8> {
    let mut info = Vec::new();
    info.extend_from_slice(&0u32.to_le_bytes()); // patched by `dat_with`
    info.extend_from_slice(&file_type.to_le_bytes());
    info.extend_from_slice(&(file_size as u32).to_le_bytes());
    info
}

fn standard_dat(data: &[u8]) -> (Vec<u8>, u64) {
    let mut blocks = Vec::new();
    let mut index = 0;
    let sizes = push_blocks(&mut blocks, data, &mut index);
    let mut info = file_info_prefix(2, data.len());
    info.extend_from_slice(&[0u8; 8]);
    info.extend_from_slice(&(sizes.len() as u32).to_le_bytes());
    let mut offset = 0u32;
    for size in sizes {
        info.extend_from_slice(&offset.to_le_bytes());
        info.extend_from_slice(&[0u8; 4]);
        offset += size as u32;
    }
    dat_with(info, &blocks)
}

/// A texture with a raw `.tex` header and three mip LODs.
fn texture_dat(tex_header: &[u8], mips: &[Vec<u8>]) -> (Vec<u8>, u64, usize) {
    let mut data = tex_header.to_vec();
    let mut index = 0;
    let mut lods = Vec::new();
    let mut table = Vec::new();
    for mip in mips {
        let offset = data.len();
        let sizes = push_blocks(&mut data, mip, &mut index);
        lods.push((offset, data.len() - offset, mip.len(), sizes.len()));
        table.extend(sizes);
    }
    let total = tex_header.len() + mips.iter().map(Vec::len).sum::<usize>();
    let mut info = file_info_prefix(4, total);
    info.extend_from_slice(&[0u8; 8]);
    info.extend_from_slice(&(lods.len() as u32).to_le_bytes());
    let mut block_offset = 0u32;
    for (offset, compressed, decompressed, count) in lods {
        for value in [offset, compressed, decompressed] {
            info.extend_from_slice(&(value as u32).to_le_bytes());
        }
        info.extend_from_slice(&block_offset.to_le_bytes());
        info.extend_from_slice(&(count as u32).to_le_bytes());
        block_offset += count as u32;
    }
    for size in table {
        info.extend_from_slice(&(size as i16).to_le_bytes());
    }
    let (dat, offset) = dat_with(info, &data);
    (dat, offset, total)
}

/// Model sections in file order: stack, runtime, then vertex/index for LOD0..2.
fn model_dat(sections: &[Vec<u8>; 8]) -> (Vec<u8>, u64) {
    let mut data = Vec::new();
    let mut index = 0;
    let mut offsets = [0u32; 8];
    let mut counts = [0u16; 8];
    let mut table = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        offsets[i] = data.len() as u32;
        let sizes = push_blocks(&mut data, section, &mut index);
        counts[i] = sizes.len() as u16;
        table.extend(sizes);
    }
    let lens: Vec<u32> = sections.iter().map(|s| s.len() as u32).collect();
    let total: u32 = lens.iter().sum();
    // `ModelMemorySizes` field order: stack, runtime, vertex[3], edge[3], index[3].
    let reorder =
        |v: &[u32; 8]| -> [u32; 11] { [v[0], v[1], v[2], v[4], v[6], 0, 0, 0, v[3], v[5], v[7]] };
    let lens_arr: [u32; 8] = lens.clone().try_into().expect("8 sections");
    let mut info = file_info_prefix(3, total as usize);
    info.extend_from_slice(&(table.len() as u32).to_le_bytes()); // num_blocks
    info.extend_from_slice(&(table.len() as u32).to_le_bytes()); // num_used_blocks
    info.extend_from_slice(&5u32.to_le_bytes()); // version
    for field in [reorder(&lens_arr), reorder(&lens_arr), reorder(&offsets)] {
        for value in field {
            info.extend_from_slice(&value.to_le_bytes());
        }
    }
    let counts32: [u32; 8] = counts.map(u32::from);
    let index_fields = reorder(&[0, 0, 0, 0, 0, 0, 0, 0]);
    for value in index_fields {
        info.extend_from_slice(&(value as u16).to_le_bytes());
    }
    for value in reorder(&counts32) {
        info.extend_from_slice(&(value as u16).to_le_bytes());
    }
    info.extend_from_slice(&4u16.to_le_bytes()); // vertex declarations
    info.extend_from_slice(&2u16.to_le_bytes()); // materials
    info.extend_from_slice(&[3, 7, 0, 0]); // lods, index streaming (non-1 true), edge, pad
    assert_eq!(info.len(), 208);
    for size in table {
        info.extend_from_slice(&(size as u16).to_le_bytes());
    }
    dat_with(info, &data)
}

fn physis_read(dat: &[u8], offset: u64) -> Vec<u8> {
    SqPackData::read_from_reader(Platform::Win32, &mut Cursor::new(dat.to_vec()), offset)
        .expect("physis read")
}

fn direct_read(dat: &[u8], offset: u64, lods: ModelLods) -> Vec<u8> {
    read_file_direct(&mut Cursor::new(dat.to_vec()), offset, lods).expect("direct read")
}

#[test]
fn direct_standard_read_matches_physis() {
    for len in [1234, 37 * BLOCK + 1234] {
        let data = payload(len, 1);
        let (dat, offset) = standard_dat(&data);
        let direct = direct_read(&dat, offset, ModelLods::All);
        assert!(
            direct == data,
            "standard output differs from source ({len} bytes)"
        );
        assert!(
            direct == physis_read(&dat, offset),
            "standard differs from physis"
        );
    }
}

#[test]
fn direct_standard_read_inflates_large_files_in_parallel() {
    let data = payload(8 * 1024 * 1024 + 5 * BLOCK + 77, 2);
    let (dat, offset) = standard_dat(&data);
    let direct = direct_read(&dat, offset, ModelLods::All);
    assert!(
        direct == data,
        "parallel standard output differs from source"
    );
}

#[test]
fn direct_texture_read_matches_physis() {
    let header = payload(80 + 13 * 4, 3);
    let mips = vec![
        payload(5 * BLOCK + 99, 4),
        payload(BLOCK + 7, 5),
        payload(300, 6),
    ];
    let (dat, offset, total) = texture_dat(&header, &mips);
    let direct = direct_read(&dat, offset, ModelLods::All);
    assert_eq!(direct.len(), total);
    assert!(
        direct == physis_read(&dat, offset),
        "texture differs from physis"
    );
    assert_eq!(&direct[..header.len()], header.as_slice());
}

fn model_sections() -> [Vec<u8>; 8] {
    [
        payload(900, 10),
        payload(BLOCK + 40, 11),
        payload(3 * BLOCK + 5, 12),
        payload(BLOCK / 2, 13),
        payload(2 * BLOCK, 14),
        payload(700, 15),
        Vec::new(),
        Vec::new(),
    ]
}

#[test]
fn direct_model_read_matches_physis() {
    let (dat, offset) = model_dat(&model_sections());
    let direct = direct_read(&dat, offset, ModelLods::All);
    assert!(
        direct == physis_read(&dat, offset),
        "model differs from physis"
    );
}

#[test]
fn direct_model_lod0_keeps_physis_layout_for_lod0() {
    let sections = model_sections();
    let (dat, offset) = model_dat(&sections);
    let full = physis_read(&dat, offset);
    let lod0 = direct_read(&dat, offset, ModelLods::Lod0);
    let lod0_end = MODEL_HEADER_LEN + sections[..4].iter().map(Vec::len).sum::<usize>();
    assert_eq!(lod0.len(), lod0_end);
    assert_eq!(&lod0[MODEL_HEADER_LEN..], &full[MODEL_HEADER_LEN..lod0_end]);
    // version, stack/runtime sizes, declaration/material counts, LOD0 offsets and sizes.
    assert_eq!(lod0[..0x14], full[..0x14]);
    for at in [0x1C, 0x28, 0x34] {
        assert_eq!(lod0[at..at + 4], full[at..at + 4], "LOD0 field at {at:#x}");
    }
    for at in [0x14, 0x18, 0x20, 0x24, 0x2C, 0x30, 0x38, 0x3C] {
        assert_eq!(
            lod0[at..at + 4],
            [0; 4],
            "LOD1/2 field at {at:#x} should be zero"
        );
    }
    assert_eq!(lod0[0x40..0x44], full[0x40..0x44]);
}

#[test]
fn direct_read_rejects_truncated_block_data() {
    let data = payload(5 * BLOCK, 7);
    let (mut dat, offset) = standard_dat(&data);
    dat.truncate(dat.len() - 200);
    assert!(read_file_direct(&mut Cursor::new(dat), offset, ModelLods::All).is_err());
}
