use super::*;
use crate::housing_scene::ids::{ExteriorSurroundings, WardPlotMeta};
use mirage_housing::editor::document::ExteriorSection;
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Drawer {
    Scene,
    Fixtures,
}

struct Frame {
    shapes: Vec<egui::epaint::ClippedShape>,
    texts: Vec<(String, Rect, Rect)>,
    commands: Vec<EditorUiCommand>,
    bounds: Rect,
    card: Rect,
}

impl Frame {
    fn glyphs(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect, Rect)> {
        fn collect(shape: &egui::Shape, clip: Rect, texts: &mut Vec<(String, Rect, Rect)>) {
            match shape {
                egui::Shape::Text(text) if !text.galley.elided => texts.push((
                    text.galley.text().to_owned(),
                    text.visual_bounding_rect(),
                    clip,
                )),
                egui::Shape::Vec(items) => {
                    for item in items {
                        collect(item, clip, texts);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for clipped in shapes {
            collect(&clipped.shape, clipped.clip_rect, &mut texts);
        }
        texts
    }

    fn label(&self, label: &str) -> Option<Rect> {
        self.texts.iter().find_map(|(text, rect, clip)| {
            let visible = self.bounds.intersect(*clip).expand(0.75);
            (text == label && visible.contains_rect(*rect)).then_some(*rect)
        })
    }

    fn require(&self, label: &str, case: &str) -> Rect {
        self.label(label).unwrap_or_else(|| {
            panic!(
                "{case}: label {label:?} missing or clipped: {:?}",
                self.texts
                    .iter()
                    .filter(|(text, _, _)| text == label)
                    .collect::<Vec<_>>()
            )
        })
    }

    fn has_selected_button(&self, label: Rect) -> bool {
        fn contains(shape: &egui::Shape, center: Pos2, clip: Rect) -> bool {
            match shape {
                egui::Shape::Vec(items) => items.iter().any(|item| contains(item, center, clip)),
                egui::Shape::Rect(rect) => {
                    rect.rect.contains(center)
                        && clip.contains_rect(rect.rect)
                        && rect.fill == crate::ui::editor::theme::GLASS_ACCENT_TINT
                }
                _ => false,
            }
        }
        self.shapes.iter().any(|shape| {
            shape.clip_rect.contains(label.center())
                && contains(
                    &shape.shape,
                    label.center(),
                    shape.clip_rect.intersect(self.card).expand(0.75),
                )
        })
    }
}

struct MatrixDrawer<'a> {
    ctx: egui::Context,
    screen: Rect,
    drawer: Drawer,
    repo: &'a PresetRepository,
    catalog: CatalogLoadState,
    ui: EditorUiState,
    atlas: IconAtlasCache,
    frame_no: u64,
}

impl<'a> MatrixDrawer<'a> {
    fn new(
        repo: &'a PresetRepository,
        drawer: Drawer,
        lang: UiLanguage,
        px: f32,
        width: f32,
        fonts: &egui::FontDefinitions,
    ) -> Self {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts.clone());
        ctx.style_mut(|s| s.animation_time = 0.);
        let mut ui = EditorUiState::new();
        ui.prefs.ui_lang = lang;
        ui.set_font_size_px(px);
        Self {
            ctx,
            screen: Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.)),
            drawer,
            repo,
            catalog: CatalogLoadState::Idle,
            ui,
            atlas: Default::default(),
            frame_no: 0,
        }
    }

    fn draw(&mut self, session: &EditorSession, events: Vec<egui::Event>) -> Frame {
        self.frame_no += 1;
        let mut commands = Vec::new();
        let mut card = Rect::NOTHING;
        let output = self.ctx.run(
            RawInput {
                screen_rect: Some(self.screen),
                events,
                ..Default::default()
            },
            |ctx| {
                crate::ui::ensure_editor_visuals(ctx);
                apply_font_size_to_context(ctx, self.ui.prefs.font_size_px);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut data = EditorUiContext {
                        session,
                        repo: self.repo,
                        designs: &[],
                        placement_hint: None,
                        catalog: match &self.catalog {
                            CatalogLoadState::Ready(cat) => Some(cat.as_ref()),
                            _ => None,
                        },
                        catalog_state: &self.catalog,
                        icon_atlas: &mut self.atlas,
                        icon_atlas_texture_id: TextureId::User(ICON_ATLAS_USER_ID),
                        frame_index: self.frame_no,
                        mode: WorkspaceMode::Edit,
                        tool: EditTool::Select,
                        coord_space: CoordSpace::World,
                        snap: Default::default(),
                        active_ghost: None,
                        show_light_helpers: false,
                        show_snap_grid: false,
                        validation: None,
                        show_validation_highlights: false,
                        auto_attach_wall_mounted: false,
                        dpi_scale: 1.,
                        status_toast: None,
                        gizmo_overlay: None,
                    };
                    // A real scroll viewport leaves room below the card for popup menus on this screen.
                    card =
                        Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 285.));
                    let mut panel = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(card)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    apply_panel_compact_style(panel.style_mut(), self.ui.prefs.font_size_px);
                    panel.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    panel.set_max_height(card.height());
                    panel.set_max_width(card.width());
                    panel.set_clip_rect(card.intersect(ui.clip_rect()));
                    match self.drawer {
                        Drawer::Scene => {
                            draw_outliner_drawer_measured(
                                &mut panel,
                                &mut self.ui,
                                &mut data,
                                &mut commands,
                            );
                        }
                        Drawer::Fixtures => {
                            draw_fixtures_drawer(&mut panel, &mut self.ui, &mut data, &mut commands)
                        }
                    }
                });
            },
        );
        Frame {
            texts: Frame::glyphs(&output.shapes),
            shapes: output.shapes,
            commands,
            bounds: card,
            card,
        }
    }

    fn idle(&mut self, session: &EditorSession) -> Frame {
        let frame = self.draw(session, vec![]);
        assert!(
            frame.commands.is_empty(),
            "idle frame emitted {:?}",
            frame.commands
        );
        frame
    }

    fn scroll(&mut self, session: &EditorSession, dy: f32) -> Frame {
        let over = Pos2::new(100., 170.);
        let events = vec![
            egui::Event::PointerMoved(over),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0., dy),
                modifiers: Default::default(),
            },
        ];
        let frame = self.draw(session, events);
        assert!(
            frame.commands.is_empty(),
            "scrolling emitted {:?}",
            frame.commands
        );
        self.idle(session)
    }

    fn reach(&mut self, session: &EditorSession, name: &str, direction: f32, case: &str) -> Rect {
        let mut frame = self.idle(session);
        for _ in 0..20 {
            if let Some(rect) = frame.label(name) {
                return rect;
            }
            let step = frame
                .texts
                .iter()
                .find(|(text, _, _)| text == name)
                .map(|(_, rect, _)| (frame.card.center().y - rect.center().y).clamp(-90., 90.))
                .unwrap_or(direction * 65.);
            frame = self.scroll(session, step);
        }
        frame.require(name, case)
    }
}

fn exterior_session(session: &mut EditorSession) {
    session.document.shell.size = HouseSize::Large;
    session.document.exterior = Some(ExteriorSection {
        surroundings: ExteriorSurroundings::Ward {
            district: HousingDistrict::Mist,
            plot_number: 1,
        },
        ..Default::default()
    });
    session.switch_active_scope(ZoneScope::Exterior).unwrap();
}

#[test]
fn stage4_outliner_zone_pill_has_two_visible_states_and_dispatches_one_scope_change() {
    let (_tmp, repo, mut session) = setup_test_session("stage4_zone");
    exterior_session(&mut session);
    let fonts = build_ui_font_definitions();
    for lang in UiLanguage::ALL {
        for font in [14., 20.] {
            for width in [400., 700., 1100.] {
                let case = format!("{lang:?} {font}pt {width}pt outliner");
                let mut harness =
                    MatrixDrawer::new(&repo, Drawer::Scene, lang, font, width, &fonts);
                let inside = expect_ui_text(lang, "실내", "Indoor", "室内");
                let outside = expect_ui_text(lang, "실외", "Outdoor", "庭");
                for (selected, other, next) in [
                    (outside, inside, ZoneScope::Interior),
                    (inside, outside, ZoneScope::Exterior),
                ] {
                    harness.idle(&session);
                    harness.idle(&session);
                    let frame = harness.idle(&session);
                    let active = frame.require(selected, &case);
                    let target = frame.require(other, &case);
                    assert!(
                        frame.has_selected_button(active),
                        "{case}: {selected} lacks selected background"
                    );
                    assert!(
                        !frame.has_selected_button(target),
                        "{case}: both zones appear selected"
                    );
                    assert!(
                        harness
                            .draw(&session, click_events_at(active.center()))
                            .commands
                            .is_empty()
                    );
                    assert_eq!(
                        harness
                            .draw(&session, click_events_at(target.center()))
                            .commands,
                        vec![EditorUiCommand::Workspace(WorkspaceCmd::SetActiveScope(
                            next
                        ))],
                        "{case}"
                    );
                    session.switch_active_scope(next).unwrap();
                }
            }
        }
    }
}

const fn expect_ui_text(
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

fn plot_label(lang: UiLanguage, number: u8, cached: bool) -> String {
    let text = match lang {
        UiLanguage::Ko => format!("{number}번지"),
        UiLanguage::En | UiLanguage::External(_) => format!("Plot #{number}"),
        UiLanguage::Ja => format!("{number}番地"),
    };
    if cached { format!("{text} (L)") } else { text }
}

fn check_exterior_case(
    h: &mut MatrixDrawer<'_>,
    session: &EditorSession,
    cached: bool,
    has_catalog: bool,
    case: &str,
) {
    let lang = h.ui.prefs.ui_lang;
    let heading = expect_ui_text(
        lang,
        "부지 · 입구 · 주변 환경",
        "Plot, Entrance & Surroundings",
        "土地・入り口・周辺環境",
    );
    let roof = expect_ui_text(lang, "지붕", "Roof", "屋根");
    let fence = expect_ui_text(lang, "담장", "Fence", "塀");
    let united = expect_ui_text(
        lang,
        "일체형 외장재 선택 적용...",
        "Apply united exterior set...",
        "一体型外装を選択適用...",
    );
    let first_plot = plot_label(lang, 1, cached);
    let second_plot = plot_label(lang, 2, cached);
    h.idle(session);
    h.idle(session);
    let top = h.idle(session);
    let initial_y = top.require(heading, case).center().y;
    let needs_scroll = top.label(fence).is_none() || top.label(roof).is_none();
    let entrance = session
        .document
        .exterior
        .as_ref()
        .unwrap()
        .entrance
        .clamp_for_size(session.document.shell.size);
    let entrance_lbl = crate::ui::editor::exterior_entrance_label(lang, entrance);
    let read_only = h.reach(session, entrance_lbl, -1., case);
    assert!(
        h.draw(session, click_events_at(read_only.center()))
            .commands
            .is_empty()
    );
    assert!(
        !h.ctx.memory(|m| m.any_popup_open()),
        "{case}: Ward entrance opened a picker"
    );
    let plot = h.reach(session, &first_plot, -1., case);
    assert!(
        h.draw(session, click_events_at(plot.center()))
            .commands
            .is_empty()
    );
    let mut popup = h.idle(session);
    popup.bounds = h.screen;
    let option = popup.require(&second_plot, case);
    let selected = h.draw(session, click_events_at(option.center()));
    assert_eq!(
        selected.commands,
        vec![EditorUiCommand::Appearance(
            AppearanceCmd::SetExteriorSurroundings(ExteriorSurroundings::Ward {
                district: HousingDistrict::Mist,
                plot_number: 2
            })
        )],
        "{case}: plot choice"
    );
    let picker = h.reach(session, united, -1., case);
    assert!(
        h.draw(session, click_events_at(picker.center()))
            .commands
            .is_empty()
    );
    let mut menu = h.idle(session);
    menu.bounds = h.screen;
    if has_catalog {
        let option = menu.require("카페 외벽 (대형)", case);
        let frame = h.draw(session, click_events_at(option.center()));
        let [EditorUiCommand::Appearance(AppearanceCmd::SetExteriorFixtures { fixtures })] =
            frame.commands.as_slice()
        else {
            panic!("{case}: fixture selection emitted {:?}", frame.commands);
        };
        let mut expected = session.document.exterior.as_ref().unwrap().fixtures.clone();
        expected.apply_united_parts([101, 102, 103, 104, 105, 106, 107, 108]);
        assert_eq!(**fixtures, expected);
    } else {
        menu.require(
            expect_ui_text(
                lang,
                "카탈로그 로딩 중...",
                "Loading catalog...",
                "カタログ読込中...",
            ),
            case,
        );
        assert!(
            h.draw(
                session,
                click_events_at(Pos2::new(h.screen.right() - 8., 750.))
            )
            .commands
            .is_empty()
        );
    }
    h.reach(session, heading, 1., case);
    let mut required = vec![
        expect_ui_text(lang, "크기", "Size", "サイズ"),
        expect_ui_text(lang, "입구 위치", "Entrance", "入り口位置"),
        expect_ui_text(lang, "구역", "District", "エリア"),
        expect_ui_text(lang, "번지", "Plot", "番地"),
        expect_ui_text(lang, "기본 요소", "Basic Fixtures", "基本パーツ"),
        expect_ui_text(lang, "추가 요소", "Optional Fixtures", "追加パーツ"),
        roof,
        expect_ui_text(lang, "외벽", "Exterior Wall", "外壁"),
        expect_ui_text(lang, "창문", "Window", "窓"),
        expect_ui_text(lang, "문", "Door", "扉"),
        expect_ui_text(lang, "지붕 장식", "Roof Decoration", "屋根装飾"),
        expect_ui_text(lang, "외벽 장식", "Wall Decor", "外壁装飾"),
        expect_ui_text(lang, "간판", "Placard", "看板"),
        fence,
    ];
    let mut frame = h.idle(session);
    for _ in 0..24 {
        required.retain(|label| frame.label(label).is_none());
        if required.is_empty() {
            break;
        }
        frame = h.scroll(session, -65.);
    }
    assert!(
        required.is_empty(),
        "{case}: required labels never fully visible after scrolling: {required:?}"
    );
    let bottom = h.scroll(session, -350.);
    let new_y = bottom
        .texts
        .iter()
        .find(|(label, _, _)| label == heading)
        .map(|(_, rect, _)| rect.center().y);
    if needs_scroll {
        assert!(
            new_y.is_none_or(|y| y < initial_y - 10.),
            "{case}: scroll did not move the content"
        );
    }
    h.reach(session, heading, 1., case);
}

#[test]
fn stage4_exterior_drawer_reaches_controls_and_dispatches_choices_with_or_without_data() {
    let (_tmp, repo, mut session) = setup_test_session("stage4_exterior");
    exterior_session(&mut session);
    let catalog = Arc::new(mock_united_catalog());
    let fonts = build_ui_font_definitions();
    for lang in UiLanguage::ALL {
        for font in [14., 20.] {
            for width in [400., 700., 1100.] {
                for has_catalog in [false, true] {
                    for cached in [false, true] {
                        let case = format!(
                            "{lang:?} {font}pt {width}pt catalog={has_catalog} ward={cached}"
                        );
                        let mut h =
                            MatrixDrawer::new(&repo, Drawer::Fixtures, lang, font, width, &fonts);
                        if has_catalog {
                            h.catalog = CatalogLoadState::Ready(Arc::clone(&catalog));
                        }
                        if cached {
                            h.ui.ward_plots_cache.insert(
                                HousingDistrict::Mist,
                                [1, 2]
                                    .map(|plot_number| WardPlotMeta {
                                        plot_number,
                                        size: HouseSize::Large,
                                    })
                                    .to_vec(),
                            );
                        }
                        check_exterior_case(&mut h, &session, cached, has_catalog, &case);
                    }
                }
            }
        }
    }
}

#[test]
fn stage4_single_room_outdoor_control_stays_visible_and_cannot_switch_scope() {
    let (_tmp, repo, mut session) = setup_test_session("stage4_room_zone");
    let fonts = build_ui_font_definitions();
    for size in [HouseSize::Apartment, HouseSize::FcRoom] {
        session.document.shell.size = size;
        let mut h = MatrixDrawer::new(&repo, Drawer::Scene, UiLanguage::En, 20., 400., &fonts);
        h.idle(&session);
        h.idle(&session);
        let frame = h.idle(&session);
        let inactive = frame.require("Outdoor", "single-room outliner");
        assert!(frame.has_selected_button(frame.require("Indoor", "single-room outliner")));
        assert!(
            h.draw(&session, click_events_at(inactive.center()))
                .commands
                .is_empty(),
            "{size:?} cannot switch outdoors"
        );
        assert_eq!(session.active_scope(), ZoneScope::Interior);
    }
}
