pub mod assemble;
pub mod bounds;
pub mod ghost_mesh;
pub mod material_plan;
pub mod pose;
pub mod rig;
pub mod spec;
pub mod spline_eval;

pub use bounds::{
    capsule_from_local_aabb, ray_aabb, ray_capsule_local, ray_capsule_world, ray_character_bounds,
    transform_local_aabb,
};
pub use spec::CharacterSpawnSpec;
pub use spec::{
    CharacterActorHandle, CharacterAnimSpec, CharacterAppearanceSpec, CharacterBounds,
    CharacterRayHit, DemihumanAppearanceSpec, EquipmentSlotSpec, HumanAppearanceSpec,
    HumanEquipmentSet, MonsterAppearanceSpec, WeaponModelSpec,
};
