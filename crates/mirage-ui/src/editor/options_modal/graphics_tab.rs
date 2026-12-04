use egui::RichText;

use crate::i18n::UiLanguage;
use crate::scene::render_types::{
    GlareQuality, GtaoQuality, RenderOptions, ShadowCascades, ShadowLightLimit, ShadowResolution,
    ShadowSoftness, SsrQuality, TextureAnisotropy,
};
use crate::settings::GraphicsPreset;
use crate::ui::panels::SyncUiLocks;

use super::super::EditorUiState;
use super::super::ffxiv_cfg_import::draw_ffxiv_cfg_import_card;
use super::super::theme::{self, GLASS_MUTED, sp};
use super::{
    OptionsModalArgs, SliderSpec, draw_options_section, draw_section_label, draw_stacked_slider,
    draw_two_col_row, options_label_width, render_pass_checkbox,
};

const DEBUG_VIEW_IDS: [u32; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9];

#[derive(Clone, Copy, PartialEq, Eq)]
enum AaChoice {
    Off,
    Fxaa,
    Tscmaa,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SsaoChoice {
    Off,
    GtaoStandard,
    GtaoQuality,
}

pub(super) fn draw_graphics_tab(
    ui: &mut egui::Ui,
    state: &mut EditorUiState,
    args: &mut OptionsModalArgs<'_>,
    lang: UiLanguage,
) {
    draw_graphics_preset_card(ui, args.options, args.locks, lang);
    draw_ffxiv_cfg_import_card(ui, state, args.actions, lang);
    draw_general_graphics_card(ui, args.options, lang);
    draw_shadows_card(ui, args.options, lang);
    draw_post_effects_card(ui, args.options, lang);
    draw_simulator_effects_card(ui, args.options, args.locks, lang);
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
    draw_options_section(ui, lang.t("options.graphics.presets_section"), None, |ui| {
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
    });
}

fn draw_general_graphics_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    draw_options_section(ui, lang.t("options.graphics.general_section"), None, |ui| {
        let current_aa = if options.postfx.enable_taa {
            AaChoice::Tscmaa
        } else if options.postfx.enable_fxaa {
            AaChoice::Fxaa
        } else {
            AaChoice::Off
        };
        let mut selected_aa = current_aa;
        draw_section_label(
            ui,
            lang.t("options.graphics.aa_label"),
            lang.t("options.graphics.taa_tip"),
        );
        let aa_items = [
            (AaChoice::Off, lang.t("options.graphics.aa_off"), ""),
            (
                AaChoice::Fxaa,
                lang.t("options.graphics.aa_fxaa"),
                lang.t("options.graphics.fxaa_tip"),
            ),
            (
                AaChoice::Tscmaa,
                lang.t("options.graphics.aa_tscmaa"),
                lang.t("options.graphics.taa_tip"),
            ),
        ];
        if theme::segmented(ui, &mut selected_aa, &aa_items) && selected_aa != current_aa {
            options.postfx.enable_fxaa = selected_aa == AaChoice::Fxaa;
            options.postfx.enable_taa = selected_aa == AaChoice::Tscmaa;
        }

        ui.add_space(sp::L);
        draw_section_label(
            ui,
            lang.t("options.graphics.anisotropy_label"),
            lang.t("options.graphics.anisotropy_tip"),
        );
        let aniso_items = [
            (
                TextureAnisotropy::X4,
                lang.t("options.graphics.aniso_4x"),
                "",
            ),
            (
                TextureAnisotropy::X8,
                lang.t("options.graphics.aniso_8x"),
                "",
            ),
            (
                TextureAnisotropy::X16,
                lang.t("options.graphics.aniso_16x"),
                "",
            ),
        ];
        theme::segmented(ui, &mut options.scene.texture_anisotropy, &aniso_items);

        ui.add_space(sp::L);
        let current_ssao = if !options.postfx.enable_gtao {
            SsaoChoice::Off
        } else if options.postfx.gtao_quality == GtaoQuality::Medium {
            SsaoChoice::GtaoStandard
        } else {
            SsaoChoice::GtaoQuality
        };
        let mut selected_ssao = current_ssao;
        draw_section_label(
            ui,
            lang.t("options.graphics.ssao_quality"),
            lang.t("options.graphics.ssao_tip"),
        );
        let ssao_items = [
            (SsaoChoice::Off, lang.t("options.graphics.ssao_off"), ""),
            (
                SsaoChoice::GtaoStandard,
                lang.t("options.graphics.gtao_medium"),
                "",
            ),
            (
                SsaoChoice::GtaoQuality,
                lang.t("options.graphics.gtao_high"),
                "",
            ),
        ];
        if theme::segmented(ui, &mut selected_ssao, &ssao_items) && selected_ssao != current_ssao {
            options.postfx.enable_gtao = selected_ssao != SsaoChoice::Off;
            if selected_ssao == SsaoChoice::GtaoStandard {
                options.postfx.gtao_quality = GtaoQuality::Medium;
            } else if selected_ssao == SsaoChoice::GtaoQuality {
                options.postfx.gtao_quality = GtaoQuality::High;
            }
        }

        ui.add_space(sp::L);
        draw_section_label(
            ui,
            lang.t("options.graphics.ssr"),
            lang.t("options.graphics.ssr_tip"),
        );
        let ssr_items = [
            (SsrQuality::Off, lang.t("options.graphics.ssr_off"), ""),
            (SsrQuality::Low, lang.t("options.graphics.ssr_low"), ""),
            (SsrQuality::High, lang.t("options.graphics.ssr_high"), ""),
        ];
        theme::segmented(ui, &mut options.postfx.ssr_quality, &ssr_items);

        ui.add_space(sp::L);
        render_pass_checkbox(
            ui,
            &mut options.atmosphere.enable_wet_surfaces,
            lang.t("options.graphics.wet_surfaces"),
            lang.t("options.graphics.wet_surfaces_tip"),
        );
    });
}

fn draw_shadows_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    draw_options_section(ui, lang.t("options.graphics.shadows_section"), None, |ui| {
        draw_two_col_row(
            ui,
            |ui| {
                render_pass_checkbox(
                    ui,
                    &mut options.shadow.enabled,
                    lang.t("options.graphics.shadows"),
                    lang.t("options.graphics.shadows_tip"),
                );
            },
            |ui| {
                render_pass_checkbox(
                    ui,
                    &mut options.shadow.omni_enabled,
                    lang.t("options.graphics.local_shadows"),
                    lang.t("options.graphics.local_shadows_tip"),
                );
            },
        );

        let any_shadows = options.shadow.enabled || options.shadow.omni_enabled;
        ui.add_space(sp::M);
        ui.add_enabled_ui(any_shadows, |ui| {
            draw_section_label(
                ui,
                lang.t("options.graphics.shadow_softness"),
                lang.t("options.graphics.shadow_softness_tip"),
            );
            let softness_items = [
                (
                    ShadowSoftness::Weak,
                    lang.t("options.graphics.shadow_softness_weak"),
                    "",
                ),
                (
                    ShadowSoftness::Strong,
                    lang.t("options.graphics.shadow_softness_strong"),
                    "",
                ),
                (
                    ShadowSoftness::Strongest,
                    lang.t("options.graphics.shadow_softness_strongest"),
                    "",
                ),
            ];
            theme::segmented(ui, &mut options.shadow.softness, &softness_items);

            ui.add_space(sp::L);
            draw_section_label(
                ui,
                lang.t("options.graphics.shadow_resolution"),
                lang.t("options.graphics.shadow_resolution_tip"),
            );
            let res_items = [
                (
                    ShadowResolution::Low,
                    lang.t("options.graphics.shadow_res_low"),
                    "",
                ),
                (
                    ShadowResolution::Normal,
                    lang.t("options.graphics.shadow_res_normal"),
                    "",
                ),
                (
                    ShadowResolution::High,
                    lang.t("options.graphics.shadow_res_high"),
                    "",
                ),
            ];
            theme::segmented(ui, &mut options.shadow.resolution, &res_items);
        });

        ui.add_space(sp::L);
        ui.add_enabled_ui(options.shadow.enabled, |ui| {
            draw_section_label(
                ui,
                lang.t("options.graphics.shadow_cascades"),
                lang.t("options.graphics.shadow_cascades_tip"),
            );
            let cascade_items = [
                (
                    ShadowCascades::Off,
                    lang.t("options.graphics.shadow_cascades_off"),
                    "",
                ),
                (
                    ShadowCascades::Normal,
                    lang.t("options.graphics.shadow_cascades_normal"),
                    "",
                ),
                (
                    ShadowCascades::Best,
                    lang.t("options.graphics.shadow_cascades_best"),
                    "",
                ),
            ];
            theme::segmented(ui, &mut options.shadow.cascades, &cascade_items);
        });

        ui.add_space(sp::L);
        ui.add_enabled_ui(options.shadow.omni_enabled, |ui| {
            draw_section_label(
                ui,
                lang.t("options.graphics.shadow_light_limit"),
                lang.t("options.graphics.shadow_light_limit_tip"),
            );
            let limit_items = [
                (
                    ShadowLightLimit::Low,
                    lang.t("options.graphics.shadow_limit_low"),
                    "",
                ),
                (
                    ShadowLightLimit::Normal,
                    lang.t("options.graphics.shadow_limit_normal"),
                    "",
                ),
                (
                    ShadowLightLimit::Maximum,
                    lang.t("options.graphics.shadow_limit_max"),
                    "",
                ),
            ];
            theme::segmented(ui, &mut options.shadow.light_limit, &limit_items);
        });
    });
}

fn draw_post_effects_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    draw_options_section(ui, lang.t("options.graphics.effects_section"), None, |ui| {
        draw_section_label(
            ui,
            lang.t("options.graphics.glare_label"),
            lang.t("options.graphics.bloom_tip"),
        );
        let mut active_glare = if options.postfx.enable_bloom {
            options.postfx.glare_quality
        } else {
            GlareQuality::Off
        };
        let glare_items = [
            (GlareQuality::Off, lang.t("options.graphics.glare_off"), ""),
            (
                GlareQuality::Normal,
                lang.t("options.graphics.glare_normal"),
                "",
            ),
            (
                GlareQuality::High,
                lang.t("options.graphics.glare_high"),
                "",
            ),
        ];
        if theme::segmented(ui, &mut active_glare, &glare_items) {
            options.postfx.glare_quality = active_glare;
            options.postfx.enable_bloom = active_glare != GlareQuality::Off;
        }

        ui.add_space(sp::M);
        draw_two_col_row(
            ui,
            |ui| {
                render_pass_checkbox(
                    ui,
                    &mut options.postfx.enable_dof,
                    lang.t("panels.fx.dof"),
                    lang.t("panels.fx.dof_tip"),
                );
            },
            |ui| {
                render_pass_checkbox(
                    ui,
                    &mut options.postfx.enable_godrays,
                    lang.t("panels.fx.godrays"),
                    lang.t("options.graphics.godrays_tip"),
                );
            },
        );
        draw_two_col_row(
            ui,
            |ui| {
                render_pass_checkbox(
                    ui,
                    &mut options.postfx.enable_vignette,
                    lang.t("options.graphics.vignette"),
                    lang.t("options.graphics.vignette_tip"),
                );
            },
            |ui| {
                render_pass_checkbox(
                    ui,
                    &mut options.scene.enable_lightshafts,
                    lang.t("options.graphics.lightshafts"),
                    lang.t("options.graphics.lightshafts_tip"),
                );
            },
        );
    });
}

fn draw_simulator_effects_card(
    ui: &mut egui::Ui,
    options: &mut RenderOptions,
    locks: SyncUiLocks,
    lang: UiLanguage,
) {
    draw_options_section(
        ui,
        lang.t("options.graphics.simulator_section"),
        None,
        |ui| {
            draw_two_col_row(
                ui,
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.scene.show_furniture,
                        lang.t("options.graphics.show_furniture"),
                        lang.t("options.graphics.show_furniture_tip"),
                    );
                },
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.scene.enable_point_lights,
                        lang.t("options.graphics.local_lights"),
                        lang.t("options.graphics.local_lights_tip"),
                    );
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    ui.add_enabled_ui(!locks.housing_ssao, |ui| {
                        render_pass_checkbox(
                            ui,
                            &mut options.postfx.enable_housing_ssao,
                            lang.t("options.graphics.housing_ssao"),
                            lang.t("options.graphics.housing_ssao_tip"),
                        );
                    });
                },
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.scene.enable_vfx,
                        lang.t("options.graphics.furnishing_effects"),
                        lang.t("options.graphics.furnishing_effects_tip"),
                    );
                },
            );
            draw_two_col_row(
                ui,
                |ui| {
                    render_pass_checkbox(
                        ui,
                        &mut options.scene.enable_sgb_anim,
                        lang.t("options.graphics.furniture_anim"),
                        lang.t("options.graphics.furniture_anim_tip"),
                    );
                },
                |ui| {
                    ui.add_enabled(
                        options.scene.enable_vfx,
                        egui::Checkbox::new(
                            &mut options.scene.enable_light_flicker,
                            lang.t("options.graphics.light_flicker"),
                        ),
                    )
                    .on_hover_text(lang.t("options.graphics.light_flicker_tip"))
                    .on_disabled_hover_text(lang.t("options.graphics.light_flicker_disabled_tip"));
                },
            );

            ui.add_space(6.0);
            let anim_speed_text = format!("{:.1}×", options.scene.sgb_anim_speed);
            let anim_speed_tip = if options.scene.enable_sgb_anim {
                lang.t("options.graphics.anim_speed_tip")
            } else {
                lang.t("options.graphics.anim_speed_disabled_tip")
            };
            draw_stacked_slider(
                ui,
                &mut options.scene.sgb_anim_speed,
                SliderSpec {
                    label: lang.t("options.graphics.anim_speed"),
                    value_text: anim_speed_text,
                    min: 0.0,
                    max: 3.0,
                    step: 0.1,
                    logarithmic: false,
                    enabled: options.scene.enable_sgb_anim,
                    tooltip: anim_speed_tip,
                },
            );
        },
    );
}

fn draw_advanced_graphics_card(ui: &mut egui::Ui, options: &mut RenderOptions, lang: UiLanguage) {
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::CollapsingHeader::new(
            RichText::new(lang.t("options.graphics.advanced_section"))
                .small()
                .strong()
                .color(GLASS_MUTED),
        )
        .id_salt("mp_opt_advanced_graphics")
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(sp::S);
            let mut use_native = !options.scene.legacy_vfx_hlsl;
            if ui
                .checkbox(&mut use_native, lang.t("options.graphics.native_particles"))
                .on_hover_text(lang.t("options.graphics.native_particles_tip"))
                .changed()
            {
                options.scene.legacy_vfx_hlsl = !use_native;
            }
            ui.add_space(sp::M);
            let label = lang.t("options.graphics.debug_view");
            let label_w = options_label_width(ui, &[label]);
            theme::labeled_row(ui, label, label_w, |ui, combo_w| {
                let current = debug_view_label(options.scene.debug_mode, lang);
                egui::ComboBox::from_id_salt("mp_opt_debug_view")
                    .width(combo_w.min(230.0))
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for id in DEBUG_VIEW_IDS {
                            ui.selectable_value(
                                &mut options.scene.debug_mode,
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

fn debug_view_label(id: u32, lang: UiLanguage) -> &'static str {
    let key = match id {
        2 => "options.debug_view.albedo",
        3 => "options.debug_view.normals",
        4 => "options.debug_view.specular_roughness",
        5 => "options.debug_view.lighting",
        6 => "options.debug_view.depth",
        7 => "options.debug_view.wireframe",
        8 => "options.debug_view.ambient_occlusion",
        9 => "options.debug_view.shadow_mask",
        _ => "options.debug_view.default",
    };
    lang.t(key)
}
