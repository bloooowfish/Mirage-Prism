pub mod assemble;
pub mod bounds;
pub mod ghost_mesh;
pub mod material_plan;
pub mod pose;
pub mod rig;
pub mod spec;
pub mod spline_eval;

#[expect(
    unused_imports,
    reason = "public core character bounds re-exports consumed in M1 Wave 2 and M4 picking"
)]
pub use bounds::{
    capsule_from_local_aabb, ray_aabb, ray_capsule_local, ray_capsule_world, ray_character_bounds,
    transform_local_aabb,
};
pub use spec::CharacterSpawnSpec;
#[expect(
    unused_imports,
    reason = "public core character DTO re-exports consumed in M1 Wave 2 and M2"
)]
pub use spec::{
    CharacterActorHandle, CharacterAnimSpec, CharacterAppearanceSpec, CharacterBounds,
    CharacterRayHit, DemihumanAppearanceSpec, EquipmentSlotSpec, HumanAppearanceSpec,
    HumanEquipmentSet, MonsterAppearanceSpec, WeaponModelSpec,
};
