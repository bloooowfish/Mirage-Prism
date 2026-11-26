use super::{DecalCandidate, DecalSelector};
use crate::renderer::vfx::NativeDecalCmd;
use crate::scene::ids::{ObjectId, SceneOwner};
use glam::Mat4;

fn candidate(
    index: usize,
    owner: u64,
    spawn_order: u64,
    distance_sq: f32,
    persistent: bool,
) -> DecalCandidate {
    DecalCandidate {
        cmd: NativeDecalCmd {
            dd_idx: index,
            frame: 0.,
            world_mat: Mat4::IDENTITY,
            color_sqrt: [1.; 4],
            dist_power: 0.,
        },
        owner: SceneOwner::Placed(ObjectId::new(owner).unwrap()),
        spawn_order,
        distance_sq,
        persistent,
    }
}

#[test]
fn stage4_budget_two_protects_persistent_then_nearest_and_preserves_original_order() {
    let candidates = [
        candidate(0, 7, 0, 2., false),
        candidate(1, 5, 8, 2., false),
        candidate(2, 5, 7, 2., false),
        candidate(3, 1, 4, 9., false),
        candidate(4, 1, 1, 99., true),
    ];
    let mut selector = DecalSelector::default();
    let mut selected = Vec::new();
    for _ in 0..2 {
        for &item in &candidates {
            selector.consider(2, item);
        }
        assert_eq!(selector.finish(&mut selected), 3);
        assert_eq!(
            selected.iter().map(|cmd| cmd.dd_idx).collect::<Vec<_>>(),
            [2, 4]
        );
    }
    for n in 0..=2 {
        for &item in &candidates[..n] {
            selector.consider(2, item);
        }
        assert_eq!(selector.finish(&mut selected), 0);
        assert_eq!(
            selected.iter().map(|cmd| cmd.dd_idx).collect::<Vec<_>>(),
            (0..n).collect::<Vec<_>>()
        );
    }
    for &item in &candidates {
        selector.consider(0, item);
    }
    assert_eq!(selector.finish(&mut selected), candidates.len());
    assert!(selected.is_empty());
}
