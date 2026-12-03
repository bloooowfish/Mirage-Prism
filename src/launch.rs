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
            territory: args.scene.territory,
            window_style: args.scene.window_style,
            window_stain: args.scene.window_stain,
            door_style: args.scene.door_style,
            door_stain: args.scene.door_stain,
            sgb_state: args.scene.sgb_state,
            light_level: args.render.light_level,
            eorzea_hour: args.scene.eorzea_time,
            weather: args.scene.weather,
            cli_no_housing_ssao: args.render.no_housing_ssao,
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
        options.atmosphere.light_level = effective.light_level;
        options.atmosphere.eorzea_hour = effective.eorzea_hour;
        options.atmosphere.weather_id = effective.weather_id.unwrap_or(default_weather);
        options.postfx.enable_housing_ssao = effective.enable_ssao;
    }

    /// An intentional input edits exactly the changed authored atmosphere fields and releases their preview overrides.
    pub fn user_atmosphere_edit(
        &mut self,
        authored: AtmosphereSettings,
        before: RenderOptions,
        after: RenderOptions,
    ) -> Option<AtmosphereSettings> {
        let mut next = authored;
        if before.atmosphere.light_level != after.atmosphere.light_level {
            self.light_level = None;
            next.light_level = after.atmosphere.light_level.min(5);
        }
        if before.atmosphere.eorzea_hour != after.atmosphere.eorzea_hour {
            self.eorzea_hour = None;
            next.eorzea_hour = after.atmosphere.eorzea_hour.rem_euclid(24.0);
        }
        if before.atmosphere.weather_id != after.atmosphere.weather_id {
            self.weather = None;
            next.weather_id = Some(after.atmosphere.weather_id);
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
    if before.scene.show_furniture != after.scene.show_furniture {
        graphics.show_furniture = after.scene.show_furniture;
    }
    if before.scene.enable_point_lights != after.scene.enable_point_lights {
        graphics.enable_point_lights = after.scene.enable_point_lights;
    }
    if before.shadow.omni_enabled != after.shadow.omni_enabled {
        graphics.enable_omni_shadows = after.shadow.omni_enabled;
    }
    if before.shadow.enabled != after.shadow.enabled {
        graphics.enable_shadows = after.shadow.enabled;
    }
    if before.shadow.softness != after.shadow.softness {
        graphics.shadow_softness = after.shadow.softness;
    }
    if before.shadow.resolution != after.shadow.resolution {
        graphics.shadow_resolution = after.shadow.resolution;
    }
    if before.shadow.cascades != after.shadow.cascades {
        graphics.shadow_cascades = after.shadow.cascades;
    }
    if before.shadow.light_limit != after.shadow.light_limit {
        graphics.shadow_light_limit = after.shadow.light_limit;
    }
    if before.postfx.enable_gtao != after.postfx.enable_gtao {
        graphics.enable_gtao = after.postfx.enable_gtao;
    }
    if before.postfx.gtao_quality != after.postfx.gtao_quality {
        graphics.gtao_quality = after.postfx.gtao_quality;
    }
    if before.postfx.ssr_quality != after.postfx.ssr_quality {
        graphics.ssr_quality = after.postfx.ssr_quality;
    }
    if before.scene.texture_anisotropy != after.scene.texture_anisotropy {
        graphics.texture_anisotropy = after.scene.texture_anisotropy;
    }
    if before.atmosphere.enable_wet_surfaces != after.atmosphere.enable_wet_surfaces {
        graphics.enable_wet_surfaces = after.atmosphere.enable_wet_surfaces;
    }
    if before.postfx.enable_taa != after.postfx.enable_taa {
        graphics.enable_taa = after.postfx.enable_taa;
    }
    if before.postfx.enable_fxaa != after.postfx.enable_fxaa {
        graphics.enable_fxaa = after.postfx.enable_fxaa;
    }
}

fn record_post_and_simulator_edits(
    graphics: &mut crate::settings::GraphicsSettings,
    before: RenderOptions,
    after: RenderOptions,
) {
    macro_rules! record_postfx {
        ($($field:ident),+ $(,)?) => {
            $(if before.postfx.$field != after.postfx.$field { graphics.$field = after.postfx.$field; })+
        };
    }
    macro_rules! record_scene {
        ($($field:ident),+ $(,)?) => {
            $(if before.scene.$field != after.scene.$field { graphics.$field = after.scene.$field; })+
        };
    }
    record_postfx!(
        enable_bloom,
        glare_quality,
        enable_housing_ssao,
        enable_vignette,
        enable_dof,
        enable_godrays,
        gamma,
        output_lut_mode,
        output_lut_strength,
    );
    record_scene!(
        enable_vfx,
        enable_lightshafts,
        enable_sgb_anim,
        sgb_anim_speed,
        enable_light_flicker,
        legacy_vfx_hlsl,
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
    if before.postfx.enable_bloom != after.postfx.enable_bloom && !after.postfx.enable_bloom {
        settings.graphics.glare_quality = GlareQuality::Off;
    } else if before.postfx.glare_quality != after.postfx.glare_quality {
        settings.graphics.enable_bloom = after.postfx.glare_quality != GlareQuality::Off;
    }
    if before.scene.max_fps != after.scene.max_fps {
        settings.display.max_fps = after.scene.max_fps;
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
        let flicker = if args.render.no_flicker {
            Some(false)
        } else if args.render.enable_flicker {
            Some(true)
        } else {
            None
        };
        Self {
            empty_room: args.scene.empty_room,
            no_point_lights: args.render.no_point_lights,
            gtao_quality: args
                .render
                .gtao_quality_explicit
                .then_some(args.render.gtao_quality),
            no_gtao: args.render.no_gtao,
            ssr_quality: args
                .render
                .ssr_quality_explicit
                .then_some(args.render.ssr_quality),
            no_shadows: args.render.no_shadows,
            no_omni_shadows: args.render.no_omni_shadows,
            no_housing_ssao: args.render.no_housing_ssao,
            no_vfx: args.render.no_vfx,
            legacy_vfx_hlsl: args.render.legacy_vfx_hlsl,
            no_lightshafts: args.render.no_lightshafts,
            flicker,
            no_sgb_anim: args.scene.no_sgb_anim,
            no_bloom: args.render.no_bloom,
            no_taa: args.render.no_taa,
            no_fxaa: args.render.no_fxaa,
            vignette: args.render.vignette,
            dof: args.render.dof,
            godrays: args.render.godrays,
            gamma: args.render.gamma_explicit.then_some(args.render.gamma),
            output_lut: args
                .render
                .output_lut_explicit
                .then_some(args.render.output_lut),
            output_lut_strength: args
                .render
                .output_lut_strength_explicit
                .then_some(args.render.output_lut_strength),
            max_fps: args.window.max_fps_explicit.then_some(args.window.max_fps),
            fov_deg: args.camera.fov_deg,
        }
    }

    pub fn apply_to_options(&self, opts: &mut RenderOptions, default_enable_ssao: bool) {
        opts.scene.show_furniture &= !self.empty_room;
        opts.scene.enable_point_lights &= !self.no_point_lights;
        if let Some(q) = self.gtao_quality {
            opts.postfx.gtao_quality = q;
            opts.postfx.enable_gtao = q != GtaoQuality::Off;
        }
        opts.postfx.enable_gtao &= !self.no_gtao;
        if let Some(q) = self.ssr_quality {
            opts.postfx.ssr_quality = q;
        }
        opts.shadow.enabled &= !self.no_shadows;
        opts.shadow.omni_enabled &= !self.no_omni_shadows;
        opts.postfx.enable_housing_ssao &= default_enable_ssao && !self.no_housing_ssao;
        opts.scene.enable_vfx &= !self.no_vfx;
        opts.scene.legacy_vfx_hlsl |= self.legacy_vfx_hlsl;
        opts.scene.enable_lightshafts &= !self.no_lightshafts;
        if let Some(flicker) = self.flicker {
            opts.scene.enable_light_flicker = flicker;
        }
        opts.scene.enable_sgb_anim &= !self.no_sgb_anim;
        if self.no_bloom {
            opts.postfx.enable_bloom = false;
            opts.postfx.glare_quality = GlareQuality::Off;
        }
        opts.postfx.enable_taa &= !self.no_taa;
        opts.postfx.enable_fxaa &= !self.no_fxaa;
        opts.postfx.enable_vignette |= self.vignette;
        opts.postfx.enable_dof |= self.dof;
        opts.postfx.enable_godrays |= self.godrays;
        if let Some(gamma) = self.gamma {
            opts.postfx.gamma = gamma;
        }
        if let Some(lut) = self.output_lut {
            opts.postfx.output_lut_mode = lut;
        }
        if let Some(strength) = self.output_lut_strength {
            opts.postfx.output_lut_strength = strength;
        }
        if let Some(fps) = self.max_fps {
            opts.scene.max_fps = fps;
        }
    }

    pub fn release_edited_options(&mut self, before: RenderOptions, after: RenderOptions) {
        if before.scene.show_furniture != after.scene.show_furniture {
            self.empty_room = false;
        }
        if before.scene.enable_point_lights != after.scene.enable_point_lights {
            self.no_point_lights = false;
        }
        if before.postfx.gtao_quality != after.postfx.gtao_quality {
            self.gtao_quality = None;
        }
        if before.postfx.enable_gtao != after.postfx.enable_gtao {
            self.no_gtao = false;
            if self.gtao_quality == Some(GtaoQuality::Off) {
                self.gtao_quality = None;
            }
        }
        if before.postfx.ssr_quality != after.postfx.ssr_quality {
            self.ssr_quality = None;
        }
        if before.shadow.enabled != after.shadow.enabled {
            self.no_shadows = false;
        }
        if before.shadow.omni_enabled != after.shadow.omni_enabled {
            self.no_omni_shadows = false;
        }
        if before.postfx.enable_housing_ssao != after.postfx.enable_housing_ssao {
            self.no_housing_ssao = false;
        }
        if before.scene.enable_vfx != after.scene.enable_vfx {
            self.no_vfx = false;
        }
        if before.scene.legacy_vfx_hlsl != after.scene.legacy_vfx_hlsl {
            self.legacy_vfx_hlsl = false;
        }
        if before.scene.enable_lightshafts != after.scene.enable_lightshafts {
            self.no_lightshafts = false;
        }
        if before.scene.enable_light_flicker != after.scene.enable_light_flicker {
            self.flicker = None;
        }
        if before.scene.enable_sgb_anim != after.scene.enable_sgb_anim {
            self.no_sgb_anim = false;
        }
        if before.postfx.enable_bloom != after.postfx.enable_bloom
            || before.postfx.glare_quality != after.postfx.glare_quality
        {
            self.no_bloom = false;
        }
        if before.postfx.enable_taa != after.postfx.enable_taa {
            self.no_taa = false;
        }
        if before.postfx.enable_fxaa != after.postfx.enable_fxaa {
            self.no_fxaa = false;
        }
        if before.postfx.enable_vignette != after.postfx.enable_vignette {
            self.vignette = false;
        }
        if before.postfx.enable_dof != after.postfx.enable_dof {
            self.dof = false;
        }
        if before.postfx.enable_godrays != after.postfx.enable_godrays {
            self.godrays = false;
        }
        if (before.postfx.gamma - after.postfx.gamma).abs() > 1e-4 {
            self.gamma = None;
        }
        if before.postfx.output_lut_mode != after.postfx.output_lut_mode {
            self.output_lut = None;
        }
        if (before.postfx.output_lut_strength - after.postfx.output_lut_strength).abs() > 1e-4 {
            self.output_lut_strength = None;
        }
        if before.scene.max_fps != after.scene.max_fps {
            self.max_fps = None;
        }
    }

    pub fn release_fov(&mut self) {
        self.fov_deg = None;
    }
}
