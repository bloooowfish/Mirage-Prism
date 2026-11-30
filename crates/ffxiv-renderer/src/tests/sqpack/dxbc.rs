use crate::assets::{GameAssets, shpk::ShpkPackage};
use crate::renderer::dxbc_ps_uses_discard;
use crate::tests::core_fixtures::game_dir;
use crate::tests::shader_disassembly::{assembly_uses_discard, disassemble};
use anyhow::Result;

#[test]
fn stage4_all_4647_retail_pixel_shaders_match_d3d_disassemble() -> Result<()> {
    let mut assets = GameAssets::open(game_dir())?;
    let packages = [
        ("bg", 3850),
        ("bgcolorchange", 12),
        ("bgglass", 1),
        ("water", 777),
        ("lightshaft", 1),
        ("bgdecal", 6),
    ];
    let mut checked = 0;
    for (name, expected) in packages {
        let path = format!("shader/sm5/shpk/{name}.shpk");
        let data = assets.read_bytes(&path)?;
        let package = ShpkPackage::parse(&path, &data)?;
        assert_eq!(package.pixel_shaders.len(), expected, "{path} (7.58)");
        for i in 0..expected {
            let bytecode = package.pixel_shaders.bytecode(i).unwrap();
            let reference = disassemble(bytecode)?;
            assert_eq!(
                dxbc_ps_uses_discard(bytecode),
                assembly_uses_discard(&reference),
                "{path} PS[{i}]"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 4647);
    Ok(())
}
