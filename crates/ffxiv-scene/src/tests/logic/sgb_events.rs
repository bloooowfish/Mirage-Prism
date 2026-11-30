use crate::scene::sgb_timeline::{
    SgbTimelineData, evaluate_layout_timelines, evaluate_sgb_timelines,
};

const ID: u32 = 9;

fn put_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u16(buf: &mut [u8], off: usize, v: u16) {
    buf[off..off + 2].copy_from_slice(&v.to_le_bytes());
}

fn block(buf: &mut Vec<u8>, tag: &[u8; 4], len: usize) -> usize {
    let start = buf.len();
    buf.resize(start + len, 0);
    buf[start..start + 4].copy_from_slice(tag);
    put_u32(buf, start + 4, len as u32);
    start
}

// One member bound to one TMTR. TMDH holds the four-second loop period even for a lone event.
fn timeline(
    events: &[(&[u8; 4], u16, u32)],
    looping: bool,
    auto: bool,
    state: u8,
) -> SgbTimelineData {
    evaluate_sgb_timelines(&timeline_bytes(events, looping, auto), state)
}

fn timeline_bytes(events: &[(&[u8; 4], u16, u32)], looping: bool, auto: bool) -> Vec<u8> {
    let mut data = vec![0; 0x108];
    data[..4].copy_from_slice(b"SGB1");
    data[12..16].copy_from_slice(b"SCN1");
    put_u32(&mut data, 12 + 0x18, 0x60 - 20);
    put_u32(&mut data, 0x60, 0x20);
    put_u32(&mut data, 0x64, 1);
    let tp = 0x80;
    put_u32(&mut data, tp, 1);
    put_u32(&mut data, tp + 8, 0x100 - tp as u32);
    put_u32(&mut data, tp + 12, 1);
    put_u32(&mut data, tp + 20, 0x108 - tp as u32);
    data[tp + 0x20] = auto as u8;
    data[tp + 0x21] = looping as u8;
    put_u32(&mut data, 0x104, ID);
    let tmb = block(&mut data, b"TMLB", 12);
    put_u32(&mut data, tmb + 8, (3 + events.len()) as u32);
    let h = block(&mut data, b"TMDH", 16);
    put_u16(&mut data, h + 12, 120);
    let a = block(&mut data, b"TMAC", 32);
    put_u32(&mut data, a + 20, 20);
    put_u32(&mut data, a + 24, 1);
    put_u16(&mut data, a + 28, 1);
    let r = block(
        &mut data,
        b"TMTR",
        24 + (2 * events.len()).next_multiple_of(4),
    );
    put_u16(&mut data, r + 8, 1);
    put_u32(&mut data, r + 12, 16);
    put_u32(&mut data, r + 16, events.len() as u32);
    for (i, &(tag, frame, arg)) in events.iter().enumerate() {
        let id = (2 + i) as u16;
        put_u16(&mut data, r + 24 + 2 * i, id);
        let c = block(&mut data, tag, 24);
        put_u16(&mut data, c + 8, id);
        put_u16(&mut data, c + 10, frame);
        put_u32(&mut data, c + 20, arg);
    }
    let size = (data.len() - tmb) as u32;
    put_u32(&mut data, tmb + 4, size);
    data
}

#[test]
fn placed_switches_resolve_authored_slot_ids_at_frame_zero() {
    let mut bytes = timeline_bytes(&[(b"C109", 0, 1)], false, false);
    let off = timeline_bytes(&[(b"C109", 0, 0)], false, false);
    let second = 0x80 + 0x2c;
    put_u32(&mut bytes, 0x64, 2);
    put_u32(&mut bytes, second, 2);
    put_u32(&mut bytes, second + 8, (0x100 - second) as u32);
    put_u32(&mut bytes, second + 12, 1);
    let tmb_offset = (bytes.len() - second) as u32;
    put_u32(&mut bytes, second + 20, tmb_offset);
    bytes.extend_from_slice(&off[0x108..]);
    let action = bytes.len();
    bytes.resize(action + 28, 0);
    put_u32(&mut bytes, 12 + 0x28, (action - 20) as u32);
    put_u32(&mut bytes, action + 24, 1);
    bytes[action + 5..action + 7].copy_from_slice(&[2, 1]);
    let light = |bytes: &[u8], placed| {
        evaluate_layout_timelines(bytes, 0, placed)
            .initial
            .light_active
            .get(&ID)
            .copied()
    };
    assert_eq!(light(&bytes, true), Some(false));
    assert_eq!(light(&bytes, false), None);
    bytes[action + 5..action + 7].copy_from_slice(&[1, 2]);
    assert_eq!(light(&bytes, true), Some(true));
    bytes[action + 7] = 3;
    assert_eq!(light(&bytes, true), None);
}

#[test]
fn all_delayed_boolean_channels_change_at_the_authored_time() {
    let cases: &[(&[u8; 4], u32, bool)] = &[
        (b"C019", 0, false),
        (b"C104", 0, false),
        (b"C109", 0, false),
        (b"C110", 0, false),
        (b"C058", 0, true),
        (b"C059", 1, false),
        (b"C140", 0, false),
    ];
    for &(tag, arg, enabled) in cases {
        for looping in [true, false] {
            let tl = timeline(&[(tag, 30, arg)], looping, true, 0);
            let tracks = &tl.tracks[&ID];
            assert!(
                !tl.initial.visibility.contains_key(&ID)
                    && !tl.initial.light_active.contains_key(&ID)
                    && !tl.initial.emissive_off.contains(&ID)
                    && !tl.initial.vfx_active.contains_key(&ID)
            );
            let track = match tag {
                b"C019" | b"C104" => tracks.visibility.as_ref(),
                b"C109" => tracks.light_active.as_ref(),
                b"C110" => tracks.emissive.as_ref(),
                _ => tracks.vfx_active.as_ref(),
            }
            .unwrap();
            for (t, want) in [
                (0.0, !enabled),
                (0.99, !enabled),
                (1.0, enabled),
                (3.99, enabled),
                (4.0, if looping { !enabled } else { enabled }),
                (5.0, enabled),
            ] {
                assert_eq!(
                    track.eval(t, !enabled),
                    want,
                    "{tag:?}, t={t}, loop={looping}"
                );
            }
        }
    }
    assert!(
        timeline(&[(b"C059", 30, 0)], false, true, 0)
            .tracks
            .is_empty()
    );
}

#[test]
fn initial_keys_and_explicit_non_autoplay_states_keep_their_own_semantics() {
    let single = timeline(&[(b"C019", 0, 0)], false, true, 0);
    assert!(!single.initial.visibility[&ID]);
    assert!(single.tracks.is_empty());
    let both = timeline(&[(b"C019", 0, 0), (b"C019", 30, 1)], false, true, 0);
    let track = both.tracks[&ID].visibility.as_ref().unwrap();
    assert!(!track.eval(0.0, both.initial.visibility[&ID]));
    assert!(track.eval(1.0, false));
    let skipped = timeline(&[(b"C019", 30, 0)], false, false, 0);
    assert!(skipped.initial.visibility.is_empty() && skipped.tracks.is_empty());
    let forced = timeline(&[(b"C019", 30, 0)], false, false, 1);
    assert!(!forced.initial.visibility[&ID]);
    assert_eq!(
        forced.tracks[&ID].visibility.as_ref().unwrap().keys,
        [(1.0, false)]
    );
    let c104_forced = timeline(&[(b"C104", 9, 0)], false, false, 1);
    assert_eq!(c104_forced.initial.visibility.get(&ID), Some(&false));
    let c104_loop = timeline(&[(b"C104", 9, 0)], true, false, 1);
    assert!(!c104_loop.initial.visibility.contains_key(&ID));
}
