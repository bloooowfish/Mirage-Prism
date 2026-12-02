use std::borrow::Cow;

use crate::assets::env::WeatherCatalog;
use crate::cli::CliArgs;
use crate::db::StoredHouseInterior;
use crate::editor::delta::SceneDelta;
use crate::editor::document::{AtmosphereSettings, PresetDocument};
use crate::editor::scene_adapter::SceneInput;
use crate::housing_scene::ids::FixtureSlot;
use crate::housing_scene::resolve_shell_territory;
use crate::renderer::{GlareQuality, GtaoQuality, OutputLutMode, RenderOptions, SsrQuality};
use crate::settings::AppSettings;

/// Per-launch values used to build the preview. The editable document keeps its authored values.
#[derive(Clone, Copy, Debug, Default)]
pub struct PreviewOverrides {
    territory: Option<u16>,
    window_style: Option<u16>,
    window_stain: Option<u8>,
    door_style: Option<u16>,
    door_stain: Option<u8>,
    sgb_state: Option<u8>,
    light_level: Option<u8>,
    eorzea_hour: Option<f32>,
    weather: Option<u16>,
    cli_no_housing_ssao: bool,
    pref_housing_ssao: bool,
}

impl PreviewOverrides {
    pub fn from_cli(args: &CliArgs, enable_housing_ssao: bool) -> Self {
        Self {
            territory: args.territory,
            window_style: args.window_style,
            window_stain: args.window_stain,
            door_style: args.door_style,
            door_stain: args.door_stain,
            sgb_state: args.sgb_state,
            light_level: args.light_level,
            eorzea_hour: args.eorzea_time,
            weather: args.weather,
            cli_no_housing_ssao: args.no_housing_ssao,
            pref_housing_ssao: enable_housing_ssao,
        }
    }

    pub fn allows_housing_ssao(&self) -> bool {
        self.pref_housing_ssao && !self.cli_no_housing_ssao
    }

    pub fn scene_input(&self, doc: &PresetDocument, include_furniture: bool) -> SceneInput {
        let mut input = SceneInput::from_preset_with_furniture(doc, include_furniture);
        if self.territory.is_some() {
            input.territory_id = resolve_shell_territory(
                self.territory,
                input.scope,
                input.size,
                doc.shell.district,
                doc.shell.renovation_row_id,
            );
        }
        if !input.is_single_room {
            let fixtures = &mut input.interior;
            fixtures.window_style = self.window_style.unwrap_or(fixtures.window_style);
            fixtures.window_stain = self.window_stain.unwrap_or(fixtures.window_stain);
            fixtures.door_style = self.door_style.unwrap_or(fixtures.door_style);
            fixtures.door_stain = self.door_stain.unwrap_or(fixtures.door_stain);
        }
        input.light_level = self.light_level.unwrap_or(input.light_level);
        input.enable_ssao &= self.allows_housing_ssao();
        if let Some(state) = self.sgb_state {
            for item in &mut input.objects {
                item.sgb_state = state;
            }
        }
        input
    }

    pub fn atmosphere(
        &self,
        authored: AtmosphereSettings,
        catalog: &WeatherCatalog,
        default_weather: u16,
    ) -> AtmosphereSettings {
        let weather = self.weather.or(authored.weather_id);
        let weather_id = match weather {
            Some(id) if catalog.supports(id) => id,
            Some(id) => {
                tracing::warn!(target: "mirage_prism::scene",
                    weather = id, fallback_weather = default_weather, "Weather unavailable in this territory");
                default_weather
            }
            None => default_weather,
        };
        AtmosphereSettings {
            light_level: self.light_level.unwrap_or(authored.light_level).min(5),
            eorzea_hour: self
                .eorzea_hour
                .unwrap_or(authored.eorzea_hour)
                .rem_euclid(24.0),
            enable_ssao: authored.enable_ssao && self.allows_housing_ssao(),
            weather_id: Some(weather_id),
        }
    }

    pub fn apply_atmosphere(
        &self,
        authored: AtmosphereSettings,
        catalog: &WeatherCatalog,
        default_weather: u16,
        options: &mut RenderOptions,
    ) {
        let effective = self.atmosphere(authored, catalog, default_weather);
        options.light_level = effective.light_level;
        options.eorzea_hour = effective.eorzea_hour;
        options.weather_id = effective.weather_id.unwrap_or(default_weather);
        options.enable_housing_ssao = effective.enable_ssao;
    }

    /// An intentional input edits exactly the changed authored atmosphere fields and releases their preview overrides.
    pub fn user_atmosphere_edit(
        &mut self,
        authored: AtmosphereSettings,
        before: RenderOptions,
        after: RenderOptions,
    ) -> Option<AtmosphereSettings> {
        let mut next = authored;
        if before.light_level != after.light_level {
            self.light_level = None;
            next.light_level = after.light_level.min(5);
        }
        if before.eorzea_hour != after.eorzea_hour {
            self.eorzea_hour = None;
            next.eorzea_hour = after.eorzea_hour.rem_euclid(24.0);
        }
        if before.weather_id != after.weather_id {
            self.weather = None;
            next.weather_id = Some(after.weather_id);
        }
        (next != authored).then_some(next)
    }

    pub fn set_graphics_housing_ssao(&mut self, enabled: bool) {
        self.cli_no_housing_ssao = false;
        self.pref_housing_ssao = enabled;
    }

    pub fn reset_graphics_housing_ssao(&mut self, default_pref: bool) {
        self.pref_housing_ssao = default_pref;
    }

    pub fn release_interior_fixture_edits(
        &mut self,
        before: &StoredHouseInterior,
        after: &StoredHouseInterior,
    ) {
        if before.window_style != after.window_style {
            self.window_style = None;
        }
        if before.window_stain != after.window_stain {
            self.window_stain = None;
        }
        if before.door_style != after.door_style {
            self.door_style = None;
        }
        if before.door_stain != after.door_stain {
            self.door_stain = None;
        }
    }

    pub fn release_sgb_state_if_changed(&mut self, before_state: u8, after_state: u8) {
        if before_state != after_state {
            self.sgb_state = None;
        }
    }

    pub fn release_territory(&mut self) {
        self.territory = None;
    }

    pub fn live_deltas<'a>(
        &self,
        deltas: &'a [SceneDelta],
        single_room: bool,
        catalog: &WeatherCatalog,
        default_weather: u16,
    ) -> Cow<'a, [SceneDelta]> {
        let mut projected = Cow::Borrowed(deltas);
        for (index, delta) in deltas.iter().enumerate() {
            let replacement = match delta {
                SceneDelta::UpdateAtmosphere(atmo) => {
                    SceneDelta::UpdateAtmosphere(self.atmosphere(*atmo, catalog, default_weather))
                }
                SceneDelta::AddObject(spec) | SceneDelta::ReplaceObject(spec)
                    if self.sgb_state.is_some_and(|state| state != spec.sgb_state) =>
                {
                    let mut next = spec.clone();
                    next.sgb_state = self.sgb_state.unwrap_or(spec.sgb_state);
                    if matches!(delta, SceneDelta::AddObject(_)) {
                        SceneDelta::AddObject(next)
                    } else {
                        SceneDelta::ReplaceObject(next)
                    }
                }
                SceneDelta::SetFixtureStyle {
                    slot,
                    fixture_id,
                    stain,
                } if !single_room => {
                    let (style, dye) = self.fixture(*slot);
                    if style.is_none() && dye.is_none() {
                        continue;
                    }
                    SceneDelta::SetFixtureStyle {
                        slot: *slot,
                        fixture_id: style.map(u32::from).unwrap_or(*fixture_id),
                        stain: dye.unwrap_or(*stain),
                    }
                }
                SceneDelta::SetFixtureStain { slot, .. }
                    if !single_room && self.fixture(*slot).1.is_some() =>
                {
                    SceneDelta::SetFixtureStain {
                        slot: *slot,
                        stain: self.fixture(*slot).1.unwrap_or_default(),
                    }
                }
                _ => continue,
            };
            if &replacement != delta {
                projected.to_mut()[index] = replacement;
            }
        }
        projected
    }

    fn fixture(&self, slot: FixtureSlot) -> (Option<u16>, Option<u8>) {
        match slot {
            FixtureSlot::InteriorWindow => (self.window_style, self.window_stain),
            FixtureSlot::InteriorDoor => (self.door_style, self.door_stain),
            _ => (None, None),
        }
    }
}

fn record_shadow_and_surface_edits(
    graphics: &mut crate::settings::GraphicsSettings,
    before: RenderOptions,
    after: RenderOptions,
) {
    macro_rules! record {
        ($($field:ident),+ $(,)?) => {
            $(if before.$field != after.$field { graphics.$field = after.$field; })+
        };
    }
    record!(
        show_furniture,
        enable_point_lights,
        enable_omni_shadows,
        enable_shadows,
        shadow_softness,
        shadow_resolution,
        shadow_cascades,
        shadow_light_limit,
        enable_gtao,
        gtao_quality,
        ssr_quality,
        texture_anisotropy,
        enable_wet_surfaces,
        enable_taa,
        enable_fxaa,
    );
}

fn record_post_and_simulator_edits(
    graphics: &mut crate::settings::GraphicsSettings,
    before: RenderOptions,
    after: RenderOptions,
) {
    macro_rules! record {
        ($($field:ident),+ $(,)?) => {
            $(if before.$field != after.$field { graphics.$field = after.$field; })+
        };
    }
    record!(
        enable_bloom,
        glare_quality,
        enable_housing_ssao,
        enable_vignette,
        enable_dof,
        enable_godrays,
        enable_vfx,
        enable_lightshafts,
        enable_sgb_anim,
        sgb_anim_speed,
        enable_light_flicker,
        legacy_vfx_hlsl,
        gamma,
        output_lut_mode,
        output_lut_strength,
    );
}

/// Apply only fields changed by a user control. The effective state can also contain CLI or scene defaults.
pub fn record_graphics_edit(
    settings: &mut AppSettings,
    before: RenderOptions,
    after: RenderOptions,
) {
    record_shadow_and_surface_edits(&mut settings.graphics, before, after);
    record_post_and_simulator_edits(&mut settings.graphics, before, after);
    if before.enable_bloom != after.enable_bloom && !after.enable_bloom {
        settings.graphics.glare_quality = GlareQuality::Off;
    } else if before.glare_quality != after.glare_quality {
        settings.graphics.enable_bloom = after.glare_quality != GlareQuality::Off;
    }
    if before.max_fps != after.max_fps {
        settings.display.max_fps = after.max_fps;
    }
}

/// Session-only CLI render/display/camera overrides preserved across settings resets until the
/// user explicitly edits the corresponding control.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LaunchRenderOverrides {
    pub empty_room: bool,
    pub no_point_lights: bool,
    pub gtao_quality: Option<GtaoQuality>,
    pub no_gtao: bool,
    pub ssr_quality: Option<SsrQuality>,
    pub no_shadows: bool,
    pub no_omni_shadows: bool,
    pub no_housing_ssao: bool,
    pub no_vfx: bool,
    pub legacy_vfx_hlsl: bool,
    pub no_lightshafts: bool,
    pub flicker: Option<bool>,
    pub no_sgb_anim: bool,
    pub no_bloom: bool,
    pub no_taa: bool,
    pub no_fxaa: bool,
    pub vignette: bool,
    pub dof: bool,
    pub godrays: bool,
    pub gamma: Option<f32>,
    pub output_lut: Option<OutputLutMode>,
    pub output_lut_strength: Option<f32>,
    pub max_fps: Option<u32>,
    pub fov_deg: Option<f32>,
}

impl LaunchRenderOverrides {
    pub fn from_cli(args: &CliArgs) -> Self {
        let flicker = if args.no_flicker {
            Some(false)
        } else if args.enable_flicker {
            Some(true)
        } else {
            None
        };
        Self {
            empty_room: args.empty_room,
            no_point_lights: args.no_point_lights,
            gtao_quality: args.gtao_quality_explicit.then_some(args.gtao_quality),
            no_gtao: args.no_gtao,
            ssr_quality: args.ssr_quality_explicit.then_some(args.ssr_quality),
            no_shadows: args.no_shadows,
            no_omni_shadows: args.no_omni_shadows,
            no_housing_ssao: args.no_housing_ssao,
            no_vfx: args.no_vfx,
            legacy_vfx_hlsl: args.legacy_vfx_hlsl,
            no_lightshafts: args.no_lightshafts,
            flicker,
            no_sgb_anim: args.no_sgb_anim,
            no_bloom: args.no_bloom,
            no_taa: args.no_taa,
            no_fxaa: args.no_fxaa,
            vignette: args.vignette,
            dof: args.dof,
            godrays: args.godrays,
            gamma: args.gamma_explicit.then_some(args.gamma),
            output_lut: args.output_lut_explicit.then_some(args.output_lut),
            output_lut_strength: args
                .output_lut_strength_explicit
                .then_some(args.output_lut_strength),
            max_fps: args.max_fps_explicit.then_some(args.max_fps),
            fov_deg: args.fov_deg,
        }
    }

    pub fn apply_to_options(&self, opts: &mut RenderOptions, default_enable_ssao: bool) {
        opts.show_furniture &= !self.empty_room;
        opts.enable_point_lights &= !self.no_point_lights;
        if let Some(q) = self.gtao_quality {
            opts.gtao_quality = q;
            opts.enable_gtao = q != GtaoQuality::Off;
        }
        opts.enable_gtao &= !self.no_gtao;
        if let Some(q) = self.ssr_quality {
            opts.ssr_quality = q;
        }
        opts.enable_shadows &= !self.no_shadows;
        opts.enable_omni_shadows &= !self.no_omni_shadows;
        opts.enable_housing_ssao &= default_enable_ssao && !self.no_housing_ssao;
        opts.enable_vfx &= !self.no_vfx;
        opts.legacy_vfx_hlsl |= self.legacy_vfx_hlsl;
        opts.enable_lightshafts &= !self.no_lightshafts;
        if let Some(flicker) = self.flicker {
            opts.enable_light_flicker = flicker;
        }
        opts.enable_sgb_anim &= !self.no_sgb_anim;
        if self.no_bloom {
            opts.enable_bloom = false;
            opts.glare_quality = GlareQuality::Off;
        }
        opts.enable_taa &= !self.no_taa;
        opts.enable_fxaa &= !self.no_fxaa;
        opts.enable_vignette |= self.vignette;
        opts.enable_dof |= self.dof;
        opts.enable_godrays |= self.godrays;
        if let Some(gamma) = self.gamma {
            opts.gamma = gamma;
        }
        if let Some(lut) = self.output_lut {
            opts.output_lut_mode = lut;
        }
        if let Some(strength) = self.output_lut_strength {
            opts.output_lut_strength = strength;
        }
        if let Some(fps) = self.max_fps {
            opts.max_fps = fps;
        }
    }

    pub fn release_edited_options(&mut self, before: RenderOptions, after: RenderOptions) {
        if before.show_furniture != after.show_furniture {
            self.empty_room = false;
        }
        if before.enable_point_lights != after.enable_point_lights {
            self.no_point_lights = false;
        }
        if before.gtao_quality != after.gtao_quality {
            self.gtao_quality = None;
        }
        if before.enable_gtao != after.enable_gtao {
            self.no_gtao = false;
            if self.gtao_quality == Some(GtaoQuality::Off) {
                self.gtao_quality = None;
            }
        }
        if before.ssr_quality != after.ssr_quality {
            self.ssr_quality = None;
        }
        if before.enable_shadows != after.enable_shadows {
            self.no_shadows = false;
        }
        if before.enable_omni_shadows != after.enable_omni_shadows {
            self.no_omni_shadows = false;
        }
        if before.enable_housing_ssao != after.enable_housing_ssao {
            self.no_housing_ssao = false;
        }
        if before.enable_vfx != after.enable_vfx {
            self.no_vfx = false;
        }
        if before.legacy_vfx_hlsl != after.legacy_vfx_hlsl {
            self.legacy_vfx_hlsl = false;
        }
        if before.enable_lightshafts != after.enable_lightshafts {
            self.no_lightshafts = false;
        }
        if before.enable_light_flicker != after.enable_light_flicker {
            self.flicker = None;
        }
        if before.enable_sgb_anim != after.enable_sgb_anim {
            self.no_sgb_anim = false;
        }
        if before.enable_bloom != after.enable_bloom || before.glare_quality != after.glare_quality
        {
            self.no_bloom = false;
        }
        if before.enable_taa != after.enable_taa {
            self.no_taa = false;
        }
        if before.enable_fxaa != after.enable_fxaa {
            self.no_fxaa = false;
        }
        if before.enable_vignette != after.enable_vignette {
            self.vignette = false;
        }
        if before.enable_dof != after.enable_dof {
            self.dof = false;
        }
        if before.enable_godrays != after.enable_godrays {
            self.godrays = false;
        }
        if (before.gamma - after.gamma).abs() > 1e-4 {
            self.gamma = None;
        }
        if before.output_lut_mode != after.output_lut_mode {
            self.output_lut = None;
        }
        if (before.output_lut_strength - after.output_lut_strength).abs() > 1e-4 {
            self.output_lut_strength = None;
        }
        if before.max_fps != after.max_fps {
            self.max_fps = None;
        }
    }

    pub fn release_fov(&mut self) {
        self.fov_deg = None;
    }
}
