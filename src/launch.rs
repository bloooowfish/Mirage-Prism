use std::borrow::Cow;

use crate::assets::env::WeatherCatalog;
use crate::cli::CliArgs;
use crate::editor::delta::SceneDelta;
use crate::editor::document::{AtmosphereSettings, PresetDocument};
use crate::editor::scene_adapter::SceneInput;
use crate::renderer::RenderOptions;
use crate::scene::{ids::FixtureSlot, resolve_shell_territory};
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
    disable_housing_ssao: bool,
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
            disable_housing_ssao: args.no_housing_ssao || !enable_housing_ssao,
        }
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
        input.enable_ssao &= !self.disable_housing_ssao;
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
                eprintln!(
                    "[mirage-prism] weather {id} unavailable in this territory; using zone default {default_weather}"
                );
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
            enable_ssao: authored.enable_ssao && !self.disable_housing_ssao,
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

    /// An intentional input edits exactly the changed fields and releases their preview overrides.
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
        if before.enable_housing_ssao != after.enable_housing_ssao {
            self.disable_housing_ssao = !after.enable_housing_ssao;
            next.enable_ssao = after.enable_housing_ssao;
        }
        (next != authored).then_some(next)
    }

    pub fn reset_graphics(&mut self) {
        self.disable_housing_ssao = false;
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

/// Apply only fields changed by a user control. The effective state can also contain CLI or scene defaults.
pub fn record_graphics_edit(
    settings: &mut AppSettings,
    before: RenderOptions,
    after: RenderOptions,
) {
    macro_rules! record {
        ($($field:ident),+ $(,)?) => {
            $(if before.$field != after.$field { settings.graphics.$field = after.$field; })+
        };
    }
    record!(
        show_furniture,
        enable_point_lights,
        enable_omni_shadows,
        enable_shadows,
        enable_gtao,
        gtao_quality,
        ssr_quality,
        enable_taa,
        enable_fxaa,
        enable_bloom,
        enable_housing_ssao,
        enable_vignette,
        enable_vfx,
        enable_lightshafts,
        enable_sgb_anim,
        sgb_anim_speed,
        enable_light_flicker,
        legacy_vfx_hlsl
    );
    if before.max_fps != after.max_fps {
        settings.display.max_fps = after.max_fps;
    }
}
