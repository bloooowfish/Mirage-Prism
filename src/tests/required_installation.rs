use crate::assets::GameAssets;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) const COMMON_SPM_758_SHA256: &str =
    "aeeb81fb268e95b5262724f06fef5e537abca52b0d93ebac3ba25b161ca55a5f";

pub(super) fn open_game(game: &Path) -> Result<GameAssets> {
    ensure!(
        game.join("sqpack").is_dir(),
        "Missing SqPack directory in {}",
        game.display()
    );
    let mut assets = GameAssets::open(game)
        .with_context(|| format!("Opening installed game at {}", game.display()))?;
    let spm = assets.read_bytes("common/graphics/common_shader_param.spm")?;
    ensure!(
        format!("{:x}", Sha256::digest(&spm)) == COMMON_SPM_758_SHA256,
        "Retail 7.58 shader parameter fingerprint mismatch at {}",
        game.display()
    );
    Ok(assets)
}

pub(super) fn check_estate(db: &Path) -> Result<()> {
    ensure!(
        db.is_file(),
        "Missing read-only estate fixture {}",
        db.display()
    );
    let estate = crate::db::load_estate_full(db, 34_000_003)
        .with_context(|| format!("Reading estate 34000003 at {}", db.display()))?;
    ensure!(
        !estate.indoor_furniture.is_empty(),
        "Estate 34000003 has no indoor furniture at {}",
        db.display()
    );
    Ok(())
}

#[cfg(any(debug_assertions, feature = "debug-compare"))]
pub(super) fn check_client(game: &Path) -> Result<()> {
    use std::io::Read;
    let path = game.join("ffxiv_dx11.exe");
    let mut header = [0; 4096];
    std::fs::File::open(&path)
        .and_then(|mut f| f.read_exact(&mut header))
        .with_context(|| format!("Reading debug-compare fixture {}", path.display()))?;
    ensure!(
        crate::debug_compare::ffxiv_sync::parse_pe_text_section(&header).is_some(),
        "Invalid client executable header at {}",
        path.display()
    );
    Ok(())
}

#[test]
fn stage4_full_profile_opens_retail_assets_estate_and_graphics() -> Result<()> {
    let game = super::fixtures::game_dir();
    let db = super::fixtures::db_path();
    let mut assets = open_game(game)?;
    check_estate(db)?;
    #[cfg(any(debug_assertions, feature = "debug-compare"))]
    check_client(game)?;
    use crate::renderer::{RenderOptions, Renderer, camera::Camera};
    use crate::scene::{Scene, TableCustomOptions};
    let scene = Scene::build_table_only(&mut assets, Some(766), 0, &TableCustomOptions::default())?;
    ensure!(
        !scene.draw_items.is_empty(),
        "missing 7.58 catalog fixture 766"
    );
    let mut renderer = Renderer::new(None, 64, 64, &mut assets, &scene)
        .context("Creating D3D11 fixture device")?;
    let camera = Camera::look_at(glam::Vec3::new(0., 2., 3.), glam::Vec3::ZERO);
    renderer.render(&camera, RenderOptions::default())?;
    renderer
        .finish_gpu()
        .context("Waiting for the D3D11 fixture frame")?;
    println!("[fixtures] SqPack {game:?}, estate 34000003 in {db:?}, D3D11 frame complete");
    Ok(())
}
