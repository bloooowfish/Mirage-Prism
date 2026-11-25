use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Order, Pos2, Rect,
    Response, RichText, Sense, Stroke, TextStyle, UiBuilder, Vec2,
};

use crate::i18n::UiLanguage;
use crate::renderer::camera::{Camera, HFOV_MAX_DEG, HFOV_MIN_DEG};
use crate::renderer::{GtaoQuality, RenderOptions, SsrQuality};
use crate::settings::WheelMode;
use crate::ui::panels::SyncUiLocks;
use crate::ui::{UiActions, WindowCommand};

use super::icons::{IconKind, paint_icon};
use super::{
    DEFAULT_FONT_SIZE_PX, EditorUiCommand, EditorUiContext, EditorUiState, FONT_SIZE_PRESETS,
    GLASS_ACCENT, GLASS_BORDER, GLASS_BTN_ACTIVE, GLASS_BTN_BG, GLASS_BTN_HOVER, GLASS_BTN_STROKE,
    GLASS_CARD_SELECTED, GLASS_DANGER, GLASS_INPUT_BG, GLASS_INPUT_STROKE, GLASS_MUTED,
    GLASS_SECTION_BG, GLASS_TEXT, MAX_FONT_SIZE_PX, MIN_FONT_SIZE_PX, OptionsTab, UI_SCALE_PRESETS,
    apply_font_size_to_context, clamp_font_size,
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

const MIN_MOVE_SPEED: f32 = 0.5;
const MAX_MOVE_SPEED: f32 = 40.0;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum PillTone {
    Standard,
    Primary,
    Danger,
}

struct PillSpec<'a> {
    text: &'a str,
    icon: Option<(IconKind, Color32)>,
    selected: bool,
    tone: PillTone,
    enabled: bool,
    tooltip: &'a str,
}

impl<'a> PillSpec<'a> {
    fn standard(text: &'a str, selected: bool) -> Self {
        Self {
            text,
            icon: None,
            selected,
            tone: PillTone::Standard,
            enabled: true,
            tooltip: "",
        }
    }

    fn with_icon(mut self, kind: IconKind, color: Color32) -> Self {
        self.icon = Some((kind, color));
        self
    }

    fn with_tone(mut self, tone: PillTone) -> Self {
        self.tone = tone;
        self
    }

    fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn with_tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = tooltip;
        self
    }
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
        return;
    }

    let screen = ctx.screen_rect();
    let max_w = (screen.width() - 36.0).max(320.0);
    let modal_w = max_w.clamp(460.0_f32.min(max_w), 640.0).round();
    let max_h = (screen.height() - 44.0).max(280.0);
    let modal_h = max_h.clamp(340.0_f32.min(max_h), 500.0).round();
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
        .backdrop_color(Color32::from_rgba_unmultiplied(4, 6, 10, 132))
        .frame(studio_modal_frame())
        .show(ctx, |ui| {
            super::apply_panel_compact_style(ui.style_mut(), state.font_size_px);
            let total_size = Vec2::new(modal_w, modal_h);
            ui.set_min_size(total_size);
            ui.set_max_size(total_size);

            let (outer_rect, _) = ui.allocate_exact_size(total_size, Sense::hover());
            let font_px = text_font(ui, TextStyle::Body).size;
            let header_h = (font_px * 1.9 + 14.0).round().clamp(38.0, 48.0);
            let footer_h = (font_px + 22.0).round().clamp(38.0, 48.0);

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

fn studio_modal_frame() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(14, 18, 27, 246))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(112, 168, 232, 74),
        ))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::same(0))
        .shadow(egui::epaint::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(120),
        })
}

fn draw_modal_header(ui: &mut egui::Ui, rect: Rect, state: &mut EditorUiState, lang: UiLanguage) {
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius {
            nw: 11,
            ne: 11,
            sw: 0,
            se: 0,
        },
        Color32::from_rgba_unmultiplied(20, 26, 39, 215),
    );
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0, GLASS_BORDER),
    );

    let font_px = text_font(ui, TextStyle::Body).size;
    let close_side = (font_px + 12.0).round().clamp(26.0, 34.0);
    let close_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 12.0 - close_side * 0.5, rect.center().y),
        Vec2::splat(close_side),
    );
    let close_resp = draw_header_close_button(
        ui,
        close_rect,
        lang.pick("닫기 (Esc)", "Close (Esc)", "閉じる (Esc)"),
    );
    if close_resp.clicked() {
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
        CornerRadius::same(6),
        Color32::from_rgba_unmultiplied(92, 178, 255, 24),
    );
    painter.rect_stroke(
        badge_rect,
        CornerRadius::same(6),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(92, 178, 255, 68)),
        egui::StrokeKind::Inside,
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

    let sub_left = text_left + title_galley.size().x + 8.0;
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

fn draw_header_close_button(ui: &mut egui::Ui, rect: Rect, tooltip: &str) -> Response {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    let (btn_rect, resp) = child.allocate_exact_size(rect.size(), Sense::click());
    let painter = child.painter();
    if resp.hovered() || resp.is_pointer_button_down_on() {
        let fill = if resp.is_pointer_button_down_on() {
            GLASS_BTN_ACTIVE
        } else {
            GLASS_BTN_HOVER
        };
        painter.rect_filled(btn_rect, CornerRadius::same(6), fill);
        painter.rect_stroke(
            btn_rect,
            CornerRadius::same(6),
            Stroke::new(1.0, GLASS_BTN_STROKE),
            egui::StrokeKind::Inside,
        );
    }
    let icon_side = (rect.width() * 0.48).clamp(11.0, 16.0);
    let icon_rect = Rect::from_center_size(btn_rect.center(), Vec2::splat(icon_side));
    let fg = if resp.hovered() {
        Color32::WHITE
    } else {
        GLASS_MUTED
    };
    paint_icon(painter, icon_rect, IconKind::Close, fg);
    resp.on_hover_text(tooltip)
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
        Color32::from_rgba_unmultiplied(9, 12, 19, 130),
    );
    painter.line_segment(
        [
            Pos2::new(divider_x, body_rect.top()),
            Pos2::new(divider_x, body_rect.bottom()),
        ],
        Stroke::new(1.0, GLASS_BORDER),
    );

    draw_sidebar_nav(ui, sidebar_rect, state, lang);

    let content_inner = content_rect.shrink2(Vec2::new(14.0, 12.0));
    let mut content_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(content_inner)
            .layout(Layout::top_down(Align::LEFT)),
    );
    content_ui.set_clip_rect(content_rect);
    let scroll_w = content_inner.width().max(180.0);

    egui::ScrollArea::vertical()
        .id_salt(("mp_options_body_scroll", tab_salt(state.options_tab)))
        .max_height(content_inner.height().max(80.0))
        .auto_shrink([false, false])
        .show(&mut content_ui, |ui| {
            let inner_w = (ui.available_width().min(scroll_w) - 8.0).max(140.0);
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
    let inner = sidebar_rect.shrink2(Vec2::new(8.0, 10.0));
    let mut sb_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::LEFT)),
    );
    sb_ui.set_clip_rect(sidebar_rect);
    sb_ui.spacing_mut().item_spacing.y = 4.0;
    for tab in OptionsTab::ALL {
        let selected = state.options_tab == tab;
        if draw_sidebar_tab_button(&mut sb_ui, tab, selected, lang).clicked() {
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
    let text_left_off = 14.0 + icon_side + 8.0;
    let text_wrap_w = (full_w - text_left_off - 8.0).max(40.0);

    let label_text = tab.label_for(lang);
    let galley = ui
        .painter()
        .layout(label_text.to_owned(), font, GLASS_TEXT, text_wrap_w);
    let btn_h = (galley.size().y + 12.0).round().max(30.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(full_w, btn_h), Sense::click());

    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(7), GLASS_CARD_SELECTED);
        painter.rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.0, GLASS_ACCENT.gamma_multiply(0.55)),
            egui::StrokeKind::Inside,
        );
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 3.0, rect.top() + 7.0),
            Pos2::new(rect.left() + 6.0, rect.bottom() - 7.0),
        );
        painter.rect_filled(bar, CornerRadius::same(2), GLASS_ACCENT);
    } else if resp.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(7),
            GLASS_BTN_HOVER.gamma_multiply(0.55),
        );
        painter.rect_stroke(
            rect,
            CornerRadius::same(7),
            Stroke::new(1.0, GLASS_BORDER),
            egui::StrokeKind::Inside,
        );
    }

    let icon_center = Pos2::new(rect.left() + 14.0 + icon_side * 0.5, rect.center().y);
    let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(icon_side));
    let icon_color = if selected {
        GLASS_ACCENT
    } else if resp.hovered() {
        GLASS_TEXT
    } else {
        GLASS_MUTED
    };
    paint_icon(painter, icon_rect, tab_icon(tab), icon_color);

    let text_color = if selected {
        Color32::WHITE
    } else if resp.hovered() {
        GLASS_TEXT
    } else {
        GLASS_TEXT.gamma_multiply(0.86)
    };
    let text_pos = Pos2::new(
        rect.left() + text_left_off,
        rect.center().y - galley.size().y * 0.5,
    );
    painter
        .with_clip_rect(rect.shrink2(Vec2::new(4.0, 2.0)))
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
            sw: 11,
            se: 11,
        },
        Color32::from_rgba_unmultiplied(10, 13, 20, 195),
    );
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.top()),
            Pos2::new(rect.right(), rect.top()),
        ],
        Stroke::new(1.0, GLASS_BORDER),
    );

    let reset_text = lang.pick("기본값 복원", "Reset Defaults", "デフォルトに戻す");
    let autosave_text = lang.pick(
        "설정은 자동 저장됩니다",
        "Settings auto-save",
        "設定は自動保存されます",
    );
    let exit_text = lang.pick("앱 종료", "Exit App", "アプリ終了");
    let close_text = lang.pick("닫기", "Close", "閉じる");

    let inner = rect.shrink2(Vec2::new(14.0, 0.0));
    let mut footer_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    footer_ui.set_clip_rect(rect);

    let btn_h = (text_font(&footer_ui, TextStyle::Button).size + 10.0)
        .round()
        .clamp(24.0, 32.0);
    let reset_w = measure_pill_width(&footer_ui, reset_text, true);
    let exit_w = measure_pill_width(&footer_ui, exit_text, false);
    let close_w = measure_pill_width(&footer_ui, close_text, false).max(68.0);
    let small_font = text_font(&footer_ui, TextStyle::Small);
    let autosave_galley =
        footer_ui
            .painter()
            .layout_no_wrap(autosave_text.to_owned(), small_font, GLASS_MUTED);
    let autosave_w = 14.0 + 4.0 + autosave_galley.size().x;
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
        footer_ui.add_space(10.0);
    }

    let reset_tip = lang.pick(
        "즐겨찾기를 제외한 모든 설정을 기본값으로 되돌립니다",
        "Restore all settings to defaults (keeps favorites)",
        "お気に入り以外の全設定を初期値に戻します",
    );
    if draw_pill_button(
        &mut footer_ui,
        Vec2::new(reset_w, btn_h),
        PillSpec::standard(reset_text, false)
            .with_icon(IconKind::Undo, GLASS_MUTED)
            .with_tooltip(reset_tip),
    )
    .clicked()
    {
        actions
            .editor_commands
            .push(EditorUiCommand::ResetAppSettings);
    }

    footer_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if draw_pill_button(
            ui,
            Vec2::new(close_w, btn_h),
            PillSpec::standard(close_text, false).with_tone(PillTone::Primary),
        )
        .clicked()
        {
            state.options_modal_open = false;
        }
        ui.add_space(6.0);
        if draw_pill_button(
            ui,
            Vec2::new(exit_w, btn_h),
            PillSpec::standard(exit_text, false).with_tone(PillTone::Danger),
        )
        .clicked()
        {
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

    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(24, 34, 52, 165))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(92, 178, 255, 48),
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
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
    ui.add_space(8.0);
}

fn draw_status_badge(ui: &mut egui::Ui, text: &str, accent: bool) {
    let font = text_font(ui, TextStyle::Small);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, GLASS_TEXT);
    let size = Vec2::new(galley.size().x + 14.0, (galley.size().y + 6.0).max(20.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let (bg, border, fg) = if accent {
        (
            GLASS_CARD_SELECTED,
            GLASS_ACCENT.gamma_multiply(0.75),
            Color32::WHITE,
        )
    } else {
        (GLASS_BTN_BG, GLASS_BTN_STROKE, GLASS_TEXT)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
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
    section_card(
        ui,
        lang.pick(
            "화면 모드 · 해상도",
            "Display Mode & Resolution",
            "表示モード・解像度",
        ),
        None,
        |ui| {
            let mut borderless = display.is_borderless;
            let modes = [
                (false, windowed_label(lang)),
                (true, borderless_label(lang)),
            ];
            if draw_segmented_control(ui, &mut borderless, &modes, true)
                && borderless != display.is_borderless
            {
                actions.window_cmd = Some(WindowCommand::SetBorderlessFullscreen(borderless));
            }

            ui.add_space(8.0);
            ui.label(
                RichText::new(lang.pick(
                    "해상도 프리셋 (창 모드)",
                    "Resolution Presets (Windowed)",
                    "解像度プリセット (ウィンドウ)",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            ui.add_space(4.0);
            draw_resolution_preset_grid(ui, display, actions);

            ui.add_space(8.0);
            ui.label(
                RichText::new(lang.pick(
                    "창 비율 맞춤",
                    "Fit Window Aspect",
                    "ウィンドウ比率に合わせる",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            ui.add_space(4.0);
            let avail_w = ui.available_width().max(120.0);
            let gap = 6.0;
            let btn_h = (text_font(ui, TextStyle::Button).size + 10.0)
                .round()
                .max(26.0);
            let col_w = ((avail_w - gap * 2.0) / 3.0).floor().max(52.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (label, aspect) in ASPECT_PRESETS {
                    if draw_pill_button(
                        ui,
                        Vec2::new(col_w, btn_h),
                        PillSpec::standard(label, false),
                    )
                    .clicked()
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
    let avail_w = ui.available_width().max(140.0);
    let gap = 6.0;
    let btn_h = (text_font(ui, TextStyle::Button).size + 8.0)
        .round()
        .max(22.0);
    let widest = measure_pill_width(ui, "3840×2160", false);
    let cols = if widest * 3.0 + gap * 2.0 <= avail_w {
        3usize
    } else {
        2usize
    };
    let col_w = ((avail_w - gap * (cols - 1) as f32) / cols as f32)
        .floor()
        .max(64.0);

    for row in RESOLUTION_PRESETS.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &(w, h, label) in row {
                let active = !display.is_borderless && display.width == w && display.height == h;
                if draw_pill_button(
                    ui,
                    Vec2::new(col_w, btn_h),
                    PillSpec::standard(label, active),
                )
                .clicked()
                {
                    actions.window_cmd = Some(WindowCommand::SetWindowedResolution(w, h));
                }
            }
        });
        ui.add_space(4.0);
    }
}

fn draw_framerate_card(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>, lang: UiLanguage) {
    let unlimited = lang.pick("무제한", "Unlimited", "無制限");
    let current_badge = if args.options.max_fps == 0 {
        unlimited.to_owned()
    } else {
        format!("{} FPS", args.options.max_fps)
    };
    section_card(
        ui,
        lang.pick(
            "프레임 레이트 (FPS)",
            "Frame Rate (FPS)",
            "フレームレート (FPS)",
        ),
        Some(&current_badge),
        |ui| {
            let presets = [
                (30u32, "30"),
                (60, "60"),
                (120, "120"),
                (144, "144"),
                (0, unlimited),
            ];
            draw_segmented_control(ui, &mut args.options.max_fps, &presets, true);
            ui.add_space(8.0);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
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
                    apply_recessed_input_visuals(ui);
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
            ui.add_space(4.0);
            ui.checkbox(
                args.limit_inactive_fps,
                lang.pick(
                    "비활성 15 FPS 제한",
                    "Limit to 15 FPS when unfocused",
                    "非アクティブ時 15 FPS 制限",
                ),
            );
        },
    );
}

fn draw_graphics_tab(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>, lang: UiLanguage) {
    draw_render_passes_card(ui, args.options, args.locks, lang);
    draw_quality_card(ui, args.options, lang);
    draw_effects_card(ui, args.options, lang);
    draw_advanced_graphics_card(ui, args.options, lang);
}

fn draw_render_passes_card(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locks: SyncUiLocks,
    lang: UiLanguage,
) {
    section_card(
        ui,
        lang.pick("렌더 패스", "Render Passes", "レンダーパス"),
        None,
        |ui| {
            draw_two_col_row(
                ui,
                |ui| {
                    ui.checkbox(
                        &mut options.show_furniture,
                        lang.pick("가구", "Furniture", "家具"),
                    );
                },
                |ui| {
                    ui.checkbox(
                        &mut options.enable_point_lights,
                        lang.pick("로컬 광원", "Local Lights", "ローカル光源"),
                    );
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    ui.checkbox(
                        &mut options.enable_omni_shadows,
                        lang.pick("로컬 그림자", "Local Shadows", "ローカル影"),
                    );
                },
                |ui| {
                    ui.checkbox(
                        &mut options.enable_shadows,
                        lang.pick("방향성 그림자", "Directional Shadows", "太陽光・影"),
                    );
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    ui.checkbox(
                        &mut options.enable_gtao,
                        lang.pick(
                            "주변광 차폐 (AO)",
                            "Ambient Occlusion (AO)",
                            "環境遮蔽 (AO)",
                        ),
                    );
                },
                |ui| {
                    ui.checkbox(&mut options.enable_taa, "TAA");
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    ui.checkbox(&mut options.enable_fxaa, "FXAA");
                },
                |ui| {
                    ui.checkbox(
                        &mut options.enable_bloom,
                        lang.pick("Bloom", "Bloom", "ブルーム"),
                    );
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    ui.add_enabled_ui(!locks.housing_ssao, |ui| {
                        ui.checkbox(
                            &mut options.enable_housing_ssao,
                            lang.pick("가구 음영 (SSAO)", "Housing SSAO", "家具陰影 (SSAO)"),
                        );
                    });
                },
                |ui| {
                    ui.checkbox(
                        &mut options.enable_vignette,
                        lang.pick("비네팅", "Vignette", "ビネット"),
                    );
                },
            );
        },
    );
}

fn draw_quality_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    section_card(ui, lang.pick("품질", "Quality", "品質"), None, |ui| {
        ui.label(
            RichText::new(lang.pick(
                "주변광 차폐 품질",
                "Ambient Occlusion Quality",
                "環境遮蔽品質",
            ))
            .small()
            .color(GLASS_MUTED),
        );
        ui.add_space(4.0);
        let gtao_items = [(GtaoQuality::High, "High"), (GtaoQuality::Medium, "Medium")];
        draw_segmented_control(
            ui,
            &mut options.gtao_quality,
            &gtao_items,
            options.enable_gtao,
        );

        ui.add_space(8.0);
        ui.label(
            RichText::new(lang.pick(
                "반사 품질 (SSR)",
                "Reflection Quality (SSR)",
                "反射品質 (SSR)",
            ))
            .small()
            .color(GLASS_MUTED),
        );
        ui.add_space(4.0);
        let ssr_items = [
            (SsrQuality::Off, "Off"),
            (SsrQuality::Low, "Low"),
            (SsrQuality::High, "High"),
        ];
        draw_segmented_control(ui, &mut options.ssr_quality, &ssr_items, true);
    });
}

fn draw_effects_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    section_card(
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
                        lang.pick("가구 이펙트 (VFX)", "Furniture VFX", "家具エフェクト (VFX)"),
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
    Frame::new()
        .fill(GLASS_SECTION_BG)
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 16),
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::CollapsingHeader::new(
                RichText::new(lang.pick(
                    "고급 표시 옵션",
                    "Advanced Display Options",
                    "高度な表示オプション",
                ))
                .strong()
                .color(GLASS_TEXT),
            )
            .id_salt("mp_opt_advanced_graphics")
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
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
                ui.add_space(6.0);
                draw_labeled_combo_row(
                    ui,
                    lang.pick("렌더 확인 뷰", "Render Debug View", "レンダー確認ビュー"),
                    |ui, combo_w| {
                        let current = debug_view_label(options.debug_mode, lang);
                        egui::ComboBox::from_id_salt("mp_opt_debug_view")
                            .width(combo_w)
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
                    },
                );
            });
        });
    ui.add_space(8.0);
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
    draw_scale_and_font_card(ui, state, data, args, lang);
    draw_placement_validation_card(ui, data, args.actions, lang);
}

fn draw_placement_validation_card(
    ui: &mut egui::Ui,
    data: &EditorUiContext<'_>,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    section_card(
        ui,
        lang.pick("배치 검증", "Placement Rules", "配置ルール検証"),
        None,
        |ui| {
            let mut show_highlights = data.show_validation_highlights;
            if ui
                .checkbox(
                    &mut show_highlights,
                    lang.pick(
                        "뷰포트 배치 규칙 위반 강조",
                        "Highlight placement violations in viewport",
                        "ビューポートで配置ルール違反を強調表示",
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

            ui.add_space(6.0);
            let mut strict_vanilla = data.strict_vanilla_validation;
            if ui
                .checkbox(
                    &mut strict_vanilla,
                    lang.pick(
                        "바닐라 엄격 배치 규칙 포함 (부양·벽뚫기 제외)",
                        "Strict vanilla placement rules (no floating/wall-clip)",
                        "バニラ厳格配置ルールを含める (浮かせ・壁抜け除外)",
                    ),
                )
                .changed()
            {
                actions
                    .editor_commands
                    .push(EditorUiCommand::SetStrictVanillaValidation(strict_vanilla));
            }

            ui.add_space(6.0);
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

            ui.add_space(6.0);
            Frame::new()
                .fill(GLASS_INPUT_BG)
                .stroke(Stroke::new(1.0, GLASS_INPUT_STROKE))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(9, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(lang.pick(
                                "기본 모드에서는 부양 및 벽뚫기 배치를 유효한 배치로 허용합니다. 바닐라 엄격 규칙을 켜면 일반 배치 면이 없거나 벽 간섭이 있는 가구도 경고로 표시합니다.",
                                "By default, floating and wall-clipping placements are treated as valid. Enable strict vanilla rules to also warn when items lack a standard placement surface or clip into walls.",
                                "通常モードでは浮かせ・壁抜け配置を有効として扱います。バニラ厳格ルールを有効にすると、通常の配置面がない家具や壁干渉のある家具も警告表示されます。",
                            ))
                            .small()
                            .color(GLASS_MUTED),
                        )
                        .wrap(),
                    );
                });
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
    section_card(ui, lang.pick("언어", "Language", "言語"), None, |ui| {
        draw_labeled_combo_row(
            ui,
            lang.pick(
                "인터페이스 언어",
                "Interface Language",
                "インターフェース言語",
            ),
            |ui, combo_w| {
                let mut selected_ui = state.ui_lang;
                let mut changed = false;
                egui::ComboBox::from_id_salt("mp_opt_ui_lang")
                    .width(combo_w)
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
            },
        );

        ui.add_space(8.0);
        draw_labeled_combo_row(
            ui,
            lang.pick("게임 데이터 언어", "Game Data Language", "ゲームデータ言語"),
            |ui, combo_w| {
                if let Some(catalog) = data.catalog
                    && !catalog.available_langs.is_empty()
                {
                    let mut selected_game = catalog.active_lang;
                    let mut changed = false;
                    egui::ComboBox::from_id_salt("mp_opt_catalog_lang")
                        .width(combo_w)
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
                    ui.add(
                        egui::Label::new(
                            RichText::new(lang.pick(
                                "클라이언트 언어 목록을 불러오는 중...",
                                "Loading client languages...",
                                "クライアント言語を読み込み中...",
                            ))
                            .small()
                            .color(GLASS_MUTED),
                        )
                        .wrap(),
                    );
                }
            },
        );

        ui.add_space(8.0);
        Frame::new()
            .fill(GLASS_INPUT_BG)
            .stroke(Stroke::new(1.0, GLASS_INPUT_STROKE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(9, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(lang.pick(
                            "인터페이스 언어와 FFXIV 가구·염료 데이터 언어는 독립적으로 동작합니다. 첫 실행 시 OS 언어를 자동 감지하며, 게임 클라이언트에 해당 언어가 없으면 영어로 표시됩니다.",
                            "Interface language and FFXIV item/dye language are independent. First launch detects your OS language; game data falls back to English if unavailable in your client.",
                            "インターフェース言語とFFXIV家具・染料データ言語は独立して設定されます。初回起動時はOS言語を自動検出し、クライアントに該当言語がない場合は英語で表示されます。",
                        ))
                        .small()
                        .color(GLASS_MUTED),
                    )
                    .wrap(),
                );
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

    section_card(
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

            ui.add_space(6.0);
            let btn_h = (text_font(ui, TextStyle::Button).size + 9.0)
                .round()
                .max(25.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                for preset in FONT_SIZE_PRESETS {
                    let label = format!("{preset:.0}px");
                    let selected = (next_px - preset).abs() < 0.25;
                    let w = measure_pill_width(ui, &label, false).max(50.0);
                    if draw_pill_button(
                        ui,
                        Vec2::new(w, btn_h),
                        PillSpec::standard(&label, selected),
                    )
                    .clicked()
                    {
                        next_px = preset;
                        font_changed = true;
                    }
                }
            });
            if font_changed {
                state.set_font_size_px(next_px);
                apply_font_size_to_context(ui.ctx(), state.font_size_px);
            }

            ui.add_space(10.0);
            draw_row_header(
                ui,
                lang.pick("UI 배율", "UI Scale", "UI倍率"),
                &format!("{:.0}%", effective_ppp * 100.0),
                true,
            );
            ui.add_space(4.0);
            let auto_lbl = lang.pick("자동", "Auto", "自動");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                for (val, preset_label) in UI_SCALE_PRESETS {
                    let selected = match (state.ui_scale_override, val) {
                        (None, None) => true,
                        (Some(a), Some(b)) => (a - b).abs() < 0.01,
                        _ => false,
                    };
                    let dynamic_label = if val.is_none() {
                        format!("{auto_lbl} ({:.0}%)", effective_ppp * 100.0)
                    } else {
                        preset_label.to_owned()
                    };
                    let w = measure_pill_width(ui, &dynamic_label, false).max(56.0);
                    if draw_pill_button(
                        ui,
                        Vec2::new(w, btn_h),
                        PillSpec::standard(&dynamic_label, selected),
                    )
                    .clicked()
                    {
                        state.ui_scale_override = val;
                        args.actions
                            .editor_commands
                            .push(EditorUiCommand::SetUiScale(val));
                    }
                }
            });

            ui.add_space(6.0);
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
    draw_keybind_reference_card(ui, *args.wheel_mode, lang);
}

fn draw_camera_settings_card(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    section_card(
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
                    min: MIN_MOVE_SPEED,
                    max: MAX_MOVE_SPEED,
                    step: 0.5,
                    enabled: true,
                    tooltip: "",
                },
            );

            ui.add_space(10.0);
            ui.label(
                RichText::new(lang.pick(
                    "마우스 휠 동작",
                    "Mouse Wheel Action",
                    "マウスホイール動作",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            ui.add_space(4.0);
            let mut next_wheel = *args.wheel_mode;
            let wheel_choices = [
                (
                    WheelMode::FlySpeed,
                    lang.pick("이동 속도 조절", "Adjust Move Speed", "移動速度を調整"),
                ),
                (
                    WheelMode::Dolly,
                    lang.pick(
                        "카메라 앞뒤 이동",
                        "Move Camera Forward/Back",
                        "カメラ前後移動",
                    ),
                ),
            ];
            if draw_segmented_control(ui, &mut next_wheel, &wheel_choices, true)
                && next_wheel != *args.wheel_mode
            {
                *args.wheel_mode = next_wheel;
                state.wheel_mode = next_wheel;
                args.actions
                    .editor_commands
                    .push(EditorUiCommand::SetWheelMode(next_wheel));
            }
            ui.add_space(4.0);
            ui.add(
            egui::Label::new(
                RichText::new(lang.pick(
                    "Alt + 휠은 항상 카메라 앞뒤 이동(배치 고스트 중에는 높이 조절)으로 동작합니다.",
                    "Alt + Wheel always dollies the camera (or adjusts height during ghost placement).",
                    "Alt + ホイールは常にカメラ前後移動（仮配置中は高さ調整）として動作します。",
                ))
                .small()
                .color(GLASS_MUTED),
            )
            .wrap(),
        );

            ui.add_space(10.0);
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

    ui.add_space(6.0);
    let btn_h = (text_font(ui, TextStyle::Button).size + 9.0)
        .round()
        .max(25.0);
    let retail_tip = lang.pick(
        "FFXIV 기본값 (0.78 rad, 16:9 수평 72.3°)",
        "FFXIV default (0.78 rad, 72.3° horizontal 16:9)",
        "FFXIV初期値 (0.78 rad, 16:9水平 72.3°)",
    );
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        let ffxiv_w = measure_pill_width(ui, "FFXIV", false).max(54.0);
        if draw_pill_button(
            ui,
            Vec2::new(ffxiv_w, btn_h),
            PillSpec::standard("FFXIV", retail_default_fov)
                .with_enabled(fov_enabled)
                .with_tooltip(retail_tip),
        )
        .clicked()
        {
            camera.reset_retail_fov();
        }
        for (val, label) in FOV_PRESETS {
            let selected = !retail_default_fov && (camera.hfov_deg() - val).abs() < 0.25;
            let w = measure_pill_width(ui, label, false).max(46.0);
            if draw_pill_button(
                ui,
                Vec2::new(w, btn_h),
                PillSpec::standard(label, selected).with_enabled(fov_enabled),
            )
            .clicked()
            {
                camera.set_hfov_deg(val);
            }
        }
    });
}

fn keybind_rows(
    wheel_mode: WheelMode,
    lang: UiLanguage,
) -> [(&'static [&'static str], &'static str); 10] {
    let wheel_desc = match wheel_mode {
        WheelMode::FlySpeed => lang.pick(
            "카메라 이동 속도 조절 (Alt+휠 앞뒤 이동)",
            "Adjust camera move speed (Alt+Wheel dolly)",
            "カメラ移動速度を調整 (Alt+ホイール前後移動)",
        ),
        WheelMode::Dolly => lang.pick(
            "카메라 앞뒤 이동 (우클릭 중에는 속도 조절)",
            "Dolly camera forward/back (speed while right-dragging)",
            "カメラ前後移動 (右ドラッグ中は速度調整)",
        ),
    };
    let rmb_keys: &'static [&'static str] = match lang {
        UiLanguage::Ko => &["우클릭 드래그"],
        UiLanguage::En => &["Right-Drag"],
        UiLanguage::Ja => &["右ドラッグ"],
    };
    let wheel_keys: &'static [&'static str] = match lang {
        UiLanguage::Ko => &["마우스 휠"],
        UiLanguage::En => &["Mouse Wheel"],
        UiLanguage::Ja => &["マウスホイール"],
    };
    [
        (
            &["WASD", "QE", "Space", "C"],
            lang.pick(
                "카메라 이동 · 상하 비행",
                "Camera flight & vertical move",
                "カメラ移動・上下飛行",
            ),
        ),
        (
            &["Shift"],
            lang.pick(
                "유지 시 카메라 3× 가속 (스프린트)",
                "Hold for 3× camera sprint speed",
                "長押しでカメラ3倍加速",
            ),
        ),
        (
            rmb_keys,
            lang.pick(
                "시점 회전 (Alt+좌클릭 궤도 · 중클릭 패닝)",
                "Free look (Alt+LMB orbit · MMB pan)",
                "視点回転 (Alt+左ドラッグ旋回・中ドラッグ移動)",
            ),
        ),
        (wheel_keys, wheel_desc),
        (
            &["1"],
            lang.pick(
                "통합 이동·회전 기즈모 표시/숨기기",
                "Toggle unified move/rotate gizmo",
                "統合移動・回転ギズモの表示切替",
            ),
        ),
        (
            &["R", "Shift+R"],
            lang.pick(
                "선택 가구 · 배치 고스트 회전",
                "Rotate selection or placement ghost",
                "選択家具・仮配置の回転",
            ),
        ),
        (
            &["Tab"],
            lang.pick(
                "HUD 숨기기 / 복귀",
                "Toggle HUD visibility",
                "HUD表示の切り替え",
            ),
        ),
        (
            &["F11", "Alt+Enter"],
            lang.pick(
                "테두리 없는 창모드 전환",
                "Toggle Borderless Windowed",
                "ボーダーレスウィンドウ切替",
            ),
        ),
        (
            &["F12"],
            lang.pick(
                "PNG 스크린샷 캡처",
                "Capture PNG screenshot",
                "PNGスクリーンショット撮影",
            ),
        ),
        (
            &["Esc"],
            lang.pick(
                "메뉴 · 선택 취소 / 종료 확인",
                "Dismiss modal/selection or confirm exit",
                "メニュー・選択解除 / 終了確認",
            ),
        ),
    ]
}

fn draw_keybind_reference_card(ui: &mut egui::Ui, wheel_mode: WheelMode, lang: UiLanguage) {
    let rows = keybind_rows(wheel_mode, lang);

    section_card(
        ui,
        lang.pick("조작 단축키", "Shortcuts", "操作ショートカット"),
        None,
        |ui| {
            for (idx, (keys, desc)) in rows.into_iter().enumerate() {
                let row_fill = if idx % 2 == 1 {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 7)
                } else {
                    Color32::TRANSPARENT
                };
                Frame::new()
                    .fill(row_fill)
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::symmetric(6, 5))
                    .show(ui, |ui| {
                        let row_w = ui.available_width().max(150.0);
                        ui.set_width(row_w);
                        if row_w < 320.0 {
                            draw_keycap_group(ui, keys);
                            ui.add_space(2.0);
                            ui.add(egui::Label::new(RichText::new(desc).color(GLASS_TEXT)).wrap());
                        } else {
                            let gap = 10.0;
                            let key_col_w = (row_w * 0.40).clamp(116.0, 188.0).floor();
                            let desc_col_w = (row_w - key_col_w - gap).max(100.0);
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                ui.allocate_ui_with_layout(
                                    Vec2::new(key_col_w, 0.0),
                                    Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.set_max_width(key_col_w);
                                        draw_keycap_group(ui, keys);
                                    },
                                );
                                ui.allocate_ui_with_layout(
                                    Vec2::new(desc_col_w, 0.0),
                                    Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.set_max_width(desc_col_w);
                                        ui.add(
                                            egui::Label::new(RichText::new(desc).color(GLASS_TEXT))
                                                .wrap(),
                                        );
                                    },
                                );
                            });
                        }
                    });
            }
        },
    );
}

fn draw_keycap_group(ui: &mut egui::Ui, keys: &[&str]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for &key in keys {
            draw_keycap_badge(ui, key);
        }
    });
}

fn draw_keycap_badge(ui: &mut egui::Ui, text: &str) {
    let font = text_font(ui, TextStyle::Monospace);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, GLASS_ACCENT);
    let size = Vec2::new(
        (galley.size().x + 12.0).ceil(),
        (galley.size().y + 5.0).round().max(20.0),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(4), GLASS_INPUT_BG);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, GLASS_BTN_STROKE),
        egui::StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        GLASS_ACCENT,
    );
}

fn section_card(
    ui: &mut egui::Ui,
    title: &str,
    badge: Option<&str>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    Frame::new()
        .fill(GLASS_SECTION_BG)
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 16),
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(badge_text) = badge {
                draw_row_header(ui, title, badge_text, true);
            } else {
                ui.label(RichText::new(title).strong().color(GLASS_TEXT));
            }
            ui.add_space(5.0);
            add_contents(ui);
        });
    ui.add_space(6.0);
}

fn draw_row_header(ui: &mut egui::Ui, label: &str, value_text: &str, enabled: bool) {
    let avail_w = ui.available_width().max(80.0);
    let label_color = if enabled {
        GLASS_TEXT
    } else {
        GLASS_MUTED.gamma_multiply(0.65)
    };
    let val_color = if enabled { GLASS_ACCENT } else { GLASS_MUTED };

    let body_font = text_font(ui, TextStyle::Body);
    let mono_font = text_font(ui, TextStyle::Monospace);
    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), body_font, label_color);
    let val_galley = ui
        .painter()
        .layout_no_wrap(value_text.to_owned(), mono_font, val_color);

    if label_galley.size().x + val_galley.size().x + 12.0 <= avail_w {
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
    let gap = 12.0;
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
    ui.add_space(2.0);
}

fn draw_labeled_combo_row(
    ui: &mut egui::Ui,
    label: &str,
    add_combo: impl FnOnce(&mut egui::Ui, f32),
) {
    let avail_w = ui.available_width().max(140.0);
    let font = text_font(ui, TextStyle::Body);
    let label_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, GLASS_TEXT)
        .size()
        .x;
    let gap = 10.0;
    let min_combo_w = 156.0f32;
    if label_w + min_combo_w + gap + 6.0 <= avail_w {
        let combo_w = (avail_w - label_w - gap - 6.0)
            .clamp(min_combo_w, 230.0)
            .floor();
        let left_w = (avail_w - combo_w - gap).max(label_w).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.label(RichText::new(label).color(GLASS_TEXT));
                },
            );
            ui.allocate_ui_with_layout(
                Vec2::new(combo_w, 0.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.set_max_width(combo_w);
                    add_combo(ui, combo_w);
                },
            );
        });
    } else {
        ui.label(RichText::new(label).color(GLASS_TEXT));
        ui.add_space(3.0);
        let combo_w = avail_w.clamp(120.0, 260.0);
        add_combo(ui, combo_w);
    }
}

fn draw_segmented_control<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    value: &mut T,
    items: &[(T, &str)],
    enabled: bool,
) -> bool {
    if items.is_empty() {
        return false;
    }
    let avail_w = ui.available_width().max(100.0);
    let inner_w = (avail_w - 6.0).max(80.0);
    let gap = 4.0;
    let btn_h = (text_font(ui, TextStyle::Button).size + 8.0)
        .round()
        .max(22.0);
    let min_widths: Vec<f32> = items
        .iter()
        .map(|&(_, label)| measure_pill_width(ui, label, false))
        .collect();
    let max_item_w = min_widths.iter().copied().fold(0.0f32, f32::max);
    let seg_w = ((inner_w - gap * (items.len() - 1) as f32) / items.len() as f32).floor();
    let fits_single_row = seg_w >= max_item_w;

    let mut changed = false;
    Frame::new()
        .fill(GLASS_INPUT_BG)
        .stroke(Stroke::new(1.0, GLASS_INPUT_STROKE))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            if fits_single_row {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for &(item_val, label) in items {
                        let selected = *value == item_val;
                        if draw_segment_cell(ui, Vec2::new(seg_w, btn_h), label, selected, enabled)
                            .clicked()
                            && !selected
                        {
                            *value = item_val;
                            changed = true;
                        }
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for (&(item_val, label), &w) in items.iter().zip(min_widths.iter()) {
                        let selected = *value == item_val;
                        let cell_w = w.min(inner_w);
                        if draw_segment_cell(ui, Vec2::new(cell_w, btn_h), label, selected, enabled)
                            .clicked()
                            && !selected
                        {
                            *value = item_val;
                            changed = true;
                        }
                    }
                });
            }
        });
    changed
}

fn draw_segment_cell(
    ui: &mut egui::Ui,
    size: Vec2,
    text: &str,
    selected: bool,
    enabled: bool,
) -> Response {
    let active = enabled && ui.is_enabled();
    let sense = if active {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let (bg, border, fg) = if !active {
        let fill = if selected {
            GLASS_CARD_SELECTED.gamma_multiply(0.45)
        } else {
            Color32::TRANSPARENT
        };
        (fill, Color32::TRANSPARENT, GLASS_MUTED.gamma_multiply(0.55))
    } else if selected {
        (GLASS_CARD_SELECTED, GLASS_ACCENT, Color32::WHITE)
    } else if resp.is_pointer_button_down_on() {
        (GLASS_BTN_ACTIVE, GLASS_BTN_STROKE, Color32::WHITE)
    } else if resp.hovered() {
        (
            GLASS_BTN_HOVER.gamma_multiply(0.75),
            GLASS_BORDER,
            Color32::WHITE,
        )
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, GLASS_TEXT)
    };

    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(5), bg);
    }
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
    }
    let font = text_font(ui, TextStyle::Button);
    let galley = painter.layout_no_wrap(text.to_owned(), font, fg);
    let pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter
        .with_clip_rect(rect.shrink2(Vec2::new(3.0, 1.0)))
        .galley(pos, galley, fg);
    resp
}

fn measure_pill_width(ui: &egui::Ui, text: &str, has_icon: bool) -> f32 {
    let font = text_font(ui, TextStyle::Button);
    let text_w = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), GLASS_TEXT)
        .size()
        .x;
    let icon_w = if has_icon {
        (font.size * 0.88).clamp(11.0, 16.0) + 6.0
    } else {
        0.0
    };
    (text_w + icon_w + 18.0).ceil()
}

fn draw_pill_button(ui: &mut egui::Ui, size: Vec2, spec: PillSpec<'_>) -> Response {
    let enabled = spec.enabled && ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let (bg, border, fg) = pill_colors(
        spec.tone,
        spec.selected,
        enabled,
        resp.hovered(),
        resp.is_pointer_button_down_on(),
    );

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let font = text_font(ui, TextStyle::Button);
    let galley = painter.layout_no_wrap(spec.text.to_owned(), font.clone(), fg);
    let inner = rect.shrink2(Vec2::new(6.0, 1.0));
    if let Some((kind, icon_col)) = spec.icon {
        let icon_side = (font.size * 0.88).clamp(11.0, 16.0);
        let gap = 5.0;
        let content_w = icon_side + gap + galley.size().x;
        let start_x = if content_w <= inner.width() {
            inner.center().x - content_w * 0.5
        } else {
            inner.left()
        };
        let icon_rect = Rect::from_center_size(
            Pos2::new(start_x + icon_side * 0.5, rect.center().y),
            Vec2::splat(icon_side),
        );
        let fg_icon = if enabled {
            if resp.hovered() { fg } else { icon_col }
        } else {
            icon_col.gamma_multiply(0.4)
        };
        paint_icon(painter, icon_rect, kind, fg_icon);
        painter.with_clip_rect(inner).galley(
            Pos2::new(
                start_x + icon_side + gap,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            fg,
        );
    } else {
        let text_x = if galley.size().x <= inner.width() {
            inner.center().x - galley.size().x * 0.5
        } else {
            inner.left()
        };
        painter.with_clip_rect(inner).galley(
            Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }

    if spec.tooltip.is_empty() {
        resp
    } else if enabled {
        resp.on_hover_text(spec.tooltip)
    } else {
        resp.on_disabled_hover_text(spec.tooltip)
    }
}

fn pill_colors(
    tone: PillTone,
    selected: bool,
    enabled: bool,
    hovered: bool,
    pressed: bool,
) -> (Color32, Color32, Color32) {
    if !enabled {
        return (
            Color32::from_rgba_unmultiplied(26, 31, 43, 145),
            GLASS_BORDER,
            GLASS_MUTED.gamma_multiply(0.55),
        );
    }
    if selected {
        let bg = if hovered {
            Color32::from_rgba_unmultiplied(48, 86, 134, 240)
        } else {
            GLASS_CARD_SELECTED
        };
        return (bg, GLASS_ACCENT, Color32::WHITE);
    }
    match tone {
        PillTone::Primary => {
            let bg = if pressed {
                Color32::from_rgba_unmultiplied(36, 102, 178, 248)
            } else if hovered {
                Color32::from_rgba_unmultiplied(56, 136, 222, 245)
            } else {
                Color32::from_rgba_unmultiplied(44, 118, 198, 238)
            };
            (bg, GLASS_ACCENT, Color32::WHITE)
        }
        PillTone::Danger => {
            let bg = if pressed {
                Color32::from_rgba_unmultiplied(124, 44, 54, 246)
            } else if hovered {
                Color32::from_rgba_unmultiplied(104, 38, 46, 238)
            } else {
                Color32::from_rgba_unmultiplied(78, 30, 36, 215)
            };
            let border = if hovered {
                GLASS_DANGER
            } else {
                Color32::from_rgba_unmultiplied(235, 92, 92, 110)
            };
            (bg, border, GLASS_DANGER)
        }
        PillTone::Standard => {
            let bg = if pressed {
                GLASS_BTN_ACTIVE
            } else if hovered {
                GLASS_BTN_HOVER
            } else {
                GLASS_BTN_BG
            };
            let border = if hovered {
                GLASS_ACCENT.gamma_multiply(0.85)
            } else {
                GLASS_BTN_STROKE
            };
            (bg, border, GLASS_TEXT)
        }
    }
}

fn apply_recessed_input_visuals(ui: &mut egui::Ui) {
    let vis = ui.visuals_mut();
    vis.extreme_bg_color = GLASS_INPUT_BG;
    vis.widgets.inactive.bg_fill = GLASS_INPUT_BG;
    vis.widgets.inactive.weak_bg_fill = GLASS_INPUT_BG;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0, GLASS_INPUT_STROKE);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0, GLASS_TEXT);
    vis.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(14, 18, 28, 240);
    vis.widgets.hovered.weak_bg_fill = Color32::from_rgba_unmultiplied(14, 18, 28, 240);
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0, GLASS_ACCENT);
    vis.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(14, 18, 28, 245);
    vis.widgets.active.weak_bg_fill = Color32::from_rgba_unmultiplied(14, 18, 28, 245);
    vis.widgets.active.bg_stroke = Stroke::new(1.2, GLASS_ACCENT);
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
    lang.pick("창 모드", "Windowed", "ウィンドウ")
}

const fn borderless_label(lang: UiLanguage) -> &'static str {
    lang.pick(
        "테두리 없는 창모드",
        "Borderless Windowed",
        "ボーダーレスウィンドウ",
    )
}
