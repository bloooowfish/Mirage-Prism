use egui::{CornerRadius, Pos2, RichText, Sense, TextStyle, Vec2};

use crate::i18n::UiLanguage;
use crate::scene::render_types::{
    OutputLutMode, RenderOptions, decode_ffxiv_gamma, encode_ffxiv_gamma,
};
use crate::ui::{UiActions, WindowCommand};

use super::super::theme::{
    self, ButtonTone, GLASS_ACCENT, GLASS_ACCENT_TEXT, GLASS_ACCENT_TINT, GLASS_DISABLED,
    GLASS_FILL_SUBTLE, GLASS_MUTED, GLASS_TEXT, GLASS_TEXT_DIM, radius, sp,
};
use super::{
    OptionsDisplayInfo, OptionsModalArgs, SliderSpec, draw_options_section, draw_row_header,
    draw_stacked_slider, options_label_width,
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

pub(super) fn draw_display_tab(
    ui: &mut egui::Ui,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_display_status_banner(ui, args.display, lang);
    draw_display_mode_card(ui, args.display, args.actions, lang);
    draw_framerate_card(ui, args, lang);
    draw_gamma_and_accessibility_card(ui, args.options, lang);
}

fn draw_display_status_banner(ui: &mut egui::Ui, display: OptionsDisplayInfo, lang: UiLanguage) {
    let mode_text = if display.is_borderless {
        borderless_label(lang)
    } else {
        windowed_label(lang)
    };
    let res_text = format!("{} × {}", display.width, display.height);
    let caption = lang.t("options.display.current_resolution");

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
    let font = theme::text_style_font(ui, TextStyle::Small);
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
        lang.t("options.display.screen_mode_section"),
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

            let is_windowed = !display.is_borderless;
            let windowed_lbl_col = if is_windowed {
                GLASS_MUTED
            } else {
                GLASS_DISABLED
            };

            ui.add_space(sp::L);
            ui.label(
                RichText::new(lang.t("options.display.resolution_presets"))
                    .small()
                    .color(windowed_lbl_col),
            );
            ui.add_space(sp::S);
            draw_resolution_preset_grid(ui, display, is_windowed, actions, lang);

            ui.add_space(sp::L);
            ui.label(
                RichText::new(lang.t("options.display.fit_aspect"))
                    .small()
                    .color(windowed_lbl_col),
            );
            ui.add_space(sp::S);
            let windowed_tip = lang.t("options.display.windowed_only_tip");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(sp::M);
                for (label, aspect) in ASPECT_PRESETS {
                    if theme::toned_button(ui, label, ButtonTone::Secondary, false, is_windowed)
                        .on_disabled_hover_text(windowed_tip)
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
    is_windowed: bool,
    actions: &mut UiActions,
    lang: UiLanguage,
) {
    let windowed_tip = lang.t("options.display.windowed_only_tip");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(sp::M, sp::S);
        for &(w, h, label) in &RESOLUTION_PRESETS {
            let active = is_windowed && display.width == w && display.height == h;
            if theme::toned_button(ui, label, ButtonTone::Secondary, active, is_windowed)
                .on_disabled_hover_text(windowed_tip)
                .clicked()
            {
                actions.window_cmd = Some(WindowCommand::SetWindowedResolution(w, h));
            }
        }
    });
}

fn draw_framerate_card(ui: &mut egui::Ui, args: &mut OptionsModalArgs<'_>, lang: UiLanguage) {
    let unlimited = lang.t("options.display.unlimited");
    let current_badge = if args.options.scene.max_fps == 0 {
        unlimited.to_owned()
    } else {
        format!("{} FPS", args.options.scene.max_fps)
    };
    draw_options_section(
        ui,
        lang.t("options.display.frame_rate_section"),
        Some(&current_badge),
        |ui| {
            let presets = [
                (30u32, "30", ""),
                (60, "60", ""),
                (120, "120", ""),
                (144, "144", ""),
                (0, unlimited, ""),
            ];
            theme::segmented(ui, &mut args.options.scene.max_fps, &presets);
            ui.add_space(sp::L);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(sp::L, sp::S);
                ui.label(
                    RichText::new(lang.t("options.display.custom_fps"))
                        .small()
                        .color(GLASS_MUTED),
                );
                ui.scope(|ui| {
                    theme::apply_recessed_input_visuals(ui);
                    ui.add(
                        egui::DragValue::new(&mut args.options.scene.max_fps)
                            .range(0..=1000)
                            .speed(1),
                    )
                    .on_hover_text(lang.t("options.display.custom_fps_tip"));
                });
            });
            ui.add_space(sp::S);
            ui.checkbox(
                args.limit_inactive_fps,
                lang.t("options.display.limit_inactive_fps"),
            )
            .on_hover_text(lang.t("options.display.limit_inactive_fps_tip"));
            ui.add_space(sp::XS);
            ui.checkbox(
                args.limit_idle_fps,
                lang.t("options.display.limit_idle_fps"),
            )
            .on_hover_text(lang.t("options.display.limit_idle_fps_tip"));
        },
    );
}

fn draw_gamma_and_accessibility_card(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.t("options.display.gamma_accessibility_section"),
        None,
        |ui| {
            let mut gamma_raw = encode_ffxiv_gamma(options.postfx.gamma);
            let value_text = format!("{gamma_raw} ({:.2})", options.postfx.gamma);
            draw_row_header(ui, lang.t("options.display.gamma"), &value_text, true);
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                let reset_w =
                    theme::measure_toned_btn_width(ui, lang.t("options.display.gamma_reset"));
                let track_w = (ui.available_width() - reset_w - sp::M).max(80.0);
                ui.scope(|ui| {
                    ui.spacing_mut().slider_width = track_w;
                    if ui
                        .add(egui::Slider::new(&mut gamma_raw, 0..=100).show_value(false))
                        .on_hover_text(lang.t("options.display.gamma_tip"))
                        .changed()
                    {
                        options.postfx.gamma = decode_ffxiv_gamma(gamma_raw);
                    }
                });
                if theme::toned_button(
                    ui,
                    lang.t("options.display.gamma_reset"),
                    ButtonTone::Secondary,
                    gamma_raw == 50,
                    true,
                )
                .clicked()
                {
                    options.postfx.gamma = decode_ffxiv_gamma(50);
                }
            });

            ui.add_space(sp::L);
            let filter_label = lang.t("panels.color_filter.label");
            let label_w = options_label_width(ui, &[filter_label]);
            theme::labeled_row(ui, filter_label, label_w, |ui, combo_w| {
                egui::ComboBox::from_id_salt("mp_opt_color_filter")
                    .width(combo_w.min(230.0))
                    .selected_text(super::super::color_filter_label(
                        options.postfx.output_lut_mode,
                        lang,
                    ))
                    .show_ui(ui, |ui| {
                        for mode in [
                            OutputLutMode::Off,
                            OutputLutMode::Protanopia,
                            OutputLutMode::Deuteranopia,
                            OutputLutMode::Tritanopia,
                        ] {
                            ui.selectable_value(
                                &mut options.postfx.output_lut_mode,
                                mode,
                                super::super::color_filter_label(mode, lang),
                            );
                        }
                    });
            });

            if options.postfx.output_lut_mode != OutputLutMode::Off {
                ui.add_space(sp::M);
                let pct = format!("{:.0}%", options.postfx.output_lut_strength * 100.0);
                draw_stacked_slider(
                    ui,
                    &mut options.postfx.output_lut_strength,
                    SliderSpec {
                        label: lang.t("panels.color_filter.range"),
                        value_text: pct,
                        min: 0.0,
                        max: 1.0,
                        step: 0.05,
                        logarithmic: false,
                        enabled: true,
                        tooltip: "",
                    },
                );
            }
        },
    );
}

fn windowed_label(lang: UiLanguage) -> &'static str {
    lang.t("options.display.windowed")
}

fn borderless_label(lang: UiLanguage) -> &'static str {
    lang.t("options.display.borderless")
}
