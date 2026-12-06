use std::io::{Cursor, Read, Seek, SeekFrom};

use crate::sqpack::CachedReader;

const KIB: usize = 1024;
const BLOCK: usize = 16 * KIB;

/// In-memory file that counts underlying `read` calls (stand-in for `ReadFile` syscalls).
struct CountingFile {
    inner: Cursor<Vec<u8>>,
    reads: usize,
}

impl CountingFile {
    fn new(len: usize) -> Self {
        Self {
            inner: Cursor::new(pattern(len)),
            reads: 0,
        }
    }
}

impl Read for CountingFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reads += 1;
        self.inner.read(buf)
    }
}

impl Seek for CountingFile {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31) ^ (i >> 9)) as u8)
        .collect()
}

fn reader(len: usize) -> CachedReader<CountingFile> {
    CachedReader::with_capacities(
        CountingFile::new(len),
        CachedReader::<CountingFile>::MAIN_CAPACITY,
        CachedReader::<CountingFile>::AUX_CAPACITY,
    )
}

fn read_at(r: &mut CachedReader<CountingFile>, pos: u64, len: usize) -> Vec<u8> {
    r.seek(SeekFrom::Start(pos)).expect("seek");
    let mut out = vec![0u8; len];
    r.read_exact(&mut out).expect("read_exact");
    out
}

/// Mirrors `physis::read_texture_file`: per block, jump to the data, then seek back to the
/// 2-byte block-size table entry.
fn read_texture_like(r: &mut CachedReader<CountingFile>, table: u64, data: u64, blocks: usize) {
    r.seek(SeekFrom::Start(table)).expect("seek table");
    let mut running = data;
    for _ in 0..blocks {
        let original = r.stream_position().expect("pos");
        r.seek(SeekFrom::Start(running)).expect("seek data");
        let mut header = [0u8; 16];
        r.read_exact(&mut header).expect("block header");
        let mut body = vec![0u8; BLOCK - 16];
        r.read_exact(&mut body).expect("block body");
        r.seek(SeekFrom::Start(original)).expect("seek back");
        let mut size = [0u8; 2];
        r.read_exact(&mut size).expect("block size");
        running += BLOCK as u64;
    }
}

#[test]
fn cached_reader_matches_ground_truth_for_random_access() {
    let len = 3 * 1024 * KIB;
    let truth = pattern(len);
    let mut r = reader(len);
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = |m: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % m
    };
    for _ in 0..2_000 {
        let read_len = 1 + next(300 * KIB as u64) as usize;
        let pos = next((len - read_len) as u64) as usize;
        let got = read_at(&mut r, pos as u64, read_len);
        assert_eq!(got, truth[pos..pos + read_len], "pos={pos} len={read_len}");
    }
}

#[test]
fn cached_reader_reads_past_end_as_short_or_zero() {
    let len = 10 * KIB;
    let mut r = reader(len);
    r.seek(SeekFrom::Start((len - 4) as u64)).expect("seek");
    let mut buf = [0u8; 16];
    assert_eq!(r.read(&mut buf).expect("tail read"), 4);
    assert_eq!(r.read(&mut buf).expect("eof read"), 0);
    r.seek(SeekFrom::Start(len as u64 + 100))
        .expect("seek past end");
    assert_eq!(r.read(&mut buf).expect("past-end read"), 0);
}

#[test]
fn cached_reader_texture_back_seeks_do_not_thrash() {
    // 4 MiB of texture data: a single 256 KiB window needed ~2 refills per block (~512 reads).
    let blocks = 256;
    let table = 4 * KIB as u64;
    let data = 64 * KIB as u64;
    let mut r = reader(data as usize + blocks * BLOCK + KIB);
    read_texture_like(&mut r, table, data, blocks);
    let streaming_floor = blocks * BLOCK / CachedReader::<CountingFile>::MAIN_CAPACITY;
    let reads = r.get_ref().reads;
    assert!(
        reads <= streaming_floor + 4,
        "texture pattern used {reads} underlying reads (floor {streaming_floor})"
    );
}

#[test]
fn cached_reader_consecutive_textures_keep_both_streams() {
    let blocks = 64;
    let tex_span = 64 * KIB + blocks * BLOCK;
    let mut r = reader(2 * tex_span + KIB);
    read_texture_like(&mut r, 4 * KIB as u64, 64 * KIB as u64, blocks);
    let first = r.get_ref().reads;
    let base = tex_span as u64;
    read_texture_like(
        &mut r,
        base + 4 * KIB as u64,
        base + 64 * KIB as u64,
        blocks,
    );
    let second = r.get_ref().reads - first;
    let floor = blocks * BLOCK / CachedReader::<CountingFile>::MAIN_CAPACITY;
    assert!(first <= floor + 4, "first texture used {first} reads");
    assert!(second <= floor + 4, "second texture used {second} reads");
}

#[test]
fn cached_reader_streams_standard_files_through_main_window() {
    // Block table first, then strictly forward data blocks (`read_standard_file`).
    let blocks = 192;
    let data = 8 * KIB as u64;
    let mut r = reader(data as usize + blocks * BLOCK);
    let _table = read_at(&mut r, 0, blocks * 8);
    for b in 0..blocks {
        let _ = read_at(&mut r, data + (b * BLOCK) as u64, BLOCK);
    }
    let floor = blocks * BLOCK / CachedReader::<CountingFile>::MAIN_CAPACITY;
    let reads = r.get_ref().reads;
    assert!(
        reads <= floor + 3,
        "standard stream used {reads} reads (floor {floor})"
    );
}

#[test]
fn cached_reader_large_reads_bypass_windows() {
    let len = 1024 * KIB;
    let truth = pattern(len);
    let mut r = reader(len);
    let big = CachedReader::<CountingFile>::MAIN_CAPACITY + 7;
    let got = read_at(&mut r, 1000, big);
    assert_eq!(got, truth[1000..1000 + big]);
    // A following small read just behind the bypassed range still refills correctly.
    let got = read_at(&mut r, 500, 64);
    assert_eq!(got, truth[500..564]);
}
