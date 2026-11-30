/// Opaque ownership tag attached to scene geometry, lights, VFX, collision chunks, and mounts.
///
/// `OwnerTag::WORLD` (`0`) identifies static world/shell geometry. Higher-level applications map
/// their domain-specific owner IDs bijectively onto `OwnerTag`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OwnerTag(pub u64);

impl OwnerTag {
    pub const WORLD: Self = Self(0);
}
