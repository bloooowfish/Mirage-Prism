mod camera_keybinds_tab;
mod display_tab;
mod graphics_tab;
mod interface_tab;
mod keycap_layout;

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Order, Pos2, Rect, Response,
    RichText, Sense, Stroke, TextStyle, UiBuilder, Vec2,
};

use crate::i18n::UiLanguage;
use crate::scene::camera::Camera;
use crate::scene::render_types::RenderOptions;
use crate::settings::WheelMode;
use crate::ui::UiActions;
use crate::ui::panels::SyncUiLocks;

use super::icons::{IconKind, paint_icon};
use super::theme::{
    self, ButtonTone, GLASS_ACCENT, GLASS_ACCENT_TEXT, GLASS_ACCENT_TINT, GLASS_ACCENT_TINT_HOVER,
    GLASS_DANGER_TEXT, GLASS_DISABLED, GLASS_FILL_HOVER, GLASS_HAIRLINE, GLASS_HUD_BG,
    GLASS_INPUT_BG, GLASS_MUTED, GLASS_OVERLAY_BG, GLASS_TEXT, GLASS_TEXT_DIM, radius, sp,
};
use super::{EditorUiContext, EditorUiState, OptionsTab, SettingsCmd};
use camera_keybinds_tab::draw_camera_controls_tab;
use display_tab::draw_display_tab;
use graphics_tab::draw_graphics_tab;
use interface_tab::draw_interface_tab;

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
    pub limit_idle_fps: &'a mut bool,
    pub wheel_mode: &'a mut WheelMode,
    pub locks: SyncUiLocks,
    pub actions: &'a mut UiActions,
}

pub(super) struct SliderSpec<'a> {
    pub label: &'a str,
    pub value_text: String,
    pub min: f32,
    pub max: f32,
    pub step: f64,
    pub logarithmic: bool,
    pub enabled: bool,
    pub tooltip: &'a str,
}

pub fn draw_options_modal(
    ctx: &egui::Context,
    state: &mut EditorUiState,
    data: &EditorUiContext<'_>,
    args: &mut OptionsModalArgs<'_>,
) {
    if !state.modals.options_modal_open {
        state.prefs.capturing_keybind = None;
        state.modals.reset_settings_confirm = false;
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

    let lang = state.prefs.ui_lang;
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
            super::apply_panel_compact_style(ui.style_mut(), state.prefs.font_size_px);
            let total_size = Vec2::new(modal_w, modal_h);
            ui.set_min_size(total_size);
            ui.set_max_size(total_size);

            let (outer_rect, _) = ui.allocate_exact_size(total_size, Sense::hover());
            let font_px = theme::text_style_font(ui, TextStyle::Body).size;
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

    let font_px = theme::text_style_font(ui, TextStyle::Body).size;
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
        lang.t("options.close_esc"),
    )
    .clicked()
    {
        state.modals.options_modal_open = false;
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
    let title_text = lang.t("options.title");
    let title_galley = painter.layout_no_wrap(title_text.to_owned(), title_font, GLASS_TEXT);
    let title_pos = Pos2::new(text_left, rect.center().y - title_galley.size().y * 0.5);
    painter
        .with_clip_rect(text_clip)
        .galley(title_pos, title_galley.clone(), GLASS_TEXT);

    let sub_left = text_left + title_galley.size().x + sp::L;
    if sub_left + 32.0 < text_right {
        let sub_font = FontId::proportional((font_px * 0.92).max(10.5));
        let sub_text = format!("·  {}", state.modals.options_tab.label_for(lang));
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
    let lang = state.prefs.ui_lang;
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

    draw_sidebar_nav(ui, sidebar_rect, state, args.actions, lang);

    let content_inner = content_rect.shrink2(Vec2::new(10.0, 8.0));
    let mut content_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(content_inner)
            .layout(Layout::top_down(Align::LEFT)),
    );
    content_ui.set_clip_rect(content_rect);
    let scroll_w = content_inner.width().max(180.0);

    theme::VScroll::new(("mp_options_body_scroll", tab_salt(state.modals.options_tab)))
        .max_height(content_inner.height().max(80.0))
        .auto_shrink([false, false])
        .show(&mut content_ui, |ui| {
            let inner_w = ui.available_width().min(scroll_w).max(140.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            match state.modals.options_tab {
                OptionsTab::Display => draw_display_tab(ui, args, lang),
                OptionsTab::Graphics => draw_graphics_tab(ui, state, args, lang),
                OptionsTab::Interface => draw_interface_tab(ui, state, data, args, lang),
                OptionsTab::CameraControls => draw_camera_controls_tab(ui, state, args, lang),
            }
        });
}

fn compute_sidebar_width(ui: &egui::Ui, modal_w: f32, lang: UiLanguage) -> f32 {
    let font = theme::text_style_font(ui, TextStyle::Button);
    let icon_side = (font.size * 0.92).clamp(13.0, 18.0);
    let max_label_w = OptionsTab::ALL
        .into_iter()
        .map(|tab| tab.label_for(lang))
        .chain(std::iter::once(lang.t("options.sidebar.feedback")))
        .map(|label| {
            ui.painter()
                .layout_no_wrap(label.to_owned(), font.clone(), GLASS_TEXT)
                .size()
                .x
        })
        .fold(0.0f32, f32::max);
    let exit_needed = (theme::measure_toned_btn_width(ui, lang.t("options.footer.exit_app"))
        + sp::L * 2.0)
        .ceil();
    let base = (modal_w * 0.24).clamp(132.0, 168.0);
    let needed = (max_label_w + icon_side + 46.0).ceil().max(exit_needed);
    let cap = (modal_w * 0.34).min(228.0).max(base);
    needed.clamp(base, cap).round()
}

fn draw_sidebar_nav(
    ui: &mut egui::Ui,
    sidebar_rect: Rect,
    state: &mut EditorUiState,
    actions: &mut UiActions,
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
        let selected = state.modals.options_tab == tab;
        if draw_sidebar_tab_button(&mut sb_ui, tab, selected, lang).clicked() {
            if state.modals.options_tab != tab {
                state.prefs.capturing_keybind = None;
            }
            state.modals.options_tab = tab;
        }
    }

    sb_ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
        ui.set_width(ui.available_width());
        let exit_text = lang.t("options.footer.exit_app");
        if theme::toned_button_full_width(ui, exit_text, ButtonTone::Danger, false, true).clicked()
        {
            actions
                .editor_commands
                .push(SettingsCmd::RequestExitApp.into());
        }
        ui.add_space(sp::S);
        theme::hairline(ui);
        if draw_sidebar_action_button(
            ui,
            IconKind::Info,
            lang.t("options.sidebar.feedback"),
            lang.t("options.sidebar.feedback_tip"),
        )
        .clicked()
        {
            actions
                .editor_commands
                .push(SettingsCmd::OpenFeedbackPage.into());
        }
    });
}

fn draw_sidebar_action_button(
    ui: &mut egui::Ui,
    icon: IconKind,
    label: &str,
    tip: &str,
) -> Response {
    let font = theme::text_style_font(ui, TextStyle::Button);
    let font_h = font.size;
    let icon_side = (font_h * 0.92).clamp(13.0, 18.0);
    let full_w = ui.available_width().max(96.0);
    let text_left_off = 14.0 + icon_side + sp::L;
    let text_wrap_w = (full_w - text_left_off - sp::L).max(40.0);

    let galley = ui
        .painter()
        .layout(label.to_owned(), font, GLASS_TEXT, text_wrap_w);
    let btn_h = (galley.size().y + sp::L).round().max(28.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(full_w, btn_h), Sense::click());

    let painter = ui.painter();
    let cr = CornerRadius::same(radius::CARD);
    if resp.hovered() {
        painter.rect_filled(rect, cr, GLASS_FILL_HOVER);
    }
    theme::paint_focus_ring(painter, rect, cr, &resp);

    let icon_center = Pos2::new(rect.left() + 14.0 + icon_side * 0.5, rect.center().y);
    let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(icon_side));
    let icon_color = if resp.hovered() {
        GLASS_TEXT
    } else {
        GLASS_MUTED
    };
    paint_icon(painter, icon_rect, icon, icon_color);

    let text_color = if resp.hovered() {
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
    resp.on_hover_text(tip)
}

fn draw_sidebar_tab_button(
    ui: &mut egui::Ui,
    tab: OptionsTab,
    selected: bool,
    lang: UiLanguage,
) -> Response {
    let font = theme::text_style_font(ui, TextStyle::Button);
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
    theme::paint_focus_ring(painter, rect, cr, &resp);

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

    let reset_text = lang.t("options.footer.reset_defaults");
    let autosave_text = lang.t("options.footer.autosave_note");
    let close_text = lang.t("options.footer.close");

    let inner = rect.shrink2(Vec2::new(sp::XL, 0.0));
    let mut footer_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    footer_ui.set_clip_rect(rect);

    let reset_w = if state.modals.reset_settings_confirm {
        // Confirm row replaces the reset button; leave no room for the note.
        f32::INFINITY
    } else {
        theme::measure_toned_btn_width(&footer_ui, reset_text)
    };
    let close_w = theme::measure_toned_btn_width(&footer_ui, close_text);
    let small_font = theme::text_style_font(&footer_ui, TextStyle::Small);
    let autosave_galley =
        footer_ui
            .painter()
            .layout_no_wrap(autosave_text.to_owned(), small_font, GLASS_MUTED);
    let autosave_w = 14.0 + sp::S + autosave_galley.size().x;
    let show_autosave = inner.width() >= reset_w + close_w + autosave_w + 32.0;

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

    draw_footer_reset_controls(&mut footer_ui, reset_text, state, actions, lang);

    footer_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if theme::toned_button(ui, close_text, ButtonTone::Primary, false, true).clicked() {
            state.modals.options_modal_open = false;
        }
    });
}

/// "Reset Defaults" is a two-step action: the first click swaps the button
/// for an inline confirm row so a stray click cannot wipe every preference.
fn draw_footer_reset_controls(
    ui: &mut egui::Ui,
    reset_text: &str,
    state: &mut EditorUiState,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    if !state.modals.reset_settings_confirm {
        if theme::toned_button(ui, reset_text, ButtonTone::Secondary, false, true)
            .on_hover_text(lang.t("options.footer.reset_defaults_tip"))
            .clicked()
        {
            state.modals.reset_settings_confirm = true;
        }
        return;
    }
    ui.label(
        RichText::new(lang.t("options.footer.reset_confirm_prompt"))
            .small()
            .color(GLASS_DANGER_TEXT),
    );
    ui.add_space(sp::S);
    if theme::toned_button(
        ui,
        lang.t("options.footer.reset_confirm"),
        ButtonTone::Danger,
        false,
        true,
    )
    .clicked()
    {
        state.modals.reset_settings_confirm = false;
        actions
            .editor_commands
            .push(SettingsCmd::ResetAppSettings.into());
    }
    if theme::toned_button(
        ui,
        lang.t("options.footer.reset_cancel"),
        ButtonTone::Secondary,
        false,
        true,
    )
    .clicked()
    {
        state.modals.reset_settings_confirm = false;
    }
}

pub(super) fn draw_options_section(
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

pub(super) fn draw_row_header(ui: &mut egui::Ui, label: &str, value_text: &str, enabled: bool) {
    let avail_w = ui.available_width().max(80.0);
    let label_color = if enabled { GLASS_TEXT } else { GLASS_DISABLED };
    let val_color = if enabled {
        GLASS_ACCENT
    } else {
        GLASS_DISABLED
    };

    let body_font = theme::text_style_font(ui, TextStyle::Body);
    let mono_font = theme::text_style_font(ui, TextStyle::Monospace);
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

pub(super) fn draw_stacked_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    spec: SliderSpec<'_>,
) -> bool {
    draw_row_header(ui, spec.label, &spec.value_text, spec.enabled);
    ui.add_space(3.0);
    let mut changed = false;
    ui.add_enabled_ui(spec.enabled, |ui| {
        let track_w = ui.available_width().max(80.0);
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = track_w;
            let mut resp = ui.add(
                egui::Slider::new(value, spec.min..=spec.max)
                    .logarithmic(spec.logarithmic)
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

pub(super) fn draw_two_col_row(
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

pub(super) fn render_pass_checkbox(ui: &mut egui::Ui, value: &mut bool, label: &str, tip: &str) {
    ui.checkbox(value, label).on_hover_text(tip);
}

pub(super) fn draw_section_label(ui: &mut egui::Ui, label: &str, tip: &str) {
    let resp = ui.label(RichText::new(label).small().color(GLASS_MUTED));
    if !tip.is_empty() {
        resp.on_hover_text(tip);
    }
    ui.add_space(sp::S);
}

pub(super) fn options_label_width(ui: &egui::Ui, labels: &[&str]) -> f32 {
    let max_w = theme::measure_max_label_width(ui, labels);
    let cap = (ui.available_width() * 0.48).max(100.0);
    (max_w + sp::S).ceil().min(cap)
}
