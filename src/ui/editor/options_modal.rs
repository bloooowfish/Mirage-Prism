use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Order, Pos2, Rect,
    Response, RichText, Sense, Stroke, TextStyle, UiBuilder, Vec2,
};

use crate::i18n::UiLanguage;
use crate::keybinds::{KeyBindings, ShortcutAction, ShortcutGroup};
use crate::renderer::camera::{
    Camera, HFOV_MAX_DEG, HFOV_MIN_DEG, MOVE_SPEED_MAX, MOVE_SPEED_MIN, MOVE_SPEED_STEP,
};
use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
use crate::settings::{GraphicsPreset, WheelMode};
use crate::ui::panels::SyncUiLocks;
use crate::ui::{UiActions, WindowCommand};

use super::icons::{IconKind, paint_icon};
use super::theme::{
    self, ButtonTone, GLASS_ACCENT, GLASS_ACCENT_TEXT, GLASS_ACCENT_TINT, GLASS_ACCENT_TINT_HOVER,
    GLASS_DISABLED, GLASS_FILL_HOVER, GLASS_FILL_SUBTLE, GLASS_HAIRLINE, GLASS_HUD_BG,
    GLASS_INPUT_BG, GLASS_MUTED, GLASS_OVERLAY_BG, GLASS_SECTION_BG, GLASS_TEXT, GLASS_TEXT_DIM,
    radius, sp,
};
use super::{
    DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState, FONT_SIZE_PRESETS,
    MAX_FONT_SIZE_PX, MIN_FONT_SIZE_PX, OptionsTab, UI_SCALE_PRESETS, apply_font_size_to_context,
    clamp_font_size,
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

const FOV_PRESETS: [(f32, &str); 5] = [
    (60.0, "60°"),
    (75.0, "75°"),
    (90.0, "90°"),
    (105.0, "105°"),
    (120.0, "120°"),
];

const DEBUG_VIEW_IDS: [u32; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9];

#[derive(Clone, Copy, Debug)]
pub struct OptionsDisplayInfo {
    pub width: u32,
    pub height: u32,
    pub is_borderless: bool,
    pub effective_ppp: f32,
}

pub struct OptionsModalArgs<'a> {
    pub display: OptionsDisplayInfo,
    pub camera: &'a mut Camera,
    pub options: &'a mut RenderOptions,
    pub limit_inactive_fps: &'a mut bool,
    pub wheel_mode: &'a mut WheelMode,
    pub locks: SyncUiLocks,
    pub actions: &'a mut UiActions,
}

struct SliderSpec<'a> {
    label: &'a str,
    value_text: String,
    min: f32,
    max: f32,
    step: f64,
    enabled: bool,
    tooltip: &'a str,
}

pub fn draw_options_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
) {
    if !state.options_modal_open {
        state.capturing_keybind = None;
        return;
    }

    let screen = ctx.screen_rect();
    let max_w = (screen.width() - 36.0).max(320.0);
    let modal_w = max_w.clamp(460.0_f32.min(max_w), 640.0).round();
    let max_h = (screen.height() - 44.0).max(280.0);
    let modal_h = (screen.height() * 0.6)
        .clamp(340.0, 620.0)
        .min(max_h)
        .round();
    let modal_pos = Pos2::new(
        (screen.center().x - modal_w * 0.5).round(),
        (screen.center().y - modal_h * 0.5).round(),
    );

    let modal_id = egui::Id::new("mp_modal_options");
    let area = egui::Area::new(modal_id)
        .kind(egui::UiKind::Modal)
        .sense(Sense::hover())
        .order(Order::Middle)
        .fixed_pos(modal_pos)
        .pivot(Align2::LEFT_TOP)
        .constrain(false)
        .interactable(true)
        .fade_in(false);
    ctx.move_to_top(area.layer());

    let lang = state.ui_lang;
    egui::Modal::new(modal_id)
        .area(area)
        .backdrop_color(Color32::from_black_alpha(132))
        .frame(
            theme::modal_frame()
                .inner_margin(Margin::ZERO)
                .shadow(egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 24,
                    spread: 0,
                    color: Color32::from_black_alpha(120),
                }),
        )
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
            let total_size = Vec2::new(modal_w, modal_h);
            ui.set_min_size(total_size);
            ui.set_max_size(total_size);

            let (outer_rect, _) = ui.allocate_exact_size(total_size, Sense::hover());
            let font_px = text_font(ui, TextStyle::Body).size;
            let header_h = (font_px * 1.9 + 14.0).round().clamp(38.0, 48.0);
            let footer_h = (font_px + 22.0).round().clamp(36.0, 48.0);

            let header_rect = Rect::from_min_max(
                outer_rect.min,
                Pos2::new(outer_rect.right(), outer_rect.top() + header_h),
            );
            let footer_rect = Rect::from_min_max(
                Pos2::new(outer_rect.left(), outer_rect.bottom() - footer_h),
                outer_rect.max,
            );
            let body_rect = Rect::from_min_max(
                Pos2::new(outer_rect.left(), header_rect.bottom()),
                Pos2::new(outer_rect.right(), footer_rect.top()),
            );

            draw_modal_header(ui, header_rect, state, lang);
            draw_modal_body(ui, body_rect, state, data, args);
            draw_modal_footer(ui, footer_rect, state, args.actions, lang);
        });
}

fn draw_modal_header(ui: &mut egui::Ui, rect: Rect, state: &mut EditorUiState, lang: UiLanguage) {
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius {
            nw: radius::SHELL,
            ne: radius::SHELL,
            sw: 0,
            se: 0,
        },
        GLASS_OVERLAY_BG,
    );
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, GLASS_HAIRLINE),
    );

    let font_px = text_font(ui, TextStyle::Body).size;
    let close_side = theme::control_h(ui);
    let close_rect = Rect::from_center_size(
        Pos2::new(rect.right() - sp::XL - close_side * 0.5, rect.center().y),
        Vec2::splat(close_side),
    );
    let mut close_ui = ui.new_child(UiBuilder::new().max_rect(close_rect));
    if theme::icon_btn(
        &mut close_ui,
        IconKind::Close,
        ButtonTone::Ghost,
        true,
        lang.pick("닫기 (Esc)", "Close (Esc)", "閉じる (Esc)"),
    )
    .clicked()
    {
        state.options_modal_open = false;
    }

    let painter = ui.painter();
    let badge_side = (font_px + 10.0).round().clamp(24.0, 32.0);
    let badge_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 14.0 + badge_side * 0.5, rect.center().y),
        Vec2::splat(badge_side),
    );
    painter.rect_filled(
        badge_rect,
        CornerRadius::same(radius::CARD),
        GLASS_ACCENT.gamma_multiply(0.10),
    );
    let icon_rect = Rect::from_center_size(
        badge_rect.center(),
        Vec2::splat((badge_side * 0.58).clamp(12.0, 18.0)),
    );
    paint_icon(painter, icon_rect, IconKind::Gear, GLASS_ACCENT);

    let text_left = badge_rect.right() + 10.0;
    let text_right = (close_rect.left() - 10.0).max(text_left);
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top()),
        Pos2::new(text_right, rect.bottom()),
    );
    let title_font = FontId::proportional((font_px + 1.5).round());
    let title_text = lang.pick("설정", "Settings", "設定");
    let title_galley = painter.layout_no_wrap(title_text.to_owned(), title_font, GLASS_TEXT);
    let title_pos = Pos2::new(text_left, rect.center().y - title_galley.size().y * 0.5);
    painter
        .with_clip_rect(text_clip)
        .galley(title_pos, title_galley.clone(), GLASS_TEXT);

    let sub_left = text_left + title_galley.size().x + sp::L;
    if sub_left + 32.0 < text_right {
        let sub_font = FontId::proportional((font_px * 0.92).max(10.5));
        let sub_text = format!("·  {}", state.options_tab.label_for(lang));
        let sub_galley = painter.layout_no_wrap(sub_text, sub_font, GLASS_MUTED);
        let sub_pos = Pos2::new(sub_left, rect.center().y - sub_galley.size().y * 0.5);
        painter
            .with_clip_rect(text_clip)
            .galley(sub_pos, sub_galley, GLASS_MUTED);
    }
}

fn draw_modal_body(
    ui: &mut egui::Ui,
    body_rect: Rect,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
) {
    let lang = state.ui_lang;
    let sb_w = compute_sidebar_width(ui, body_rect.width(), lang);
    let sidebar_rect = Rect::from_min_max(
        body_rect.min,
        Pos2::new(body_rect.left() + sb_w, body_rect.bottom()),
    );
    let divider_x = sidebar_rect.right();
    let content_rect =
        Rect::from_min_max(Pos2::new(divider_x + 1.0, body_rect.top()), body_rect.max);

    let painter = ui.painter();
    painter.rect_filled(
        sidebar_rect,
        CornerRadius::ZERO,
        GLASS_INPUT_BG.gamma_multiply(0.58),
    );
    painter.line_segment(
        [
            Pos2::new(divider_x, body_rect.top()),
            Pos2::new(divider_x, body_rect.bottom()),
        ],
        Stroke::new(1.0, GLASS_HAIRLINE),
    );

    draw_sidebar_nav(ui, sidebar_rect, state, lang);

    let content_inner = content_rect.shrink2(Vec2::new(10.0, 8.0));
    let mut content_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(content_inner)
            .layout(Layout::top_down(Align::LEFT)),
    );
    content_ui.set_clip_rect(content_rect);
    let scroll_w = content_inner.width().max(180.0);

    theme::VScroll::new(("mp_options_body_scroll", tab_salt(state.options_tab)))
        .max_height(content_inner.height().max(80.0))
        .auto_shrink([false, false])
        .show(&mut content_ui, |ui| {
            let inner_w = ui.available_width().min(scroll_w).max(140.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            match state.options_tab {
                OptionsTab::Display => draw_display_tab(ui, args, lang),
                OptionsTab::Graphics => draw_graphics_tab(ui, args, lang),
                OptionsTab::Interface => draw_interface_tab(ui, state, data, args, lang),
                OptionsTab::CameraControls => draw_camera_controls_tab(ui, state, args, lang),
            }
        });
}

fn compute_sidebar_width(ui: &egui::Ui, modal_w: f32, lang: UiLanguage) -> f32 {
    let font = text_font(ui, TextStyle::Button);
    let icon_side = (font.size * 0.92).clamp(13.0, 18.0);
    let max_label_w = OptionsTab::ALL
        .into_iter()
        .map(|tab| {
            ui.painter()
                .layout_no_wrap(tab.label_for(lang).to_owned(), font.clone(), GLASS_TEXT)
                .size()
                .x
        })
        .fold(0.0f32, f32::max);
    let base = (modal_w * 0.24).clamp(132.0, 168.0);
    let needed = (max_label_w + icon_side + 46.0).ceil();
    let cap = (modal_w * 0.34).min(228.0).max(base);
    needed.clamp(base, cap).round()
}

fn draw_sidebar_nav(
    ui: &mut egui::Ui,
    sidebar_rect: Rect,
    state: &mut EditorUiState,
    lang: UiLanguage,
) {
    let inner = sidebar_rect.shrink2(Vec2::new(sp::L, sp::L));
    let mut sb_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::LEFT)),
    );
    sb_ui.set_clip_rect(sidebar_rect);
    sb_ui.spacing_mut().item_spacing.y = sp::S;
    for tab in OptionsTab::ALL {
        let selected = state.options_tab == tab;
        if draw_sidebar_tab_button(&mut sb_ui, tab, selected, lang).clicked() {
            if state.options_tab != tab {
                state.capturing_keybind = None;
            }
            state.options_tab = tab;
        }
    }
}

fn draw_sidebar_tab_button(
    ui: &mut egui::Ui,
    tab: OptionsTab,
    selected: bool,
    lang: UiLanguage,
) -> Response {
    let font = text_font(ui, TextStyle::Button);
    let font_h = font.size;
    let icon_side = (font_h * 0.92).clamp(13.0, 18.0);
    let full_w = ui.available_width().max(96.0);
    let text_left_off = 14.0 + icon_side + sp::L;
    let text_wrap_w = (full_w - text_left_off - sp::L).max(40.0);

    let label_text = tab.label_for(lang);
    let galley = ui
        .painter()
        .layout(label_text.to_owned(), font, GLASS_TEXT, text_wrap_w);
    let btn_h = (galley.size().y + sp::XL).round().max(30.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(full_w, btn_h), Sense::click());

    let painter = ui.painter();
    let cr = CornerRadius::same(radius::CARD);
    if selected {
        let fill = if resp.hovered() {
            GLASS_ACCENT_TINT_HOVER
        } else {
            GLASS_ACCENT_TINT
        };
        painter.rect_filled(rect, cr, fill);
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 3.0, rect.top() + sp::M),
            Pos2::new(rect.left() + 6.0, rect.bottom() - sp::M),
        );
        painter.rect_filled(bar, CornerRadius::same(radius::CTRL), GLASS_ACCENT);
    } else if resp.hovered() {
        painter.rect_filled(rect, cr, GLASS_FILL_HOVER);
    }

    let icon_center = Pos2::new(rect.left() + 14.0 + icon_side * 0.5, rect.center().y);
    let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(icon_side));
    let icon_color = if selected {
        GLASS_ACCENT_TEXT
    } else if resp.hovered() {
        GLASS_TEXT
    } else {
        GLASS_MUTED
    };
    paint_icon(painter, icon_rect, tab_icon(tab), icon_color);

    let text_color = if selected {
        GLASS_ACCENT_TEXT
    } else if resp.hovered() {
        GLASS_TEXT
    } else {
        GLASS_TEXT_DIM
    };
    let text_pos = Pos2::new(
        rect.left() + text_left_off,
        rect.center().y - galley.size().y * 0.5,
    );
    painter
        .with_clip_rect(rect.shrink2(Vec2::new(sp::S, sp::XS)))
        .galley(text_pos, galley, text_color);
    resp
}

const fn tab_icon(tab: OptionsTab) -> IconKind {
    match tab {
        OptionsTab::Display => IconKind::RoleWindowsDrapes,
        OptionsTab::Graphics => IconKind::Sun,
        OptionsTab::Interface => IconKind::Outliner,
        OptionsTab::CameraControls => IconKind::HudHide,
    }
}

const fn tab_salt(tab: OptionsTab) -> u8 {
    match tab {
        OptionsTab::Display => 0,
        OptionsTab::Graphics => 1,
        OptionsTab::Interface => 2,
        OptionsTab::CameraControls => 3,
    }
}

fn draw_modal_footer(
    ui: &mut egui::Ui,
    rect: Rect,
    state: &mut EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius {
            nw: 0,
            ne: 0,
            sw: radius::SHELL,
            se: radius::SHELL,
        },
        GLASS_HUD_BG,
    );
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.top()),
            Pos2::new(rect.right(), rect.top()),
        ],
        Stroke::new(1.0, GLASS_HAIRLINE),
    );

    let reset_text = lang.pick("기본값 복원", "Reset Defaults", "デフォルトに戻す");
    let autosave_text = lang.pick(
        "설정은 자동 저장됩니다",
        "Settings auto-save",
        "設定は自動保存されます",
    );
    let exit_text = lang.pick("앱 종료", "Exit App", "アプリ終了");
    let close_text = lang.pick("닫기", "Close", "閉じる");

    let inner = rect.shrink2(Vec2::new(sp::XL, 0.0));
    let mut footer_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    footer_ui.set_clip_rect(rect);

    let reset_w = measure_toned_btn_width(&footer_ui, reset_text);
    let exit_w = measure_toned_btn_width(&footer_ui, exit_text);
    let close_w = measure_toned_btn_width(&footer_ui, close_text);
    let small_font = text_font(&footer_ui, TextStyle::Small);
    let autosave_galley =
        footer_ui
            .painter()
            .layout_no_wrap(autosave_text.to_owned(), small_font, GLASS_MUTED);
    let autosave_w = 14.0 + sp::S + autosave_galley.size().x;
    let show_autosave = inner.width() >= reset_w + exit_w + close_w + autosave_w + 40.0;

    if show_autosave {
        let (check_rect, _) = footer_ui.allocate_exact_size(Vec2::new(13.0, 13.0), Sense::hover());
        paint_icon(
            footer_ui.painter(),
            check_rect,
            IconKind::Check,
            GLASS_MUTED,
        );
        footer_ui.label(RichText::new(autosave_text).small().color(GLASS_MUTED));
        footer_ui.add_space(sp::L);
    }

    let reset_tip = lang.pick(
        "즐겨찾기를 제외한 모든 설정을 기본값으로 되돌립니다",
        "Restore all settings to defaults (keeps favorites)",
        "お気に入り以外の全設定を初期値に戻します",
    );
    if theme::toned_button(
        &mut footer_ui,
        reset_text,
        ButtonTone::Secondary,
        false,
        true,
    )
    .on_hover_text(reset_tip)
    .clicked()
    {
        actions
            .editor_commands
            .push(EditorUiCommand::ResetAppSettings);
    }

    footer_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if theme::toned_button(ui, close_text, ButtonTone::Primary, false, true).clicked() {
            state.options_modal_open = false;
        }
        ui.add_space(sp::M);
        if theme::toned_button(ui, exit_text, ButtonTone::Danger, false, true).clicked() {
            actions
                .editor_commands
                .push(EditorUiCommand::RequestExitApp);
        }
    });
}

fn draw_display_tab(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>, lang: UiLanguage) {
    draw_display_status_banner(ui, args.display, lang);
    draw_display_mode_card(ui, args.display, args.actions, lang);
    draw_framerate_card(ui, args, lang);
}

fn draw_display_status_banner(ui: &mut egui::Ui, display: OptionsDisplayInfo, lang: UiLanguage) {
    let mode_text = if display.is_borderless {
        borderless_label(lang)
    } else {
        windowed_label(lang)
    };
    let res_text = format!("{} × {}", display.width, display.height);
    let caption = lang.pick("현재 해상도", "Current Resolution", "現在の解像度");

    theme::banner_frame(GLASS_ACCENT.gamma_multiply(0.22)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(sp::L, sp::S);
            ui.label(RichText::new(caption).small().color(GLASS_MUTED));
            ui.label(
                RichText::new(res_text)
                    .strong()
                    .monospace()
                    .color(GLASS_TEXT),
            );
            draw_status_badge(ui, mode_text, display.is_borderless);
        });
    });
    ui.add_space(sp::M);
}

fn draw_status_badge(ui: &mut egui::Ui, text: &str, accent: bool) {
    let font = text_font(ui, TextStyle::Small);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, GLASS_TEXT);
    let size = Vec2::new(
        galley.size().x + sp::XL,
        (galley.size().y + sp::M).max(theme::control_h(ui)),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let (bg, fg) = if accent {
        (GLASS_ACCENT_TINT, GLASS_ACCENT_TEXT)
    } else {
        (GLASS_FILL_SUBTLE, GLASS_TEXT_DIM)
    };
    let cr = CornerRadius::same(radius::CTRL);
    let painter = ui.painter();
    painter.rect_filled(rect, cr, bg);
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
}

fn draw_display_mode_card(
    ui: &mut egui::Ui,
    display: OptionsDisplayInfo,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.pick(
            "화면 모드 · 해상도 설정",
            "Screen Mode & Resolution",
            "スクリーンモード・解像度設定",
        ),
        None,
        |ui| {
            let mut borderless = display.is_borderless;
            let modes = [
                (false, windowed_label(lang), ""),
                (true, borderless_label(lang), ""),
            ];
            if theme::segmented(ui, &mut borderless, &modes) && borderless != display.is_borderless
            {
                actions.window_cmd = Some(WindowCommand::SetBorderlessFullscreen(borderless));
            }

            ui.add_space(sp::L);
            ui.label(
                RichText::new(lang.pick(
                    "해상도 선택 (창 모드)",
                    "Presets (Windowed)",
                    "画面解像度プリセット (ウィンドウモード)",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            ui.add_space(sp::S);
            draw_resolution_preset_grid(ui, display, actions);

            ui.add_space(sp::L);
            ui.label(
                RichText::new(lang.pick(
                    "창 비율 맞춤",
                    "Fit Window Aspect",
                    "ウィンドウ比率に合わせる",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            ui.add_space(sp::S);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(sp::M);
                for (label, aspect) in ASPECT_PRESETS {
                    if theme::toned_button(ui, label, ButtonTone::Secondary, false, true).clicked()
                    {
                        actions.window_cmd = Some(WindowCommand::FitWindowedAspect(aspect));
                    }
                }
            });
        },
    );
}

fn draw_resolution_preset_grid(
    ui: &mut egui::Ui,
    display: OptionsDisplayInfo,
    actions: &mut UiActions,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(sp::M, sp::S);
        for &(w, h, label) in &RESOLUTION_PRESETS {
            let active = !display.is_borderless && display.width == w && display.height == h;
            if theme::toned_button(ui, label, ButtonTone::Secondary, active, true).clicked() {
                actions.window_cmd = Some(WindowCommand::SetWindowedResolution(w, h));
            }
        }
    });
}

fn draw_framerate_card(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>, lang: UiLanguage) {
    let unlimited = lang.pick("무제한", "Unlimited", "無制限");
    let current_badge = if args.options.max_fps == 0 {
        unlimited.to_owned()
    } else {
        format!("{} FPS", args.options.max_fps)
    };
    draw_options_section(
        ui,
        lang.pick("프레임 속도 제한", "Frame Rate", "描画制限"),
        Some(&current_badge),
        |ui| {
            let presets = [
                (30u32, "30", ""),
                (60, "60", ""),
                (120, "120", ""),
                (144, "144", ""),
                (0, unlimited, ""),
            ];
            theme::segmented(ui, &mut args.options.max_fps, &presets);
            ui.add_space(sp::L);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(sp::L, sp::S);
                ui.label(
                    RichText::new(lang.pick(
                        "사용자 지정 FPS (0 = 무제한)",
                        "Custom FPS (0 = Unlimited)",
                        "カスタムFPS (0 = 無制限)",
                    ))
                    .small()
                    .color(GLASS_MUTED),
                );
                ui.scope(|ui| {
                    theme::apply_recessed_input_visuals(ui);
                    ui.add(
                        egui::DragValue::new(&mut args.options.max_fps)
                            .range(0..=1000)
                            .speed(1),
                    )
                    .on_hover_text(lang.pick(
                        "임의 FPS 직접 입력 또는 드래그 (0 = 무제한)",
                        "Type or drag any custom FPS cap (0 = Unlimited)",
                        "任意のFPSを入力またはドラッグ (0 = 無制限)",
                    ));
                });
            });
            ui.add_space(sp::S);
            ui.checkbox(
                args.limit_inactive_fps,
                lang.pick(
                    "클라이언트 비활성 시 프레임 속도 제한 (15 FPS)",
                    "Limit frame rate when client is inactive (15 FPS)",
                    "アプリケーションが非アクティブ時にfps設定を制限する (15 FPS)",
                ),
            )
            .on_hover_text(lang.pick(
                "다른 창을 조작할 때 프레임 속도를 15 FPS로 제한하여 부하를 줄입니다.",
                "Limits the frame rate to 15 FPS when using another application while inactive.",
                "非アクティブ時にフレームレートを15 FPSに制限して処理負荷を軽減します。",
            ));
        },
    );
}

fn draw_graphics_tab(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>, lang: UiLanguage) {
    draw_graphics_preset_card(ui, args.options, args.locks, lang);
    draw_render_passes_card(ui, args.options, args.locks, lang);
    draw_quality_card(ui, args.options, lang);
    draw_effects_card(ui, args.options, lang);
    draw_advanced_graphics_card(ui, args.options, lang);
}

fn draw_graphics_preset_card(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locks: SyncUiLocks,
    lang: UiLanguage,
) {
    let active = GraphicsPreset::detect(options);
    let badge_text = active.map_or_else(
        || GraphicsPreset::custom_label(lang),
        |preset| preset.label(lang),
    );
    draw_options_section(
        ui,
        lang.pick(
            "그래픽 간단 설정",
            "Graphics Presets",
            "グラフィック設定プリセット",
        ),
        None,
        |ui| {
            let combo_w = ui.available_width().clamp(180.0, 320.0);
            egui::ComboBox::from_id_salt("mp_opt_graphics_preset")
                .width(combo_w)
                .selected_text(badge_text)
                .show_ui(ui, |ui| {
                    for preset in GraphicsPreset::ALL {
                        if ui
                            .selectable_label(active == Some(preset), preset.label(lang))
                            .clicked()
                        {
                            preset.apply_to_render_options(options, locks.housing_ssao);
                        }
                    }
                });
            ui.add_space(sp::S);
            let desc = active.map_or_else(
                || GraphicsPreset::custom_description(lang),
                |preset| preset.description(lang),
            );
            ui.add(egui::Label::new(RichText::new(desc).small().color(GLASS_MUTED)).wrap());
        },
    );
}

fn render_pass_checkbox(ui: &mut egui::Ui, value: &mut bool, label: &str, tip: &str) {
    ui.checkbox(value, label).on_hover_text(tip);
}

fn draw_render_pass_aa_and_effects(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locks: SyncUiLocks,
    lang: UiLanguage,
) {
    draw_two_col_row(
        ui,
        |ui| {
            render_pass_checkbox(
                ui,
                &mut options.enable_gtao,
                lang.pick(
                    "입체감 강조(SSAO)",
                    "Screen Space Ambient Occlusion",
                    "SSAO（立体感を強調する効果）",
                ),
                lang.pick(
                    "사물에 다가갔을 때 자연스러운 그림자를 만들어 입체감을 표현합니다.",
                    "Renders natural shadows for objects in close proximity to create more realistic visuals.",
                    "オブジェクトが近づいた際に自然な影を作り出し、立体感を表現します。",
                ),
            );
        },
        |ui| {
            render_pass_checkbox(
                ui,
                &mut options.enable_taa,
                lang.pick(
                    "부드러운 외곽선 (TAA)",
                    "Edge Smoothing (TAA)",
                    "アンチエイリアス (TAA)",
                ),
                lang.pick(
                    "사물의 윤곽과 배경을 부드럽게 처리해 계단 현상을 줄입니다 (시간적 안티에일리어싱).",
                    "Smooths jagged edges along object outlines using temporal anti-aliasing.",
                    "オブジェクトの輪郭のギザギザを滑らかに軽減します（時間軸アンチエイリアス）。",
                ),
            );
        },
    );
    draw_two_col_row(
        ui,
        |ui| {
            render_pass_checkbox(
                ui,
                &mut options.enable_fxaa,
                lang.pick(
                    "부드러운 외곽선 (FXAA)",
                    "Edge Smoothing (FXAA)",
                    "アンチエイリアス (FXAA)",
                ),
                lang.pick(
                    "가벼운 후처리로 사물 윤곽의 계단 현상을 부드럽게 줄입니다.",
                    "Fast post-process edge smoothing to reduce jagged outlines.",
                    "軽量なポストプロセスで輪郭のギザギザを軽減します。",
                ),
            );
        },
        |ui| {
            render_pass_checkbox(
                ui,
                &mut options.enable_bloom,
                lang.pick(
                    "눈부신 빛 표현(글레어)",
                    "Glare",
                    "グレア（光があふれる表現）",
                ),
                lang.pick(
                    "조명이나 반사광이 주위에 퍼지는 효과를 표현합니다.",
                    "Light refracting or reflecting off bright surfaces spreads softly.",
                    "ライトや反射光が周囲に広がる効果を表現します。",
                ),
            );
        },
    );
    draw_two_col_row(
        ui,
        |ui| {
            ui.add_enabled_ui(!locks.housing_ssao, |ui| {
                render_pass_checkbox(
                    ui,
                    &mut options.enable_housing_ssao,
                    lang.pick(
                        "가구의 입체감을 강조하는 효과",
                        "Furnishing Render Enhancement",
                        "調度品の立体感を強調する効果",
                    ),
                    lang.pick(
                        "실내에 배치된 가구에만 입체감 강조(SSAO) 음영을 적용합니다. (방·벽 구조의 일반 SSAO와 별개로 동작)",
                        "Applies Screen-Space Ambient Occlusion shading only to placed indoor furnishings (separate from room SSAO).",
                        "室内に配置された調度品のみに立体感強調(SSAO)を適用します。（部屋全体のSSAOとは独立して動作）",
                    ),
                );
            });
        },
        |ui| {
            render_pass_checkbox(
                ui,
                &mut options.enable_vignette,
                lang.pick("주변 광량 감소 효과", "Limb Darkening", "周辺減光"),
                lang.pick(
                    "화면 중심에서 바깥을 향해 밝기가 감소하는 시각 효과를 표현합니다.",
                    "Darkens the edges of the screen, drawing focus toward the center.",
                    "画面の中心から外側に向かって明るさが減少する視覚効果を表現します。",
                ),
            );
        },
    );
}

fn draw_render_passes_card(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locks: SyncUiLocks,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.pick("렌더링 설정", "General", "描画設定"),
        None,
        |ui| {
            draw_two_col_row(
                ui,
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.show_furniture,
                        lang.pick("가구", "Furnishings", "調度品"),
                        lang.pick(
                            "배치된 가구 표시 여부",
                            "Toggle visibility of placed furnishings",
                            "配置済み調度品の表示を切り替えます",
                        ),
                    );
                },
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.enable_point_lights,
                        lang.pick("로컬 광원", "Local Lights", "ローカル光源"),
                        lang.pick(
                            "가구 조명 등 점광원 효과를 활성화합니다.",
                            "Enable point lights cast by furnishings.",
                            "調度品のライトなど点光源を有効にします。",
                        ),
                    );
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.enable_omni_shadows,
                        lang.pick("로컬 그림자", "Local Shadows", "ローカル影"),
                        lang.pick(
                            "가구 등 로컬 광원에서 생기는 그림자를 표현합니다.",
                            "Enable shadows cast by local lights.",
                            "ローカル光源による影を表現します。",
                        ),
                    );
                },
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.enable_shadows,
                        lang.pick("그림자 표현", "Shadows", "影の表現"),
                        lang.pick(
                            "태양·달 등 방향성 광원의 그림자를 표현합니다.",
                            "Enable directional shadows from sun and moon.",
                            "太陽・月などの平行光源による影を表現します。",
                        ),
                    );
                },
            );
            draw_render_pass_aa_and_effects(ui, options, locks, lang);
        },
    );
}

fn draw_quality_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    draw_options_section(ui, lang.pick("품질", "Quality", "品質"), None, |ui| {
        ui.label(
            RichText::new(lang.pick(
                "입체감 강조(SSAO) 품질",
                "Screen Space Ambient Occlusion",
                "SSAO品質",
            ))
            .small()
            .color(GLASS_MUTED),
        );
        ui.add_space(sp::S);
        let gtao_items = [
            (
                GtaoQuality::High,
                lang.pick("GTAO(고품질)", "GTAO: Quality", "GTAO：高品質"),
                "",
            ),
            (
                GtaoQuality::Medium,
                lang.pick("GTAO(표준품질)", "GTAO: Standard", "GTAO：標準品質"),
                "",
            ),
        ];
        ui.add_enabled_ui(options.enable_gtao, |ui| {
            theme::segmented(ui, &mut options.gtao_quality, &gtao_items);
        });

        ui.add_space(sp::L);
        ui.label(
            RichText::new(lang.pick(
                "실시간 반사",
                "Real-time Reflections",
                "リアルタイムリフレクション",
            ))
            .small()
            .color(GLASS_MUTED),
        )
        .on_hover_text(lang.pick(
            "수면이나 바닥에 반사되어 비치는 빛이나 사물을 표현하는 기능입니다.",
            "Enable or disable the reflection of light and objects on water, floors, and other surfaces.",
            "水面や床に光やオブジェクトが反射して映り込む表現を行う機能です。",
        ));
        ui.add_space(sp::S);
        let ssr_items = [
            (
                SsrQuality::Off,
                lang.pick("적용 안 함", "Off", "適用しない"),
                "",
            ),
            (
                SsrQuality::Low,
                lang.pick("표준품질", "Standard", "標準品質"),
                "",
            ),
            (SsrQuality::High, lang.pick("고품질", "High", "高品質"), ""),
        ];
        theme::segmented(ui, &mut options.ssr_quality, &ssr_items);
    });
}

fn draw_effects_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    draw_options_section(
        ui,
        lang.pick(
            "이펙트 · 애니메이션",
            "Effects & Animation",
            "エフェクト・アニメーション",
        ),
        None,
        |ui| {
            draw_two_col_row(
                ui,
                |ui| {
                    ui.checkbox(
                        &mut options.enable_vfx,
                        lang.pick("가구 이펙트", "Furnishing Effects", "調度品エフェクト"),
                    );
                },
                |ui| {
                    ui.checkbox(
                        &mut options.enable_lightshafts,
                        lang.pick("창문 빛줄기", "Window Lightshafts", "窓の光条"),
                    );
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    ui.checkbox(
                        &mut options.enable_sgb_anim,
                        lang.pick(
                            "가구 애니메이션",
                            "Furniture Animation",
                            "家具アニメーション",
                        ),
                    );
                },
                |ui| {
                    ui.add_enabled(
                        options.enable_vfx,
                        egui::Checkbox::new(
                            &mut options.enable_light_flicker,
                            lang.pick(
                                "촛불 · 화염 일렁임",
                                "Candle & Flame Flicker",
                                "炎のゆらぎ効果",
                            ),
                        ),
                    );
                },
            );

            ui.add_space(6.0);
            let anim_speed_text = format!("{:.1}×", options.sgb_anim_speed);
            draw_stacked_slider(
                ui,
                &mut options.sgb_anim_speed,
                SliderSpec {
                    label: lang.pick("애니메이션 속도", "Animation Speed", "アニメーション速度"),
                    value_text: anim_speed_text,
                    min: 0.0,
                    max: 3.0,
                    step: 0.1,
                    enabled: options.enable_sgb_anim,
                    tooltip: "",
                },
            );
        },
    );
}

fn draw_advanced_graphics_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::CollapsingHeader::new(
            RichText::new(lang.pick(
                "고급 표시 옵션",
                "Advanced Display Options",
                "高度な表示オプション",
            ))
            .small()
            .strong()
            .color(GLASS_MUTED),
        )
        .id_salt("mp_opt_advanced_graphics")
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(sp::S);
            let mut use_native = !options.legacy_vfx_hlsl;
            if ui
                .checkbox(
                    &mut use_native,
                    lang.pick(
                        "고급 파티클 렌더링",
                        "Native Particle Rendering",
                        "高度なパーティクル描画",
                    ),
                )
                .changed()
            {
                options.legacy_vfx_hlsl = !use_native;
            }
            ui.add_space(sp::M);
            let label = lang.pick("렌더 확인 뷰", "Render Debug View", "レンダー確認ビュー");
            let label_w = measure_max_label_w(ui, &[label]);
            theme::labeled_row(ui, label, label_w, |ui, combo_w| {
                let current = debug_view_label(options.debug_mode, lang);
                egui::ComboBox::from_id_salt("mp_opt_debug_view")
                    .width(combo_w.min(230.0))
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for id in DEBUG_VIEW_IDS {
                            ui.selectable_value(
                                &mut options.debug_mode,
                                id,
                                debug_view_label(id, lang),
                            );
                        }
                    });
            });
        });
    });
    ui.add_space(sp::M);
}

const fn debug_view_label(id: u32, lang: UiLanguage) -> &'static str {
    match id {
        2 => lang.pick("알베도(색상)", "Albedo", "アルベド(色)"),
        3 => lang.pick("노멀", "Normals", "法線"),
        4 => lang.pick("반사/거칠기", "Specular / Roughness", "反射・粗さ"),
        5 => lang.pick("조명", "Lighting", "ライティング"),
        6 => lang.pick("깊이", "Depth", "深度"),
        7 => lang.pick("와이어프레임", "Wireframe", "ワイヤーフレーム"),
        8 => lang.pick("주변광 차폐", "Ambient Occlusion", "環境遮蔽"),
        9 => lang.pick("그림자 마스크", "Shadow Mask", "シャドウマスク"),
        _ => lang.pick("기본 렌더링", "Default Shading", "通常レンダリング"),
    }
}

fn draw_interface_tab(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_language_card(ui, state, data, args.actions, lang);
    draw_game_install_card(ui, state, args.actions, lang);
    draw_scale_and_font_card(ui, state, data, args, lang);
    draw_placement_validation_card(ui, data, args.actions, lang);
    draw_diagnostics_card(ui, state, args.actions, lang);
}

fn draw_diagnostics_card(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.pick("진단 로그", "Diagnostic logs", "診断ログ"),
        None,
        |ui| {
            let directory = crate::logging::log_dir();
            let button = theme::toned_button(
                ui,
                lang.pick("로그 폴더 열기", "Open logs folder", "ログフォルダーを開く"),
                ButtonTone::Secondary,
                false,
                directory.is_some(),
            );
            if let Some(path) = directory {
                if button.on_hover_text(path.display().to_string()).clicked() {
                    actions
                        .editor_commands
                        .push(EditorUiCommand::OpenLogsFolder);
                }
            } else {
                ui.label(lang.pick(
                    "이번 실행에서는 로그 파일을 저장할 수 없습니다.",
                    "File logging is unavailable for this session.",
                    "このセッションではログファイルを保存できません。",
                ));
            }

            let mut verbose = state.verbose_logging;
            if ui
                .checkbox(
                    &mut verbose,
                    lang.pick(
                        "상세 로그 (다음 실행부터)",
                        "Verbose logs (next launch)",
                        "詳細ログ（次回起動時から）",
                    ),
                )
                .changed()
            {
                actions
                    .editor_commands
                    .push(EditorUiCommand::SetVerboseLogging(verbose));
            }
            if crate::logging::env_filter_active() {
                ui.label(lang.pick(
                    "MIRAGE_PRISM_LOG 환경 변수로 로그 수준을 지정했습니다.",
                    "MIRAGE_PRISM_LOG overrides the saved log level.",
                    "ログレベルは環境変数 MIRAGE_PRISM_LOG の指定が優先されます。",
                ));
            }
        },
    );
}

fn draw_game_install_card(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.pick(
            "FFXIV 클라이언트 경로",
            "FFXIV Installation",
            "FFXIV クライアント",
        ),
        None,
        |ui| {
            let shown_path = state
                .configured_game_dir
                .as_deref()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(&state.active_game_dir);
            let path_str = shown_path.to_string_lossy();
            let path_display = if path_str.is_empty() {
                lang.pick("(미지정)", "(Not set)", "(未設定)").to_owned()
            } else {
                path_str.into_owned()
            };
            let btn_lbl = lang.pick("경로 변경...", "Change Path...", "パス変更...");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = sp::M;
                let btn_w = 104.0;
                let text_w = (ui.available_width() - btn_w - sp::M).max(80.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(text_w, 0.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_max_width(text_w);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&path_display)
                                    .monospace()
                                    .small()
                                    .color(GLASS_TEXT),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&path_display);
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::toned_button(ui, btn_lbl, ButtonTone::Secondary, false, true)
                        .clicked()
                    {
                        actions
                            .editor_commands
                            .push(EditorUiCommand::PickGameInstallDir);
                    }
                });
            });

            let pending_restart = state
                .configured_game_dir
                .as_ref()
                .is_some_and(|cfg| !cfg.as_os_str().is_empty() && cfg != &state.active_game_dir);
            if pending_restart {
                ui.add_space(sp::S);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(sp::M);
                    ui.label(
                        RichText::new(lang.pick(
                            "변경된 클라이언트 경로는 재시작 후 적용됩니다.",
                            "Restart Mirage Prism to apply the new client folder.",
                            "変更したクライアントは再起動後に適用されます。",
                        ))
                        .small()
                        .color(super::theme::GLASS_WARN_TEXT),
                    );
                    if theme::toned_button(
                        ui,
                        lang.pick("지금 재시작", "Restart Now", "今すぐ再起動"),
                        ButtonTone::Primary,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        actions.editor_commands.push(EditorUiCommand::RestartApp);
                    }
                });
            }

            ui.add_space(sp::M);
            theme::hairline(ui);
            ui.add_space(sp::S);
            draw_extra_game_dirs_list(ui, state, actions, lang);

            ui.add_space(sp::S);
            ui.add(
                egui::Label::new(
                    RichText::new(lang.pick(
                        "클라이언트 차이에 따라 누락된 가구 등은 플레이스홀더로 표시됩니다.",
                        "Furnishings missing due to client differences are displayed as placeholders.",
                        "クライアントの違いにより存在しない調度品などはプレースホルダーとして表示されます。",
                    ))
                    .small()
                    .color(GLASS_MUTED),
                )
                .wrap(),
            );
        },
    );
}

fn draw_extra_game_dirs_list(
    ui: &mut egui::Ui,
    state: &EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let add_lbl = lang.pick("경로 추가...", "Add Path...", "パス追加...");
    let title_lbl = lang.pick(
        "추가 언어 데이터 클라이언트",
        "Additional Language Clients",
        "追加言語データクライアント",
    );
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = sp::M;
        let btn_w = measure_toned_btn_width(ui, add_lbl);
        let text_w = (ui.available_width() - btn_w - sp::M).max(80.0);
        ui.allocate_ui_with_layout(
            Vec2::new(text_w, 0.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_max_width(text_w);
                ui.add(
                    egui::Label::new(RichText::new(title_lbl).small().color(GLASS_TEXT_DIM)).wrap(),
                );
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::toned_button(ui, add_lbl, ButtonTone::Secondary, false, true).clicked() {
                actions
                    .editor_commands
                    .push(EditorUiCommand::PickExtraGameDir);
            }
        });
    });

    if state.extra_game_dirs.is_empty() {
        ui.add_space(sp::XS);
        ui.add(
            egui::Label::new(
                RichText::new(lang.pick(
                    "다른 국가 클라이언트를 추가하면 재시작 없이 해당 언어의 가구·염료 이름을 불러올 수 있습니다.",
                    "Add another regional FFXIV client to unlock its item/dye languages live without restarting.",
                    "他リージョンのクライアントを追加すると、再起動なしで家具・カララント名を読み込めます。",
                ))
                .small()
                .color(GLASS_MUTED),
            )
            .wrap(),
        );
        return;
    }

    let remove_lbl = lang.pick("제거", "Remove", "削除");
    for (dir, langs) in &state.extra_game_dirs {
        ui.add_space(sp::XS);
        let lang_tag = crate::game_path::format_languages_summary(langs);
        let dir_str = dir.to_string_lossy();
        let line = format!("[{lang_tag}] {dir_str}");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            let btn_w = measure_toned_btn_width(ui, remove_lbl);
            let text_w = (ui.available_width() - btn_w - sp::S).max(80.0);
            ui.allocate_ui_with_layout(
                Vec2::new(text_w, 0.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_max_width(text_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&line).monospace().small().color(GLASS_TEXT),
                        )
                        .truncate(),
                    )
                    .on_hover_text(dir_str.as_ref());
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::toned_button(ui, remove_lbl, ButtonTone::Ghost, false, true).clicked() {
                    actions
                        .editor_commands
                        .push(EditorUiCommand::RemoveExtraGameDir(dir.clone()));
                }
            });
        });
    }
}

fn draw_placement_validation_card(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.pick("배치 검증", "Placement Rules", "配置ルール検証"),
        None,
        |ui| {
            let mut show_highlights = data.show_validation_highlights;
            if ui
                .checkbox(
                    &mut show_highlights,
                    lang.pick(
                        "화면에서 배치 규칙 위반 강조",
                        "Highlight placement violations on screen",
                        "画面上で配置ルール違反を強調表示",
                    ),
                )
                .changed()
            {
                actions
                    .editor_commands
                    .push(EditorUiCommand::SetShowValidationHighlights(
                        show_highlights,
                    ));
            }

            ui.add_space(sp::M);
            let mut auto_attach = data.auto_attach_wall_mounted;
            if ui
                .checkbox(
                    &mut auto_attach,
                    lang.pick(
                        "벽걸이 가구 근접 시 벽면 자동 부착 (선택 해제 시)",
                        "Auto-attach wall-mounted items to nearby walls (on deselect)",
                        "壁掛家具の近接時に壁面へ自動吸着 (選択解除時)",
                    ),
                )
                .changed()
            {
                actions
                    .editor_commands
                    .push(EditorUiCommand::SetAutoAttachWallMounted(auto_attach));
            }
        },
    );
}

fn draw_language_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    draw_options_section(ui, lang.pick("언어", "Language", "言語"), None, |ui| {
        let ui_lang_label = lang.pick(
            "인터페이스 언어",
            "Interface Language",
            "インターフェース言語",
        );
        let game_lang_label =
            lang.pick("게임 데이터 언어", "Game Data Language", "ゲームデータ言語");
        let label_w = measure_max_label_w(ui, &[ui_lang_label, game_lang_label]);

        theme::labeled_row(ui, ui_lang_label, label_w, |ui, combo_w| {
            let mut selected_ui = state.ui_lang;
            let mut changed = false;
            egui::ComboBox::from_id_salt("mp_opt_ui_lang")
                .width(combo_w.min(230.0))
                .selected_text(selected_ui.display_label())
                .show_ui(ui, |ui| {
                    for candidate in UiLanguage::ALL {
                        if ui
                            .selectable_value(
                                &mut selected_ui,
                                candidate,
                                candidate.display_label(),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
            if changed && selected_ui != state.ui_lang {
                state.ui_lang = selected_ui;
                actions
                    .editor_commands
                    .push(EditorUiCommand::SetUiLanguage(selected_ui));
            }
        });

        ui.add_space(sp::L);
        theme::labeled_row(ui, game_lang_label, label_w, |ui, combo_w| {
            if let Some(catalog) = data.catalog
                && !catalog.available_langs.is_empty()
            {
                let mut selected_game = catalog.active_lang;
                let mut changed = false;
                egui::ComboBox::from_id_salt("mp_opt_catalog_lang")
                    .width(combo_w.min(230.0))
                    .selected_text(selected_game.display_label())
                    .show_ui(ui, |ui| {
                        for &candidate in &catalog.available_langs {
                            if ui
                                .selectable_value(
                                    &mut selected_game,
                                    candidate,
                                    candidate.display_label(),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        }
                    });
                if changed && selected_game != catalog.active_lang {
                    actions
                        .editor_commands
                        .push(EditorUiCommand::SetCatalogLanguage(selected_game));
                }
            } else {
                let loading_msg = lang.pick(
                    "클라이언트 언어 목록을 불러오는 중...",
                    "Loading client languages...",
                    "クライアント言語を読み込み中...",
                );
                ui.add(
                    egui::Label::new(RichText::new(loading_msg).small().color(GLASS_MUTED))
                        .truncate(),
                )
                .on_hover_text(loading_msg);
            }
        });
    });
}

fn draw_scale_and_font_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    let effective_ppp = sanitize_scale(args.display.effective_ppp);
    let dpi_scale = sanitize_scale(data.dpi_scale);

    draw_options_section(
        ui,
        lang.pick("글꼴 · 화면 배율", "Font & UI Scale", "フォント・UI倍率"),
        None,
        |ui| {
            let mut next_px = clamp_font_size(state.font_size_px);
            let font_px_text = format!("{next_px:.0}px");
            let mut font_changed = draw_stacked_slider(
                ui,
                &mut next_px,
                SliderSpec {
                    label: lang.pick("글꼴 크기", "Font Size", "フォントサイズ"),
                    value_text: font_px_text,
                    min: MIN_FONT_SIZE_PX,
                    max: MAX_FONT_SIZE_PX,
                    step: 1.0,
                    enabled: true,
                    tooltip: "",
                },
            );

            ui.add_space(sp::M);
            let font_labels: Vec<(f32, String)> = FONT_SIZE_PRESETS
                .iter()
                .map(|&p| (p, format!("{p:.0}px")))
                .collect();
            let font_items: Vec<(f32, &str, &str)> = font_labels
                .iter()
                .map(|(v, l)| (*v, l.as_str(), ""))
                .collect();
            // Snap the live value onto a preset so the matching segment highlights; a custom
            // (slider) value matches nothing.
            let mut font_pick = FONT_SIZE_PRESETS
                .iter()
                .copied()
                .find(|p| (next_px - p).abs() < 0.25)
                .unwrap_or(f32::NAN);
            if theme::segmented(ui, &mut font_pick, &font_items) {
                next_px = font_pick;
                font_changed = true;
            }
            if font_changed {
                state.set_font_size_px(next_px);
                apply_font_size_to_context(ui.ctx(), state.font_size_px);
            }

            theme::hairline(ui);
            draw_row_header(
                ui,
                lang.pick("UI 배율", "UI Scale", "UI倍率"),
                &format!("{:.0}%", effective_ppp * 100.0),
                true,
            );
            ui.add_space(sp::S);
            let auto_lbl = lang.pick("자동", "Auto", "自動");
            // "Auto (N%)" must show what Auto *would* resolve to, not the current override.
            let auto_ppp = crate::settings::compute_effective_ppp(
                args.display.width,
                args.display.height,
                dpi_scale,
                None,
            );
            let auto_label = format!("{auto_lbl} ({:.0}%)", auto_ppp * 100.0);
            let scale_items: Vec<(Option<f32>, &str, &str)> = UI_SCALE_PRESETS
                .iter()
                .map(|&(val, label)| {
                    (
                        val,
                        if val.is_none() {
                            auto_label.as_str()
                        } else {
                            label
                        },
                        "",
                    )
                })
                .collect();
            let mut scale_pick = match state.ui_scale_override {
                None => None,
                Some(cur) => UI_SCALE_PRESETS
                    .iter()
                    .filter_map(|(v, _)| *v)
                    .find(|v| (v - cur).abs() < 0.01)
                    .map_or(Some(cur), Some),
            };
            if theme::segmented(ui, &mut scale_pick, &scale_items) {
                state.ui_scale_override = scale_pick;
                args.actions
                    .editor_commands
                    .push(EditorUiCommand::SetUiScale(scale_pick));
            }

            ui.add_space(sp::M);
            let info_text = match lang {
                UiLanguage::Ko => format!(
                    "{}×{} · OS {:.0}% · 적용 배율 {:.0}%",
                    args.display.width,
                    args.display.height,
                    dpi_scale * 100.0,
                    effective_ppp * 100.0
                ),
                UiLanguage::En => format!(
                    "{}×{} · OS {:.0}% · Effective Scale {:.0}%",
                    args.display.width,
                    args.display.height,
                    dpi_scale * 100.0,
                    effective_ppp * 100.0
                ),
                UiLanguage::Ja => format!(
                    "{}×{} · OS {:.0}% · 適用倍率 {:.0}%",
                    args.display.width,
                    args.display.height,
                    dpi_scale * 100.0,
                    effective_ppp * 100.0
                ),
            };
            ui.add(egui::Label::new(RichText::new(info_text).small().color(GLASS_MUTED)).wrap());
        },
    );
}

fn draw_camera_controls_tab(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_camera_settings_card(ui, state, args, lang);
    draw_keybind_editor_card(ui, state, args.actions, lang);
}

fn draw_camera_settings_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.pick("카메라", "Camera", "カメラ"),
        None,
        |ui| {
            let move_speed_text = format!("{:.1}", args.camera.move_speed);
            draw_stacked_slider(
                ui,
                &mut args.camera.move_speed,
                SliderSpec {
                    label: lang.pick("카메라 이동 속도", "Camera Move Speed", "カメラ移動速度"),
                    value_text: move_speed_text,
                    min: MOVE_SPEED_MIN,
                    max: MOVE_SPEED_MAX,
                    step: f64::from(MOVE_SPEED_STEP),
                    enabled: true,
                    tooltip: "",
                },
            );

            ui.add_space(sp::L);
            ui.label(
                RichText::new(lang.pick(
                    "마우스 휠 동작",
                    "Mouse Wheel Action",
                    "マウスホイール動作",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            ui.add_space(sp::S);
            let mut next_wheel = *args.wheel_mode;
            let wheel_choices = [
                (
                    WheelMode::FlySpeed,
                    lang.pick("이동 속도 조절", "Adjust Move Speed", "移動速度を調整"),
                    "",
                ),
                (
                    WheelMode::Dolly,
                    lang.pick(
                        "카메라 앞뒤 이동",
                        "Move Camera Forward/Back",
                        "カメラ前後移動",
                    ),
                    "",
                ),
            ];
            if theme::segmented(ui, &mut next_wheel, &wheel_choices)
                && next_wheel != *args.wheel_mode
            {
                *args.wheel_mode = next_wheel;
                state.wheel_mode = next_wheel;
                args.actions
                    .editor_commands
                    .push(EditorUiCommand::SetWheelMode(next_wheel));
            }
            ui.add_space(sp::S);
            ui.add(
                egui::Label::new(
                    RichText::new(lang.pick(
                        "Alt + 휠은 항상 카메라 앞뒤 이동(배치 중에는 높이 조절)으로 동작합니다.",
                        "Alt + Wheel always moves the camera forward/back (or adjusts height while placing).",
                        "Alt + ホイールは常にカメラ前後移動（配置中は高さ調整）として動作します。",
                    ))
                    .small()
                    .color(GLASS_MUTED),
                )
                .wrap(),
            );

            theme::hairline(ui);
            draw_camera_fov_controls(ui, args.camera, !args.locks.camera, lang);
        },
    );
}

fn draw_camera_fov_controls(
    ui: &mut egui::Ui,
    camera: &mut Camera,
    fov_enabled: bool,
    lang: UiLanguage,
) {
    let mut hfov_deg = camera.hfov_deg();
    let retail_default_fov = camera.is_retail_default_fov();
    let fov_tip = match lang {
        UiLanguage::Ko => format!(
            "16:9 기준 수평 FOV (50°..120°) | 현재 수직 {:.2}° ({:.4} rad)",
            camera.fov_y_deg(),
            camera.fov_y_rad
        ),
        UiLanguage::En => format!(
            "16:9 Horizontal FOV (50°..120°) | Vertical {:.2}° ({:.4} rad)",
            camera.fov_y_deg(),
            camera.fov_y_rad
        ),
        UiLanguage::Ja => format!(
            "16:9 水平FOV (50°..120°) | 垂直 {:.2}° ({:.4} rad)",
            camera.fov_y_deg(),
            camera.fov_y_rad
        ),
    };
    let hfov_text = format!("{hfov_deg:.1}°");
    if draw_stacked_slider(
        ui,
        &mut hfov_deg,
        SliderSpec {
            label: lang.pick("수평 FOV (16:9)", "Horizontal FOV (16:9)", "水平FOV (16:9)"),
            value_text: hfov_text,
            min: HFOV_MIN_DEG,
            max: HFOV_MAX_DEG,
            step: 0.5,
            enabled: fov_enabled,
            tooltip: &fov_tip,
        },
    ) {
        camera.set_hfov_deg(hfov_deg);
    }

    ui.add_space(sp::M);
    let retail_tip = lang.pick(
        "FFXIV 기본 시야각 (16:9 수평 72.3°)",
        "FFXIV default FOV (72.3° horizontal 16:9)",
        "FFXIV標準視野角 (16:9水平 72.3°)",
    );
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(sp::M, sp::S);
        let ffxiv_resp = theme::toned_button(
            ui,
            "FFXIV",
            ButtonTone::Secondary,
            retail_default_fov,
            fov_enabled,
        );
        let ffxiv_resp = if fov_enabled {
            ffxiv_resp.on_hover_text(retail_tip)
        } else {
            ffxiv_resp.on_disabled_hover_text(retail_tip)
        };
        if ffxiv_resp.clicked() {
            camera.reset_retail_fov();
        }
        for (val, label) in FOV_PRESETS {
            let selected = !retail_default_fov && (camera.hfov_deg() - val).abs() < 0.25;
            if theme::toned_button(ui, label, ButtonTone::Secondary, selected, fov_enabled)
                .clicked()
            {
                camera.set_hfov_deg(val);
            }
        }
    });
}

fn draw_keybind_editor_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let any_modified = state.keybinds != KeyBindings::default();
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick("단축키 설정", "Shortcuts", "操作ショートカット"),
            |ui| {
                let reset_all_lbl = lang.pick("전체 초기화", "Reset All", "すべてリセット");
                if theme::toned_button(ui, reset_all_lbl, ButtonTone::Ghost, false, any_modified)
                    .clicked()
                {
                    state.capturing_keybind = None;
                    actions
                        .editor_commands
                        .push(EditorUiCommand::ResetAllKeyBindings);
                }
            },
        );
        ui.add_space(sp::S);

        let help = if state.capturing_keybind.is_some() {
            lang.pick(
                "원하는 키 또는 조합(Ctrl / Alt / Shift + 키)을 누르세요. Esc로 취소합니다.",
                "Press the desired key or chord (Ctrl / Alt / Shift + Key). Press Esc to cancel.",
                "割り当てるキーまたは組み合わせを入力してください。Escでキャンセルします。",
            )
        } else {
            lang.pick(
                "단축키 버튼을 클릭해 변경할 수 있습니다. 우클릭으로 할당을 해제합니다.",
                "Click a keycap to rebind it, or right-click to unbind.",
                "キーボタンをクリックして変更、右クリックで割り当てを解除します。",
            )
        };
        ui.add(egui::Label::new(RichText::new(help).small().color(GLASS_MUTED)).wrap());

        for (group_idx, group) in ShortcutGroup::ALL.into_iter().enumerate() {
            if group_idx > 0 {
                ui.add_space(sp::M);
            }
            theme::hairline(ui);
            ui.label(
                RichText::new(group.label(lang))
                    .small()
                    .strong()
                    .color(GLASS_TEXT_DIM),
            );
            ui.add_space(sp::XS);
            let group_actions = ShortcutAction::ALL
                .into_iter()
                .filter(|action| action.group() == group);
            for (idx, action) in group_actions.enumerate() {
                draw_keybind_row(ui, idx, action, state, actions, lang);
            }
        }

        ui.add_space(sp::M);
        theme::hairline(ui);
        let mouse_note = lang.pick(
            "고정 마우스·보조 조작: 우클릭 드래그 시점 회전 · Alt+좌클릭 궤도 · 중클릭 패닝 · Shift 카메라 3× 가속 · Alt+휠 앞뒤/높이 · Ctrl+Shift+Z 다시 실행 · Esc 취소",
            "Fixed mouse & modifier controls: Right-drag Look · Alt+LMB Orbit · MMB Pan · Hold Shift 3× Speed · Alt+Wheel Dolly/Height · Ctrl+Shift+Z Redo · Esc Cancel",
            "固定操作: 右ドラッグ視点回転・Alt+左ドラッグ旋回・中ドラッグ移動・Shift長押し3倍加速・Alt+ホイール前後/高さ・Ctrl+Shift+Zやり直し・Escキャンセル",
        );
        ui.add(
            egui::Label::new(RichText::new(mouse_note).small().color(GLASS_MUTED)).wrap(),
        );
    });
}

struct KeycapLayout {
    galley: std::sync::Arc<egui::Galley>,
    fg: Color32,
    size: Vec2,
    is_capturing: bool,
    is_default: bool,
}

fn prepare_keycap_layout(
    ui: &egui::Ui,
    action: ShortcutAction,
    state: &EditorUiState,
) -> KeycapLayout {
    let lang = state.ui_lang;
    let is_capturing = state.capturing_keybind == Some(action);
    let current = state.keybinds.combo(action);
    let is_default = current == Some(action.default_combo());
    let key_text = if is_capturing {
        lang.pick("키 입력...", "Press key...", "キー入力...")
            .to_owned()
    } else {
        current.map_or_else(|| "-".to_owned(), |c| c.display_label())
    };

    let font = text_font(ui, TextStyle::Monospace);
    let fg = if is_capturing {
        GLASS_ACCENT_TEXT
    } else if key_text == "-" {
        GLASS_DISABLED
    } else {
        GLASS_ACCENT
    };
    let galley = ui.painter().layout_no_wrap(key_text, font, fg);
    let min_w = 88.0;
    let size = Vec2::new(
        (galley.size().x + sp::XL).ceil().max(min_w),
        (galley.size().y + 6.0).round().max(theme::control_h(ui)),
    );
    KeycapLayout {
        galley,
        fg,
        size,
        is_capturing,
        is_default,
    }
}

fn draw_keybind_row(
    ui: &mut egui::Ui,
    idx: usize,
    action: ShortcutAction,
    state: &mut EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let row_fill = if idx % 2 == 1 {
        GLASS_SECTION_BG.gamma_multiply(0.7)
    } else {
        Color32::TRANSPARENT
    };
    let label = action.label(lang);
    let label_font = text_font(ui, TextStyle::Body);

    Frame::new()
        .fill(row_fill)
        .corner_radius(CornerRadius::same(radius::CTRL))
        .inner_margin(Margin::symmetric(sp::M as i8, sp::S as i8))
        .show(ui, |ui| {
            let row_w = ui.available_width().max(150.0);
            ui.set_width(row_w);
            let keycap = prepare_keycap_layout(ui, action, state);
            let ctrl_h = theme::control_h(ui).max(keycap.size.y);
            if row_w < 360.0 {
                ui.add(egui::Label::new(RichText::new(label).color(GLASS_TEXT)).wrap());
                ui.add_space(sp::XS);
                let (_, controls_rect) = ui.allocate_space(Vec2::new(row_w, ctrl_h));
                let mut ctrl_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("mp_kb_row", action))
                        .max_rect(controls_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                ctrl_ui.spacing_mut().item_spacing.x = sp::S;
                draw_keybind_row_controls(&mut ctrl_ui, action, keycap, state, actions);
            } else {
                let controls_w = (row_w * 0.48).clamp(156.0, 216.0).floor();
                let desc_w = (row_w - controls_w - sp::M).max(80.0);
                let label_galley =
                    ui.painter()
                        .layout(label.to_owned(), label_font, GLASS_TEXT, desc_w);
                let row_h = ctrl_h.max(label_galley.size().y).ceil();
                let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));
                let desc_rect = Rect::from_min_size(row_rect.min, Vec2::new(desc_w, row_h));
                let controls_rect = Rect::from_min_max(
                    Pos2::new(row_rect.right() - controls_w, row_rect.top()),
                    row_rect.max,
                );
                ui.painter().galley(
                    Pos2::new(
                        desc_rect.left(),
                        desc_rect.center().y - label_galley.size().y * 0.5,
                    ),
                    label_galley,
                    GLASS_TEXT,
                );
                let mut ctrl_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt(("mp_kb_row", action))
                        .max_rect(controls_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                );
                ctrl_ui.spacing_mut().item_spacing.x = sp::S;
                draw_keybind_row_controls(&mut ctrl_ui, action, keycap, state, actions);
            }
        });
}

fn draw_keybind_row_controls(
    ui: &mut egui::Ui,
    action: ShortcutAction,
    keycap: KeycapLayout,
    state: &mut EditorUiState,
    actions: &mut UiActions,
) {
    let lang = state.ui_lang;
    let (rect, resp) = ui.allocate_exact_size(keycap.size, Sense::click());
    let cr = CornerRadius::same(radius::CTRL);
    let (fill, stroke) = if keycap.is_capturing {
        (GLASS_ACCENT_TINT, Stroke::new(1.5, GLASS_ACCENT))
    } else if resp.hovered() {
        (GLASS_FILL_HOVER, Stroke::new(1.0, GLASS_HAIRLINE))
    } else {
        (GLASS_FILL_SUBTLE, Stroke::new(1.0, GLASS_HAIRLINE))
    };
    let painter = ui.painter();
    painter.rect_filled(rect, cr, fill);
    painter.rect_stroke(rect, cr, stroke, egui::StrokeKind::Inside);
    painter.galley(
        Pos2::new(
            rect.center().x - keycap.galley.size().x * 0.5,
            rect.center().y - keycap.galley.size().y * 0.5,
        ),
        keycap.galley,
        keycap.fg,
    );

    if resp.clicked() {
        state.capturing_keybind = if keycap.is_capturing {
            None
        } else {
            Some(action)
        };
    } else if resp.secondary_clicked() {
        state.capturing_keybind = None;
        actions
            .editor_commands
            .push(EditorUiCommand::ClearKeyBinding(action));
    }

    if !keycap.is_default
        && theme::icon_btn(
            ui,
            IconKind::Undo,
            ButtonTone::Ghost,
            true,
            lang.pick("기본값으로 복원", "Reset to default", "初期値に戻す"),
        )
        .clicked()
    {
        state.capturing_keybind = None;
        actions
            .editor_commands
            .push(EditorUiCommand::ResetKeyBinding(action));
    }
}

fn draw_options_section(
    ui: &mut egui::Ui,
    title: &str,
    badge: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(ui, None, title, |ui| {
            if let Some(badge_text) = badge {
                ui.label(
                    RichText::new(badge_text)
                        .small()
                        .monospace()
                        .color(GLASS_ACCENT),
                );
            }
        });
        ui.add_space(sp::S);
        add_contents(ui);
    });
    ui.add_space(sp::M);
}

fn draw_row_header(ui: &mut egui::Ui, label: &str, value_text: &str, enabled: bool) {
    let avail_w = ui.available_width().max(80.0);
    let label_color = if enabled { GLASS_TEXT } else { GLASS_DISABLED };
    let val_color = if enabled {
        GLASS_ACCENT
    } else {
        GLASS_DISABLED
    };

    let body_font = text_font(ui, TextStyle::Body);
    let mono_font = text_font(ui, TextStyle::Monospace);
    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), body_font, label_color);
    let val_galley = ui
        .painter()
        .layout_no_wrap(value_text.to_owned(), mono_font, val_color);

    if label_galley.size().x + val_galley.size().x + sp::XL <= avail_w {
        let row_h = label_galley.size().y.max(val_galley.size().y).ceil();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, row_h), Sense::hover());
        let painter = ui.painter();
        painter.galley(
            Pos2::new(rect.left(), rect.center().y - label_galley.size().y * 0.5),
            label_galley,
            label_color,
        );
        painter.galley(
            Pos2::new(
                (rect.right() - val_galley.size().x).max(rect.left()),
                rect.center().y - val_galley.size().y * 0.5,
            ),
            val_galley,
            val_color,
        );
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(label).strong().color(label_color));
            ui.label(
                RichText::new(value_text)
                    .monospace()
                    .strong()
                    .color(val_color),
            );
        });
    }
}

fn draw_stacked_slider(ui: &mut egui::Ui, value: &mut f32, spec: SliderSpec<'_>) -> bool {
    draw_row_header(ui, spec.label, &spec.value_text, spec.enabled);
    ui.add_space(3.0);
    let mut changed = false;
    ui.add_enabled_ui(spec.enabled, |ui| {
        let track_w = ui.available_width().max(80.0);
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = track_w;
            let mut resp = ui.add(
                egui::Slider::new(value, spec.min..=spec.max)
                    .step_by(spec.step)
                    .show_value(false),
            );
            if !spec.tooltip.is_empty() {
                resp = if spec.enabled {
                    resp.on_hover_text(spec.tooltip)
                } else {
                    resp.on_disabled_hover_text(spec.tooltip)
                };
            }
            changed = resp.changed();
        });
    });
    changed
}

fn draw_two_col_row(
    ui: &mut egui::Ui,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui),
) {
    let avail_w = ui.available_width().max(120.0);
    let gap = sp::XL;
    if avail_w < 300.0 {
        left(ui);
        right(ui);
        return;
    }
    let col_w = ((avail_w - gap) * 0.5).floor();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.set_max_width(col_w);
            left(ui);
        });
        ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.set_max_width(col_w);
            right(ui);
        });
    });
    ui.add_space(sp::XS);
}

fn measure_max_label_w(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let font = text_font(ui, TextStyle::Body);
    let max_w = labels
        .iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap((*label).to_owned(), font.clone(), GLASS_TEXT)
                .size()
                .x
        })
        .fold(0.0f32, f32::max);
    let cap = (ui.available_width() * 0.48).max(100.0);
    (max_w + sp::S).ceil().min(cap)
}

fn measure_toned_btn_width(ui: &egui::Ui, label: &str) -> f32 {
    let font = text_font(ui, TextStyle::Button);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, GLASS_TEXT)
        .size()
        .x;
    (text_w + sp::L * 2.0).ceil().max(theme::control_h(ui))
}

fn text_font(ui: &egui::Ui, style: TextStyle) -> FontId {
    ui.style()
        .text_styles
        .get(&style)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(DEFAULT_FONT_SIZE_PX))
}

fn sanitize_scale(val: f32) -> f32 {
    if val.is_finite() && val > 0.0 {
        val
    } else {
        1.0
    }
}

const fn windowed_label(lang: UiLanguage) -> &'static str {
    lang.pick("창 모드", "Windowed", "ウィンドウモード")
}

const fn borderless_label(lang: UiLanguage) -> &'static str {
    lang.pick(
        "가상 전체 화면 모드",
        "Borderless Windowed",
        "仮想フルスクリーンモード",
    )
}
