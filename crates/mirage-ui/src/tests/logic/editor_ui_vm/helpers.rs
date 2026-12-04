use super::*;

pub(in crate::tests::logic) static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub(in crate::tests::logic) struct TempRepoDir(pub(in crate::tests::logic) PathBuf);

impl TempRepoDir {
    pub(in crate::tests::logic) fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mirage_prism_ui_vm_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempRepoDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(in crate::tests::logic) fn setup_test_session(
    tag: &str,
) -> (TempRepoDir, PresetRepository, EditorSession) {
    let tmp = TempRepoDir::new(tag);
    let mut repo = PresetRepository::open(tmp.0.clone()).expect("open repo");
    let doc = repo
        .create_blank(
            "Studio Test".to_owned(),
            HouseSize::Large,
            HousingDistrict::LavenderBeds,
            1_700_000_000,
        )
        .expect("create blank");
    let session = EditorSession::new(doc);
    (tmp, repo, session)
}

pub(in crate::tests::logic) fn mock_furniture_entry(catalog_id: u16, name: &str) -> FurnitureEntry {
    FurnitureEntry {
        domain: ZoneScope::Interior,
        catalog_id,
        item_id: 10_000 + u32::from(catalog_id),
        model_key: catalog_id,
        category: PlacementCategory::Floor,
        sub_tags: 0,
        role_mask: CatalogRole::Structure.bit(),
        has_sgb_light: false,
        has_lightshaft: false,
        has_vfx: false,
        sgb_switch: Default::default(),
        special: SpecialBehavior::None,
        pile_limit_id: 0,
        dye_count: 1,
        destroy_on_removal: false,
        allow_storeroom: true,
        icon_id: 0,
        sort_key: catalog_id,
        name: name.to_owned(),
        description: String::new(),
        alias_name: "Test Alias".to_owned(),
        name_folded: name.to_lowercase(),
        alias_folded: "test alias".to_owned(),
        chosung: String::new(),
    }
}

pub(in crate::tests::logic) fn mock_placed(
    raw_id: u64,
    label: &str,
    y: f32,
    group_id: Option<GroupId>,
    hidden: bool,
    locked: bool,
) -> PlacedObject {
    PlacedObject {
        id: ObjectId::new(raw_id).expect("non-zero id"),
        catalog_id: raw_id as u16,
        item_id: 1000 + raw_id as u32,
        transform: Transform3D {
            pos: [0.0, y, 0.0],
            rotation_rad: 0.0,
        },
        group_id,
        hidden,
        locked,
        label: label.to_owned(),
        ..PlacedObject::default()
    }
}

pub(in crate::tests::logic) fn mock_group(raw_id: u64, name: &str) -> ObjectGroup {
    ObjectGroup {
        id: GroupId::new(raw_id).expect("non-zero gid"),
        name: name.to_owned(),
        parent_id: None,
        color_rgb: None,
        collapsed: false,
        hidden: false,
        locked: false,
    }
}

pub(in crate::tests::logic) fn mock_stain(
    id: u8,
    name: &str,
    alias: &str,
    applicable: bool,
) -> StainEntry {
    StainEntry {
        id,
        shade: 4,
        sub_order: id,
        item_id: 5000 + u32::from(id),
        srgb: [200, 40, 40],
        linear_rgb: [0.6, 0.02, 0.02],
        is_metallic: false,
        is_housing_applicable: applicable,
        name: name.to_owned(),
        alias_name: alias.to_owned(),
        name_folded: fold_text(name),
        alias_folded: fold_text(alias),
        chosung: String::new(),
    }
}

pub(in crate::tests::logic) fn check_clipped_shapes_for_overflow(
    shapes: &[egui::epaint::ClippedShape],
    container: Rect,
    tag: &str,
) {
    pub(in crate::tests::logic) fn visit(
        shape: &egui::epaint::Shape,
        clip: Rect,
        container: Rect,
        tag: &str,
    ) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, clip, container, tag);
                }
            }
            egui::epaint::Shape::Text(text) => {
                let text_right = text.pos.x + text.galley.size().x;
                let effective_right = clip.right().min(container.right());
                assert!(
                    text_right <= effective_right + 2.5,
                    "{tag}: text {:?} overflowed right edge ({text_right:.1} > {effective_right:.1}, clip={clip:?}, container={container:?})",
                    text.galley.text(),
                );
            }
            _ => {}
        }
    }
    for clipped in shapes {
        visit(&clipped.shape, clipped.clip_rect, container, tag);
    }
}

pub(in crate::tests::logic) fn collect_rendered_texts(
    shapes: &[egui::epaint::ClippedShape],
) -> Vec<(String, Rect, Rect)> {
    pub(in crate::tests::logic) fn visit(
        shape: &egui::epaint::Shape,
        clip: Rect,
        out: &mut Vec<(String, Rect, Rect)>,
    ) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, clip, out);
                }
            }
            egui::epaint::Shape::Text(text) => {
                let rect = Rect::from_min_size(text.pos, text.galley.size());
                out.push((text.galley.text().to_owned(), rect, clip));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, clipped.clip_rect, &mut out);
    }
    out
}

pub(in crate::tests::logic) const fn expect_ui_text(
    lang: UiLanguage,
    ko: &'static str,
    en: &'static str,
    ja: &'static str,
) -> &'static str {
    match lang {
        UiLanguage::Ko => ko,
        UiLanguage::En | UiLanguage::External(_) => en,
        UiLanguage::Ja => ja,
    }
}

pub(in crate::tests::logic) fn click_events_at(pos: Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

pub(in crate::tests::logic) fn mock_united_catalog() -> crate::catalog::HousingCatalog {
    use crate::catalog::HousingCatalog;
    use crate::catalog::types::{DistrictDefaultPreset, FixtureEntry, FixtureSlotKind};

    let mut cat = HousingCatalog::from_furniture_and_pile_limits(Vec::new(), Vec::new());
    cat.add_test_stain(StainEntry {
        id: 0,
        shade: 0,
        sub_order: 0,
        item_id: 0,
        srgb: [72, 78, 92],
        linear_rgb: [0.06, 0.07, 0.1],
        is_metallic: false,
        is_housing_applicable: true,
        name: "염색 안 함".to_owned(),
        alias_name: "No Color".to_owned(),
        name_folded: fold_text("염색 안 함"),
        alias_folded: fold_text("No Color"),
        chosung: String::new(),
    });
    cat.add_test_stain(StainEntry {
        id: 1,
        shade: 2,
        sub_order: 1,
        item_id: 5729,
        srgb: [235, 235, 235],
        linear_rgb: [0.83, 0.83, 0.83],
        is_metallic: false,
        is_housing_applicable: true,
        name: "순백색".to_owned(),
        alias_name: "Pure White".to_owned(),
        name_folded: fold_text("순백색"),
        alias_folded: fold_text("Pure White"),
        chosung: String::new(),
    });
    cat.presets.push(DistrictDefaultPreset {
        preset_id: 262_150,
        place_name_id: 23,
        housing_size: 2,
        exterior_items: [30_201, 30_202, 30_203, 30_204],
        interior_items: [0; 10],
        exterior_fixtures: [201, 202, 203, 204],
        interior_fixtures: [0; 10],
    });
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Exterior,
        kind: FixtureSlotKind::UnitedExterior,
        fixture_id: 0x50001,
        item_id: 30_001,
        plot_size: Some(2),
        united_part_ids: Some([101, 102, 103, 104, 105, 106, 107, 108]),
        dye_count: 1,
        icon_id: 0,
        name: "카페 외벽 (대형)".to_owned(),
        alias_name: "Cafe Exterior Wall (Large)".to_owned(),
        name_folded: fold_text("카페 외벽 (대형)"),
        alias_folded: fold_text("Cafe Exterior Wall (Large)"),
        chosung: String::new(),
    });
    for (kind, id, item_id, ko, en) in [
        (
            FixtureSlotKind::Roof,
            201,
            30_201,
            "라벤더 기본 지붕",
            "Glade Roof",
        ),
        (
            FixtureSlotKind::ExteriorWall,
            202,
            30_202,
            "라벤더 기본 외벽",
            "Glade Walls",
        ),
        (
            FixtureSlotKind::ExteriorWindow,
            203,
            30_203,
            "라벤더 기본 창문",
            "Glade Window",
        ),
        (
            FixtureSlotKind::ExteriorDoor,
            204,
            30_204,
            "라벤더 기본 출입문",
            "Glade Door",
        ),
    ] {
        cat.fixtures.push(FixtureEntry {
            domain: ZoneScope::Exterior,
            kind,
            fixture_id: id,
            item_id,
            plot_size: Some(2),
            united_part_ids: None,
            dye_count: 1,
            icon_id: 0,
            name: ko.to_owned(),
            alias_name: en.to_owned(),
            name_folded: fold_text(ko),
            alias_folded: fold_text(en),
            chosung: String::new(),
        });
    }
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Interior,
        kind: FixtureSlotKind::InteriorWindow,
        fixture_id: 301,
        item_id: 30_301,
        plot_size: None,
        united_part_ids: None,
        dye_count: 1,
        icon_id: 0,
        name: "라벤더 실내 창문".to_owned(),
        alias_name: "Glade Interior Window".to_owned(),
        name_folded: fold_text("라벤더 실내 창문"),
        alias_folded: fold_text("Glade Interior Window"),
        chosung: String::new(),
    });
    cat.fixtures.push(FixtureEntry {
        domain: ZoneScope::Exterior,
        kind: FixtureSlotKind::Roof,
        fixture_id: 10,
        item_id: 30_010,
        plot_size: Some(2),
        united_part_ids: None,
        dye_count: 1,
        icon_id: 0,
        name: "단독 지붕".to_owned(),
        alias_name: "Standalone Roof".to_owned(),
        name_folded: fold_text("단독 지붕"),
        alias_folded: fold_text("Standalone Roof"),
        chosung: String::new(),
    });
    cat
}

pub(in crate::tests::logic) struct FixturesHarness<'a> {
    pub(in crate::tests::logic) ctx: egui::Context,
    pub(in crate::tests::logic) screen: Rect,
    pub(in crate::tests::logic) repo: &'a PresetRepository,
    pub(in crate::tests::logic) catalog: &'a crate::catalog::HousingCatalog,
    pub(in crate::tests::logic) catalog_state: CatalogLoadState,
    pub(in crate::tests::logic) atlas: IconAtlasCache,
}

impl<'a> FixturesHarness<'a> {
    pub(in crate::tests::logic) fn new(
        repo: &'a PresetRepository,
        catalog: &'a crate::catalog::HousingCatalog,
    ) -> Self {
        let ctx = egui::Context::default();
        ctx.set_fonts(build_ui_font_definitions());
        Self {
            ctx,
            screen: Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0)),
            repo,
            catalog,
            catalog_state: CatalogLoadState::Idle,
            atlas: IconAtlasCache::new(),
        }
    }

    pub(in crate::tests::logic) fn run(
        &mut self,
        session: &EditorSession,
        events: Vec<egui::Event>,
        ui_state: &mut EditorUiState,
    ) -> (Vec<egui::epaint::ClippedShape>, Vec<EditorUiCommand>) {
        let mut cmds = Vec::new();
        let out = self.ctx.run(
            RawInput {
                screen_rect: Some(self.screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                apply_font_size_to_context(egui_ctx, 14.0);
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    let mut data = EditorUiContext {
                        session,
                        repo: self.repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: Some(self.catalog),
                        catalog_state: &self.catalog_state,
                        icon_atlas: &mut self.atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: 1,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Move,
                        coord_space: CoordSpace::World,
                        snap: SnapSettings::default(),
                        active_ghost: None,
                        show_light_helpers: false,
                        show_snap_grid: false,
                        validation: None,
                        show_validation_highlights: true,
                        auto_attach_wall_mounted: true,
                        dpi_scale: 1.0,
                        status_toast: None,
                        gizmo_overlay: None,
                    };
                    crate::ui::editor::fixtures_drawer::draw_fixtures_contents(
                        ui, ui_state, &mut data, &mut cmds,
                    );
                });
            },
        );
        (out.shapes, cmds)
    }
}

pub(in crate::tests::logic) fn right_click_events_at(pos: Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

pub(in crate::tests::logic) fn collect_row_square_rects(
    shapes: &[egui::epaint::ClippedShape],
    row_center_y: f32,
    min_side: f32,
    max_side: f32,
) -> Vec<Rect> {
    pub(in crate::tests::logic) fn visit(
        shape: &egui::epaint::Shape,
        row_center_y: f32,
        min_side: f32,
        max_side: f32,
        out: &mut Vec<Rect>,
    ) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, row_center_y, min_side, max_side, out);
                }
            }
            egui::epaint::Shape::Rect(rect_shape) => {
                let r = rect_shape.rect;
                if (r.center().y - row_center_y).abs() <= max_side * 0.5
                    && r.width() >= min_side
                    && r.width() <= max_side
                    && (r.width() - r.height()).abs() <= 1.5
                {
                    out.push(r);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in shapes {
        visit(&clipped.shape, row_center_y, min_side, max_side, &mut out);
    }
    out
}

pub(in crate::tests::logic) struct WorkspaceTestFrame<'a> {
    pub(in crate::tests::logic) screen: Rect,
    pub(in crate::tests::logic) events: Vec<egui::Event>,
    pub(in crate::tests::logic) frame_index: u64,
    pub(in crate::tests::logic) mode: WorkspaceMode,
    pub(in crate::tests::logic) tool: EditTool,
    pub(in crate::tests::logic) coord_space: CoordSpace,
    pub(in crate::tests::logic) status_toast: Option<crate::ui::editor::StatusToast<'a>>,
    pub(in crate::tests::logic) session: &'a EditorSession,
    pub(in crate::tests::logic) repo: &'a PresetRepository,
    pub(in crate::tests::logic) catalog_state: &'a CatalogLoadState,
}

pub(in crate::tests::logic) fn run_workspace_test_frame(
    egui_ctx: &egui::Context,
    frame: WorkspaceTestFrame<'_>,
    atlas: &mut IconAtlasCache,
    ui_state: &mut EditorUiState,
) -> (Vec<egui::epaint::ClippedShape>, Vec<EditorUiCommand>) {
    let mut cmds = Vec::new();
    let out = egui_ctx.run(
        RawInput {
            screen_rect: Some(frame.screen),
            events: frame.events,
            ..Default::default()
        },
        |ctx| {
            let mut data = EditorUiContext {
                session: frame.session,
                repo: frame.repo,
                designs: &[],
                placement_hint: None,
                catalog: None,
                catalog_state: frame.catalog_state,
                icon_atlas: atlas,
                icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                frame_index: frame.frame_index,
                mode: frame.mode,
                tool: frame.tool,
                coord_space: frame.coord_space,
                snap: SnapSettings::default(),
                active_ghost: None,
                show_light_helpers: false,
                show_snap_grid: false,
                validation: None,
                show_validation_highlights: true,
                auto_attach_wall_mounted: true,
                dpi_scale: 1.0,
                status_toast: frame.status_toast,
                gizmo_overlay: None,
            };
            cmds = draw_editor_workspace(ctx, ui_state, &mut data, |_| {}, None).commands;
        },
    );
    (out.shapes, cmds)
}

pub(in crate::tests::logic) struct HudStepResult {
    pub(in crate::tests::logic) rects: FloatingHudRects,
    pub(in crate::tests::logic) shapes: Vec<egui::epaint::ClippedShape>,
    pub(in crate::tests::logic) texts: Vec<(String, Rect, Rect)>,
    pub(in crate::tests::logic) cmds: Vec<EditorUiCommand>,
}

pub(in crate::tests::logic) struct HudCatalogHarness<'a> {
    pub(in crate::tests::logic) ctx: egui::Context,
    pub(in crate::tests::logic) screen: Rect,
    pub(in crate::tests::logic) repo: &'a PresetRepository,
    pub(in crate::tests::logic) catalog: &'a crate::catalog::HousingCatalog,
    pub(in crate::tests::logic) catalog_state: CatalogLoadState,
    pub(in crate::tests::logic) atlas: IconAtlasCache,
    frame_index: u64,
}

impl<'a> HudCatalogHarness<'a> {
    pub(in crate::tests::logic) fn new(
        repo: &'a PresetRepository,
        catalog: &'a crate::catalog::HousingCatalog,
    ) -> Self {
        let ctx = egui::Context::default();
        ctx.set_fonts(build_ui_font_definitions());
        Self {
            ctx,
            screen: Rect::from_min_size(Pos2::ZERO, Vec2::new(1100.0, 800.0)),
            repo,
            catalog,
            catalog_state: CatalogLoadState::Idle,
            atlas: IconAtlasCache::new(),
            frame_index: 1,
        }
    }

    pub(in crate::tests::logic) fn step(
        &mut self,
        session: &EditorSession,
        ui_state: &mut EditorUiState,
        events: Vec<egui::Event>,
    ) -> HudStepResult {
        self.frame_index += 1;
        let frame_index = self.frame_index;
        let mut cmds = Vec::new();
        let mut rects = FloatingHudRects::default();
        let out = self.ctx.run(
            RawInput {
                screen_rect: Some(self.screen),
                events,
                ..Default::default()
            },
            |egui_ctx| {
                crate::ui::apply_editor_visuals(egui_ctx);
                apply_font_size_to_context(egui_ctx, ui_state.prefs.font_size_px);
                let mut data = EditorUiContext {
                    session,
                    repo: self.repo,
                    designs: &[],
                    placement_hint: None,
                    catalog: Some(self.catalog),
                    catalog_state: &self.catalog_state,
                    icon_atlas: &mut self.atlas,
                    icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                    frame_index,
                    mode: WorkspaceMode::Edit,
                    tool: EditTool::Move,
                    coord_space: CoordSpace::World,
                    snap: SnapSettings::default(),
                    active_ghost: None,
                    show_light_helpers: false,
                    show_snap_grid: false,
                    validation: None,
                    show_validation_highlights: true,
                    auto_attach_wall_mounted: true,
                    dpi_scale: 1.0,
                    status_toast: None,
                    gizmo_overlay: None,
                };
                rects = draw_floating_hud_measured(
                    egui_ctx,
                    ui_state,
                    &mut data,
                    &mut cmds,
                    |_| {},
                    None,
                );
            },
        );
        let texts = collect_rendered_texts(&out.shapes);
        HudStepResult {
            rects,
            shapes: out.shapes,
            texts,
            cmds,
        }
    }
}

pub(in crate::tests::logic) fn collect_swatch_centers(
    shapes: &[egui::epaint::ClippedShape],
) -> Vec<Pos2> {
    fn visit(shape: &egui::epaint::Shape, out: &mut Vec<Pos2>) {
        match shape {
            egui::epaint::Shape::Vec(list) => {
                for s in list {
                    visit(s, out);
                }
            }
            egui::epaint::Shape::Rect(r)
                if r.rect.width() >= 14.0
                    && r.rect.width() <= 28.0
                    && (r.rect.width() - r.rect.height()).abs() < 1.5
                    && r.fill.r() == r.fill.g()
                    && r.fill.g() == r.fill.b()
                    && r.fill.r() >= 120 =>
            {
                out.push(r.rect.center());
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        visit(&s.shape, &mut out);
    }
    out
}
