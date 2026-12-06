use crate::renderer::cb_ring::{CB_WINDOW_BYTES, CbRingStaging, CbWindow};

#[test]
fn cb_ring_staging_packs_blocks_into_zero_padded_windows() {
    let mut staging = CbRingStaging::new(4);
    let a = staging.push(&[1u8; 64]).expect("first block");
    let b = staging.push(&[2u8; 128]).expect("second block");
    assert_eq!(
        a,
        CbWindow {
            first: 0,
            count: 16
        }
    );
    assert_eq!(
        b,
        CbWindow {
            first: 16,
            count: 16
        }
    );
    let bytes = staging.bytes();
    assert_eq!(bytes.len(), 2 * CB_WINDOW_BYTES);
    assert!(bytes[..64].iter().all(|&v| v == 1));
    assert!(bytes[64..CB_WINDOW_BYTES].iter().all(|&v| v == 0));
    assert!(
        bytes[CB_WINDOW_BYTES..CB_WINDOW_BYTES + 128]
            .iter()
            .all(|&v| v == 2)
    );
    assert!(bytes[CB_WINDOW_BYTES + 128..].iter().all(|&v| v == 0));
    assert_eq!(staging.remaining_windows(), 2);
}

#[test]
fn cb_ring_staging_spans_large_blocks_and_refuses_overflow() {
    let mut staging = CbRingStaging::new(3);
    let big = staging.push(&[7u8; 400]).expect("two-window block");
    assert_eq!(
        big,
        CbWindow {
            first: 0,
            count: 32
        }
    );
    assert_eq!(staging.remaining_windows(), 1);
    assert!(
        staging.push(&[0u8; 300]).is_none(),
        "needs two windows, one left"
    );
    assert!(staging.push(&[]).is_none());
    assert_eq!(
        staging.push(&[9u8; 16]),
        Some(CbWindow {
            first: 32,
            count: 16
        })
    );
    assert!(staging.push(&[9u8; 16]).is_none());
    staging.clear();
    assert!(staging.is_empty());
    assert_eq!(staging.remaining_windows(), 3);
}
