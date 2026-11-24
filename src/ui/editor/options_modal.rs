use egui::{Align2, RichText, Vec2};

use crate::renderer::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG};
use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
use crate::ui::panels::SyncUiLocks;
use crate::ui::{UiActions, WindowCommand};

use super::{
    EditorUiCommand, EditorUiContext, EditorUiState, GLASS_ACCENT, GLASS_DANGER, GLASS_MUTED,
    GLASS_TEXT, OptionsTab, draw_font_size_controls, draw_ui_scale_controls, modal_frame,
};

const RESOLUTION_PRESETS: [(u32, u32, &str); 6] = [
    (1280, 720, "1280×720"),
    (1600, 900, "1600×900"),
    (1920, 1080, "1920×1080"),
    (2560, 1440, "2560×1440"),
    (3440, 1440, "3440×1440"),
    (3840, 2160, "3840×2160"),
];

const ASPECT_PRESETS: [(&str, f32); 3] = [
    ("16:9", 16.0 / 9.0),
    ("21:9", 3440.0 / 1440.0),
    ("16:10", 16.0 / 10.0),
];

const FPS_PRESETS: [(u32, &str); 5] = [
    (30, "30"),
    (60, "60"),
    (120, "120"),
    (144, "144"),
    (0, "무제한"),
];

const DEBUG_VIEW_LABELS: [(u32, &str); 9] = [
    (1, "기본 렌더링"),
    (2, "알베도(색상)"),
    (3, "노멀"),
    (4, "반사/거칠기"),
    (5, "조명"),
    (6, "깊이"),
    (7, "와이어프레임"),
    (8, "주변광 차폐"),
    (9, "그림자 마스크"),
];

const KEYBIND_SUMMARY: [(&str, &str); 9] = [
    ("WASD / QE / Space / C", "카메라 이동 · 상하 비행"),
    ("Shift (유지)", "카메라 3× 가속 (스프린트)"),
    ("우클릭 드래그", "시점 회전 (Alt+좌클릭 궤도 · 중클릭 패닝)"),
    ("1 / 2 / 3", "선택 / 이동 / 회전 도구"),
    ("R / Shift+R", "선택 가구 · 고스트 회전"),
    ("Tab", "HUD 숨기기 / 복귀"),
    ("F11 / Alt+Enter", "보더리스 전체화면 전환"),
    ("F12", "PNG 스크린샷 캡처"),
    ("Esc", "메뉴 · 선택 취소 / 종료 확인"),
];

#[derive(Clone, Copy, Debug)]
pub struct OptionsDisplayInfo {
    pub width: u32,
    pub height: u32,
    pub is_borderless: bool,
}

pub struct OptionsModalArgs<'a> {
    pub display: OptionsDisplayInfo,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub limit_inactive_fps: &'a mut bool,
    pub locks: SyncUiLocks,
    pub actions: &'a mut UiActions,
}

pub fn draw_options_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
) {
    if !state.options_modal_open {
        return;
    }

    egui::Window::new("설정")
        .id(egui::Id::new("mp_modal_options"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(540.0)
        .collapsible(false)
        .resizable(false)
        .frame(modal_frame())
        .show(ctx, |ui| {
            ui.set_min_width(520.0);
            ui.set_max_width(560.0);
            draw_options_tab_bar(ui, &mut state.options_tab);
            ui.separator();

            egui::ScrollArea::vertical()
                .id_salt("mp_options_body_scroll")
                .max_height(400.0)
                .auto_shrink([false, true])
                .show(ui, |ui| match state.options_tab {
                    OptionsTab::Display => draw_display_tab(ui, args),
                    OptionsTab::Graphics => draw_graphics_tab(ui, args),
                    OptionsTab::Interface => draw_interface_tab(ui, state, data, args),
                    OptionsTab::CameraControls => draw_camera_controls_tab(ui, args),
                });

            ui.add_space(6.0);
            ui.separator();
            draw_options_footer(ui, state, args.actions);
        });
}

fn draw_options_tab_bar(ui: &mut egui::Ui, active: &mut OptionsTab) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for tab in OptionsTab::ALL {
            let selected = *active == tab;
            let txt = if selected {
                RichText::new(tab.label()).strong().color(GLASS_ACCENT)
            } else {
                RichText::new(tab.label()).color(GLASS_TEXT)
            };
            if ui.selectable_label(selected, txt).clicked() {
                *active = tab;
            }
        }
    });
}

fn draw_display_tab(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>) {
    let mode_text = if args.display.is_borderless {
        "보더리스 전체화면"
    } else {
        "창 모드"
    };
    ui.horizontal_wrapped(|ui| {
        ui.strong("현재 해상도:");
        ui.label(format!(
            "{} × {} ({mode_text})",
            args.display.width, args.display.height
        ));
    });
    ui.add_space(6.0);

    ui.horizontal_wrapped(|ui| {
        ui.label("화면 모드:");
        if ui
            .selectable_label(!args.display.is_borderless, "창 모드")
            .clicked()
            && args.display.is_borderless
        {
            args.actions.window_cmd = Some(WindowCommand::SetBorderlessFullscreen(false));
        }
        if ui
            .selectable_label(args.display.is_borderless, "보더리스 전체화면")
            .clicked()
            && !args.display.is_borderless
        {
            args.actions.window_cmd = Some(WindowCommand::SetBorderlessFullscreen(true));
        }
    });
    ui.add_space(6.0);

    ui.label(RichText::new("해상도 프리셋 (창 모드)").strong());
    ui.horizontal_wrapped(|ui| {
        for (w, h, label) in RESOLUTION_PRESETS {
            let active =
                !args.display.is_borderless && args.display.width == w && args.display.height == h;
            if ui.selectable_label(active, label).clicked() {
                args.actions.window_cmd = Some(WindowCommand::SetWindowedResolution(w, h));
            }
        }
    });
    ui.add_space(6.0);

    ui.horizontal_wrapped(|ui| {
        ui.label("창 비율 맞춤:");
        for (label, aspect) in ASPECT_PRESETS {
            if ui.small_button(label).clicked() {
                args.actions.window_cmd = Some(WindowCommand::FitWindowedAspect(aspect));
            }
        }
    });
    ui.separator();

    ui.label(RichText::new("프레임 레이트 (FPS)").strong());
    ui.horizontal_wrapped(|ui| {
        ui.label("FPS 상한:");
        for (val, label) in FPS_PRESETS {
            ui.selectable_value(&mut args.options.max_fps, val, label);
        }
        ui.add(
            egui::DragValue::new(&mut args.options.max_fps)
                .range(0..=1000)
                .speed(1),
        )
        .on_hover_text("임의 FPS 직접 입력 또는 드래그 (0 = 무제한)");
    });
    ui.checkbox(args.limit_inactive_fps, "비활성 15 FPS 제한");
}

fn draw_graphics_tab(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>) {
    let options = &mut *args.options;
    ui.label(RichText::new("렌더 패스").strong());
    egui::Grid::new("mp_opt_pass_toggles")
        .num_columns(2)
        .spacing([18.0, 4.0])
        .show(ui, |ui| {
            ui.checkbox(&mut options.show_furniture, "가구");
            ui.checkbox(&mut options.enable_point_lights, "로컬 광원");
            ui.end_row();
            ui.checkbox(&mut options.enable_omni_shadows, "로컬 그림자");
            ui.checkbox(&mut options.enable_shadows, "방향성 그림자");
            ui.end_row();
            ui.checkbox(&mut options.enable_gtao, "주변광 차폐 (AO)");
            ui.checkbox(&mut options.enable_taa, "TAA");
            ui.end_row();
            ui.checkbox(&mut options.enable_fxaa, "FXAA");
            ui.checkbox(&mut options.enable_bloom, "Bloom");
            ui.end_row();
            ui.add_enabled_ui(!args.locks.housing_ssao, |ui| {
                ui.checkbox(&mut options.enable_housing_ssao, "가구 음영 (SSAO)");
            });
            ui.checkbox(&mut options.enable_vignette, "비네팅");
            ui.end_row();
        });
    ui.add_space(4.0);

    ui.horizontal_wrapped(|ui| {
        ui.label("주변광 차폐 품질:");
        ui.add_enabled_ui(options.enable_gtao, |ui| {
            ui.selectable_value(&mut options.gtao_quality, GtaoQuality::High, "High");
            ui.selectable_value(&mut options.gtao_quality, GtaoQuality::Medium, "Medium");
        });
        ui.separator();
        ui.label("반사 품질 (SSR):");
        ui.selectable_value(&mut options.ssr_quality, SsrQuality::Off, "Off");
        ui.selectable_value(&mut options.ssr_quality, SsrQuality::Low, "Low");
        ui.selectable_value(&mut options.ssr_quality, SsrQuality::High, "High");
    });
    ui.separator();

    ui.label(RichText::new("이펙트 · 빛줄기 · 애니메이션").strong());
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut options.enable_vfx, "가구 이펙트 (VFX)");
        ui.checkbox(&mut options.enable_lightshafts, "창문 빛줄기");
        ui.checkbox(&mut options.enable_sgb_anim, "가구 애니메이션");
    });
    ui.add_enabled(
        options.enable_sgb_anim,
        egui::Slider::new(&mut options.sgb_anim_speed, 0.0..=3.0)
            .step_by(0.1)
            .text("애니메이션 속도"),
    );
    ui.add_enabled(
        options.enable_vfx,
        egui::Checkbox::new(&mut options.enable_light_flicker, "촛불 · 화염 일렁임 효과"),
    );
    ui.separator();

    egui::CollapsingHeader::new("고급 표시 옵션")
        .id_salt("mp_opt_advanced_graphics")
        .default_open(false)
        .show(ui, |ui| {
            let mut use_native = !options.legacy_vfx_hlsl;
            if ui.checkbox(&mut use_native, "고급 파티클 렌더링").changed() {
                options.legacy_vfx_hlsl = !use_native;
            }
            let current_label = DEBUG_VIEW_LABELS
                .iter()
                .find(|&&(id, _)| id == options.debug_mode)
                .map_or("기본 렌더링", |&(_, s)| s);
            egui::ComboBox::from_label("렌더 확인 뷰")
                .width(220.0)
                .selected_text(current_label)
                .show_ui(ui, |ui| {
                    for &(id, name) in &DEBUG_VIEW_LABELS {
                        ui.selectable_value(&mut options.debug_mode, id, name);
                    }
                });
        });
}

fn draw_interface_tab(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
) {
    ui.label(RichText::new("글꼴 · 배율").strong());
    draw_font_size_controls(ui, state, data.repo.root(), true);
    ui.add_space(6.0);
    draw_ui_scale_controls(
        ui,
        state,
        data.repo.root(),
        &mut args.actions.editor_commands,
    );
    ui.label(
        RichText::new(format!("시스템 화면 배율: {:.0}%", data.dpi_scale * 100.0))
            .small()
            .color(GLASS_MUTED),
    );
    ui.separator();

    ui.label(RichText::new("카탈로그 표시 언어").strong());
    if let Some(catalog) = data.catalog
        && !catalog.available_langs.is_empty()
    {
        let mut selected_lang = catalog.active_lang;
        let mut changed = false;
        egui::ComboBox::from_id_salt("mp_opt_catalog_lang")
            .width(220.0)
            .selected_text(selected_lang.display_label())
            .show_ui(ui, |ui| {
                for &lang in &catalog.available_langs {
                    if ui
                        .selectable_value(&mut selected_lang, lang, lang.display_label())
                        .changed()
                    {
                        changed = true;
                    }
                }
            });
        if changed && selected_lang != catalog.active_lang {
            args.actions
                .editor_commands
                .push(EditorUiCommand::SetCatalogLanguage(selected_lang));
        }
    } else {
        ui.colored_label(GLASS_MUTED, "카탈로그 언어 목록을 불러오는 중입니다...");
    }
}

fn draw_camera_controls_tab(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>) {
    ui.label(RichText::new("카메라").strong());
    ui.add(
        egui::Slider::new(&mut args.camera.move_speed, 0.5..=30.0)
            .step_by(0.5)
            .text("카메라 이동 속도"),
    );

    ui.add_enabled_ui(!args.locks.camera, |ui| {
        let mut hfov_deg = args.camera.hfov_deg();
        let retail_default_fov = args.camera.is_retail_default_fov();
        if ui
            .add(
                egui::Slider::new(&mut hfov_deg, HFOV_MIN_DEG..=HFOV_MAX_DEG)
                    .step_by(0.5)
                    .suffix("°")
                    .text("수평 FOV (16:9)"),
            )
            .on_hover_text(format!(
                "16:9 기준 수평 FOV (50°..120°) | 현재 수직 {:.2}° ({:.4} rad)",
                args.camera.fov_y_deg(),
                args.camera.fov_y_rad
            ))
            .changed()
        {
            args.camera.set_hfov_deg(hfov_deg);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(retail_default_fov, "FFXIV")
                .on_hover_text("FFXIV 기본값 (0.78 rad, 16:9 수평 72.3°)")
                .clicked()
            {
                args.camera.reset_retail_fov();
            }
            for (val, label) in [
                (60.0f32, "60"),
                (75.0, "75"),
                (90.0, "90"),
                (105.0, "105"),
                (120.0, "120"),
            ] {
                let selected = !retail_default_fov && (args.camera.hfov_deg() - val).abs() < 0.25;
                if ui.selectable_label(selected, label).clicked() {
                    args.camera.set_hfov_deg(val);
                }
            }
        });
    });

    ui.separator();
    ui.label(RichText::new("조작 단축키").strong());
    egui::Grid::new("mp_opt_keybinds")
        .num_columns(2)
        .striped(true)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for (keys, desc) in KEYBIND_SUMMARY {
                ui.label(RichText::new(keys).monospace().color(GLASS_ACCENT));
                ui.label(desc);
                ui.end_row();
            }
        });
}

fn draw_options_footer(ui: &mut egui::Ui, state: &mut EditorUiState, actions: &mut UiActions) {
    ui.horizontal(|ui| {
        if ui
            .button(RichText::new("앱 종료").color(GLASS_DANGER))
            .clicked()
        {
            actions
                .editor_commands
                .push(EditorUiCommand::RequestExitApp);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("닫기").clicked() {
                state.options_modal_open = false;
            }
        });
    });
}
