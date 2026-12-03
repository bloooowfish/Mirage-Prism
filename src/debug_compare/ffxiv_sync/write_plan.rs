use crate::renderer::{RenderOptions, light_level_scale};

use super::decode::{
    OFF_FRAMEWORK_CLIENT_TIME, OFF_GC_HOUSING_SSAO_ENABLE, OFF_INDOOR_BRIGHTNESS,
    OFF_INDOOR_CUR_REL, OFF_INDOOR_SSAO_REL, OFF_INDOOR_TRANSITIONING_REL,
    OFF_WM_INSTANT_TRANSITION_ONCE, OFF_WM_SLOT0_START, SyncedCameraSample,
};

const OFF_FW_EORZEA_TIME_OVERRIDE: u64 = (OFF_FRAMEWORK_CLIENT_TIME + 0x30) as u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteChannel {
    Time,
    Weather,
    LightLevel,
    HousingSsao,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteTarget {
    Framework,
    WeatherManager,
    GraphicsConfig,
    IndoorTerritory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteOp {
    pub target: WriteTarget,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientWriteControlState {
    pub enabled: bool,
    pub push_time: bool,
    pub push_weather: bool,
    pub push_light_level: bool,
    pub push_housing_ssao: bool,
    pub target_weather_id: u16,
}

impl Default for ClientWriteControlState {
    fn default() -> Self {
        Self {
            enabled: false,
            push_time: true,
            push_weather: true,
            push_light_level: true,
            push_housing_ssao: true,
            target_weather_id: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientOriginalSnapshot {
    pub time_raw_9b: Option<[u8; 9]>,
    pub weather_slot0_12b: Option<[u8; 12]>,
    pub indoor_light_level: Option<u8>,
    pub graphics_housing_ssao: Option<u8>,
    pub indoor_housing_ssao: Option<u8>,
}

impl ClientOriginalSnapshot {
    pub fn has_any(&self) -> bool {
        self.time_raw_9b.is_some()
            || self.weather_slot0_12b.is_some()
            || self.indoor_light_level.is_some()
            || self.graphics_housing_ssao.is_some()
            || self.indoor_housing_ssao.is_some()
    }
}

/// Retail 7.58 `Framework::ClientTime` (`0x140b0e75f` / `0x140e14872`):
/// preserves the non-negative Eorzea day base so `EorzeaTimeOverride` stays a valid positive
/// timestamp for unsigned 64-bit division in `WeatherManager::UpdateTime`.
pub fn encode_eorzea_time_override_val(base_eorzea_sec: i64, hour: f32) -> i64 {
    let base = base_eorzea_sec.max(0);
    let day_base = (base / 86_400) * 86_400;
    let sec_of_day = ((hour.rem_euclid(24.0) * 3600.0).round() as i64).rem_euclid(86_400);
    day_base + sec_of_day
}

pub fn build_time_apply_ops(override_val: i64, already_overridden: bool) -> Vec<WriteOp> {
    let val = override_val.max(0);
    let mut bytes = Vec::with_capacity(if already_overridden { 8 } else { 9 });
    bytes.extend_from_slice(&val.to_le_bytes());
    if !already_overridden {
        bytes.push(1u8);
    }
    vec![WriteOp {
        target: WriteTarget::Framework,
        offset: OFF_FW_EORZEA_TIME_OVERRIDE,
        bytes,
    }]
}

/// Restores ALL 9 bytes at `Framework + 0x17A0..+0x17A9` (`EorzeaTimeOverride` + `IsEorzeaTimeOverridden`).
/// Critical: clearing only `+0x17A8` while leaving `+0x17A0 != 0` triggers the `0x140e14812` additive delta trap.
pub fn build_time_restore_ops(orig_raw_9b: [u8; 9]) -> Vec<WriteOp> {
    vec![WriteOp {
        target: WriteTarget::Framework,
        offset: OFF_FW_EORZEA_TIME_OVERRIDE,
        bytes: orig_raw_9b.to_vec(),
    }]
}

/// Mirrors Retail 7.58 `WeatherManager::SetSlotWeather(0)` (`0x140e14a10`):
/// Priority-0 slot (`_weathers[0]` at `+0x18`) beats GPose (slot 1) and forced-weather zones.
pub fn build_weather_apply_ops(weather_id: u8) -> Vec<WriteOp> {
    if weather_id == 0 {
        return Vec::new();
    }
    let mut slot0 = [0u8; 12];
    slot0[0] = weather_id; // +0x20 NextWeatherId
    slot0[1] = weather_id; // +0x21 CurrentWeatherId (activates Slot 0)
    // +0x24 DaytimeFadeTimeLeft = 0.0f, +0x28 DaytimeFadeLength = 0.0f (already zeroed)
    vec![
        WriteOp {
            target: WriteTarget::WeatherManager,
            offset: OFF_WM_SLOT0_START as u64,
            bytes: slot0.to_vec(),
        },
        WriteOp {
            target: WriteTarget::WeatherManager,
            offset: OFF_WM_INSTANT_TRANSITION_ONCE as u64,
            bytes: vec![1u8, 1u8], // +0x69 InstantTransitionOnce = 1, +0x6A ForceApplyOnce = 1
        },
    ]
}

/// Mirrors Retail 7.58 `WeatherManager::ClearSlotWeather(0)` (`0x140e14a40`) with instant revert.
pub fn build_weather_restore_ops(orig_slot0_12b: [u8; 12]) -> Vec<WriteOp> {
    vec![
        WriteOp {
            target: WriteTarget::WeatherManager,
            offset: OFF_WM_SLOT0_START as u64,
            bytes: orig_slot0_12b.to_vec(),
        },
        WriteOp {
            target: WriteTarget::WeatherManager,
            offset: OFF_WM_INSTANT_TRANSITION_ONCE as u64,
            bytes: vec![1u8, 1u8],
        },
    ]
}

/// Race-free 2-step recipe for Retail 7.58 `IndoorTerritory::Update` (`0x140e38860..0x140e38923`):
/// ensures `BrightnessCurrent != BrightnessTarget` so `0x140e3889a` does not skip `0x1406f3e20(target)`,
/// and writes `IsBrightnessTransitioning = 1` strictly LAST.
pub fn build_indoor_brightness_ops(light_level: u8) -> Vec<WriteOp> {
    let level = light_level.min(5);
    let target = light_level_scale(level);
    let (start_cur, speed) = if target > 0.0 {
        (target - 0.001f32, 1000.0f32)
    } else {
        (0.001f32, -1000.0f32)
    };
    let mut floats = Vec::with_capacity(12);
    floats.extend_from_slice(&start_cur.to_le_bytes());
    floats.extend_from_slice(&target.to_le_bytes());
    floats.extend_from_slice(&speed.to_le_bytes());
    vec![
        WriteOp {
            target: WriteTarget::IndoorTerritory,
            offset: OFF_INDOOR_BRIGHTNESS as u64,
            bytes: vec![level],
        },
        WriteOp {
            target: WriteTarget::IndoorTerritory,
            offset: (OFF_INDOOR_BRIGHTNESS + OFF_INDOOR_CUR_REL) as u64,
            bytes: floats,
        },
        WriteOp {
            target: WriteTarget::IndoorTerritory,
            offset: (OFF_INDOOR_BRIGHTNESS + OFF_INDOOR_TRANSITIONING_REL) as u64,
            bytes: vec![1u8],
        },
    ]
}

/// Retail 7.58 `SetHousingSSAOEnable` (`0x1406f3f40`): direct byte write to `GraphicsConfig + 0x65`
/// (NO `UpdateFlags` bit needed; read per-frame at `0x140452813` & `0x14045477e`), plus coherent
/// mirror write to `IndoorTerritory + 0x128E4` when indoors.
pub fn build_housing_ssao_ops(enable: bool, has_indoor: bool) -> Vec<WriteOp> {
    let val = u8::from(enable);
    let mut ops = vec![WriteOp {
        target: WriteTarget::GraphicsConfig,
        offset: OFF_GC_HOUSING_SSAO_ENABLE as u64,
        bytes: vec![val],
    }];
    if has_indoor {
        ops.push(WriteOp {
            target: WriteTarget::IndoorTerritory,
            offset: (OFF_INDOOR_BRIGHTNESS + OFF_INDOOR_SSAO_REL) as u64,
            bytes: vec![val],
        });
    }
    ops
}

pub fn build_housing_ssao_restore_ops(
    orig_gc: Option<u8>,
    orig_indoor: Option<u8>,
    has_indoor: bool,
) -> Vec<WriteOp> {
    let mut ops = Vec::new();
    if let Some(gc_val) = orig_gc {
        ops.push(WriteOp {
            target: WriteTarget::GraphicsConfig,
            offset: OFF_GC_HOUSING_SSAO_ENABLE as u64,
            bytes: vec![gc_val],
        });
    }
    if has_indoor && let Some(it_val) = orig_indoor {
        ops.push(WriteOp {
            target: WriteTarget::IndoorTerritory,
            offset: (OFF_INDOOR_BRIGHTNESS + OFF_INDOOR_SSAO_REL) as u64,
            bytes: vec![it_val],
        });
    }
    ops
}

#[derive(Clone, Debug, Default)]
pub struct ClientWritePlanner {
    pub state: ClientWriteControlState,
    pub snapshot: ClientOriginalSnapshot,
    last_pushed_time_sec: Option<i64>,
    last_pushed_weather: Option<u8>,
    last_pushed_light_level: Option<u8>,
    last_pushed_housing_ssao: Option<bool>,
}

impl ClientWritePlanner {
    pub fn is_channel_write_owned(&self, channel: WriteChannel) -> bool {
        if !self.state.enabled {
            return false;
        }
        match channel {
            WriteChannel::Time => self.state.push_time,
            WriteChannel::Weather => self.state.push_weather,
            WriteChannel::LightLevel => self.state.push_light_level,
            WriteChannel::HousingSsao => self.state.push_housing_ssao,
        }
    }

    pub fn has_pending_overrides(&self) -> bool {
        self.snapshot.has_any()
    }

    pub fn clear_last_pushed(&mut self) {
        self.last_pushed_time_sec = None;
        self.last_pushed_weather = None;
        self.last_pushed_light_level = None;
        self.last_pushed_housing_ssao = None;
    }

    pub fn plan_frame_writes(
        &mut self,
        sample: &SyncedCameraSample,
        options: &RenderOptions,
    ) -> Vec<WriteOp> {
        if !self.state.enabled {
            return Vec::new();
        }
        let mut ops = Vec::new();
        self.plan_time_channel(sample, options, &mut ops);
        self.plan_weather_channel(sample, options, &mut ops);
        self.plan_light_channel(sample, options, &mut ops);
        self.plan_ssao_channel(sample, options, &mut ops);
        ops
    }

    pub fn plan_restore_all(&mut self, has_indoor: bool) -> Vec<WriteOp> {
        let mut ops = Vec::new();
        if let Some(orig_time) = self.snapshot.time_raw_9b.take() {
            ops.extend(build_time_restore_ops(orig_time));
        }
        if let Some(orig_slot0) = self.snapshot.weather_slot0_12b.take() {
            ops.extend(build_weather_restore_ops(orig_slot0));
        }
        if let Some(orig_ll) = self.snapshot.indoor_light_level.take()
            && has_indoor
        {
            ops.extend(build_indoor_brightness_ops(orig_ll));
        }
        let orig_gc = self.snapshot.graphics_housing_ssao.take();
        let orig_it = self.snapshot.indoor_housing_ssao.take();
        ops.extend(build_housing_ssao_restore_ops(orig_gc, orig_it, has_indoor));
        self.clear_last_pushed();
        ops
    }

    fn plan_time_channel(
        &mut self,
        sample: &SyncedCameraSample,
        options: &RenderOptions,
        ops: &mut Vec<WriteOp>,
    ) {
        if !self.state.push_time {
            if let Some(orig) = self.snapshot.time_raw_9b.take() {
                ops.extend(build_time_restore_ops(orig));
            }
            self.last_pushed_time_sec = None;
            return;
        }
        let Some(ct) = sample.client_time else {
            return;
        };
        if self.snapshot.time_raw_9b.is_none() {
            self.snapshot.time_raw_9b = Some(ct.raw_override_9b);
        }
        let desired =
            encode_eorzea_time_override_val(ct.base_eorzea_sec(), options.atmosphere.eorzea_hour);
        if self.last_pushed_time_sec != Some(desired) || !ct.is_eorzea_time_overridden {
            let already_overridden =
                self.last_pushed_time_sec.is_some() && ct.is_eorzea_time_overridden;
            ops.extend(build_time_apply_ops(desired, already_overridden));
            self.last_pushed_time_sec = Some(desired);
        }
    }

    fn plan_weather_channel(
        &mut self,
        sample: &SyncedCameraSample,
        options: &RenderOptions,
        ops: &mut Vec<WriteOp>,
    ) {
        if !self.state.push_weather {
            if let Some(orig) = self.snapshot.weather_slot0_12b.take() {
                ops.extend(build_weather_restore_ops(orig));
            }
            self.last_pushed_weather = None;
            return;
        }
        let Some(wm) = sample.weather else {
            return;
        };
        let desired_u16 = if self.state.target_weather_id != 0 {
            self.state.target_weather_id
        } else {
            options.atmosphere.weather_id
        };
        let Ok(desired) = u8::try_from(desired_u16) else {
            return;
        };
        if desired == 0 {
            return;
        }
        if self.snapshot.weather_slot0_12b.is_none() {
            self.snapshot.weather_slot0_12b = Some(wm.slot0_raw_12b);
        }
        if self.last_pushed_weather != Some(desired) {
            ops.extend(build_weather_apply_ops(desired));
            self.last_pushed_weather = Some(desired);
        }
    }

    fn plan_light_channel(
        &mut self,
        sample: &SyncedCameraSample,
        options: &RenderOptions,
        ops: &mut Vec<WriteOp>,
    ) {
        let has_indoor = sample.indoor.is_some();
        if !self.state.push_light_level {
            if let Some(orig) = self.snapshot.indoor_light_level.take()
                && has_indoor
            {
                ops.extend(build_indoor_brightness_ops(orig));
            }
            self.last_pushed_light_level = None;
            return;
        }
        let Some(indoor) = sample.indoor else {
            return;
        };
        if self.snapshot.indoor_light_level.is_none() {
            self.snapshot.indoor_light_level = Some(indoor.inverted_brightness);
        }
        let desired = options.atmosphere.light_level.min(5);
        if self.last_pushed_light_level != Some(desired) {
            ops.extend(build_indoor_brightness_ops(desired));
            self.last_pushed_light_level = Some(desired);
        }
    }

    fn plan_ssao_channel(
        &mut self,
        sample: &SyncedCameraSample,
        options: &RenderOptions,
        ops: &mut Vec<WriteOp>,
    ) {
        let has_indoor = sample.indoor.is_some();
        if !self.state.push_housing_ssao {
            let orig_gc = self.snapshot.graphics_housing_ssao.take();
            let orig_it = self.snapshot.indoor_housing_ssao.take();
            ops.extend(build_housing_ssao_restore_ops(orig_gc, orig_it, has_indoor));
            self.last_pushed_housing_ssao = None;
            return;
        }
        if sample.graphics.is_none() && !has_indoor {
            return;
        }
        if self.snapshot.graphics_housing_ssao.is_none()
            && let Some(g) = sample.graphics
        {
            self.snapshot.graphics_housing_ssao = Some(u8::from(g.housing_ssao_enable));
        }
        if self.snapshot.indoor_housing_ssao.is_none()
            && let Some(it) = sample.indoor
        {
            self.snapshot.indoor_housing_ssao = Some(u8::from(it.housing_ssao_enable));
        }
        let desired = options.postfx.enable_housing_ssao;
        if self.last_pushed_housing_ssao != Some(desired) {
            ops.extend(build_housing_ssao_ops(desired, has_indoor));
            self.last_pushed_housing_ssao = Some(desired);
        }
    }
}
