use std::io::Cursor;

use physis::Platform;
use physis::sqpack::SqPackData;
use zlib_rs::{DeflateConfig, compress_bound, compress_slice};

use crate::sqpack::{peek_large_standard, read_standard_parallel};

const BLOCK: usize = 16 * 1024;
/// Bytes of padding before the file inside the synthetic `.dat`, so offsets are non-zero.
const DAT_PREFIX: usize = 384;

/// Deterministic payload with both compressible runs and noisy stretches.
fn payload(len: usize) -> Vec<u8> {
    let mut state = 0x1234_5678u32;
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

/// Builds a Win32 SqPack standard file; every third block is stored uncompressed.
fn standard_dat(data: &[u8]) -> (Vec<u8>, u64) {
    let mut blocks = Vec::new();
    let mut offsets = Vec::new();
    for (i, chunk) in data.chunks(BLOCK).enumerate() {
        offsets.push(blocks.len() as u32);
        let (x, body) = if i % 3 == 2 {
            (32000i32, chunk.to_vec())
        } else {
            let packed = raw_deflate(chunk);
            (packed.len() as i32, packed)
        };
        blocks.extend_from_slice(&16u32.to_le_bytes());
        blocks.extend_from_slice(&0u32.to_le_bytes());
        blocks.extend_from_slice(&x.to_le_bytes());
        blocks.extend_from_slice(&(chunk.len() as i32).to_le_bytes());
        blocks.extend_from_slice(&body);
        while blocks.len() % 128 != 0 {
            blocks.push(0);
        }
    }
    let table_len = offsets.len() * 8;
    let header_size = (24 + table_len).next_multiple_of(128) as u32;
    let mut dat = vec![0xEEu8; DAT_PREFIX];
    let offset = dat.len() as u64;
    dat.extend_from_slice(&header_size.to_le_bytes());
    dat.extend_from_slice(&2u32.to_le_bytes());
    dat.extend_from_slice(&(data.len() as u32).to_le_bytes());
    dat.extend_from_slice(&[0u8; 8]);
    dat.extend_from_slice(&(offsets.len() as u32).to_le_bytes());
    for &block_offset in &offsets {
        dat.extend_from_slice(&block_offset.to_le_bytes());
        dat.extend_from_slice(&[0u8; 4]);
    }
    dat.resize(offset as usize + header_size as usize, 0);
    dat.extend_from_slice(&blocks);
    (dat, offset)
}

#[test]
fn parallel_standard_read_matches_physis_serial_reader() {
    let data = payload(37 * BLOCK + 1234);
    let (dat, offset) = standard_dat(&data);

    let mut cursor = Cursor::new(dat.clone());
    let file = peek_large_standard(&mut cursor, offset, 1)
        .expect("peek")
        .expect("standard file");
    let parallel = read_standard_parallel(&mut cursor, offset, file).expect("parallel read");
    let serial = SqPackData::read_from_reader(Platform::Win32, &mut Cursor::new(dat), offset)
        .expect("physis read");

    assert_eq!(parallel.len(), data.len());
    assert!(parallel == data, "parallel output differs from source data");
    assert!(parallel == serial, "parallel output differs from physis");
}

#[test]
fn parallel_standard_peek_skips_small_or_non_standard_files() {
    let data = payload(2 * BLOCK);
    let (mut dat, offset) = standard_dat(&data);
    let min = data.len() as u32 + 1;
    assert_eq!(
        peek_large_standard(&mut Cursor::new(dat.clone()), offset, min).expect("peek"),
        None
    );
    dat[offset as usize + 4] = 4; // texture file type
    assert_eq!(
        peek_large_standard(&mut Cursor::new(dat), offset, 1).expect("peek"),
        None
    );
}

#[test]
fn parallel_standard_rejects_truncated_block_data() {
    let data = payload(5 * BLOCK);
    let (mut dat, offset) = standard_dat(&data);
    dat.truncate(dat.len() - 200);
    let mut cursor = Cursor::new(dat);
    let file = peek_large_standard(&mut cursor, offset, 1)
        .expect("peek")
        .expect("standard file");
    assert!(read_standard_parallel(&mut cursor, offset, file).is_err());
}
