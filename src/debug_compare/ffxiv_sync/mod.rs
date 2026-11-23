mod decode;
pub mod options;
mod process_io;
pub mod signatures;
pub mod write_plan;

pub use decode::SyncedCameraSample;
#[cfg(test)]
pub use decode::{
    ClientGraphicsSample, ClientIndoorSample, ClientTimeSample, ClientUpscalerInfo,
    ClientWeatherSample, decode_client_time_block, decode_client_time_eorzea_hour,
    decode_env_manager_block, decode_game_main_territory_block, decode_graphics_config_block,
    decode_indoor_territory_block, decode_weather_manager_block,
    extract_camera_from_ffxiv_matrices,
};
#[cfg(test)]
pub use signatures::{
    CAM_MGR_AOB, ENV_MGR_AOB, FRAMEWORK_AOB, FfxivResolvedRvas, GAME_MAIN_AOB, GRAPHICS_CONFIG_AOB,
    HOUSING_MGR_AOB, WEATHER_MGR_AOB, count_aob_matches, parse_pe_text_section,
    resolve_cam_mgr_rva_from_pe_bytes, resolve_ffxiv_rvas_from_pe_bytes,
};
pub use write_plan::{ClientWriteControlState, WriteChannel};

use std::time::{Duration, Instant};

use crate::renderer::RenderOptions;

pub(crate) use self::process_io::find_ffxiv_pid;
use self::process_io::{
    AttachedProcess, execute_restore_ops, execute_write_ops, is_process_alive, read_live_sample,
    try_attach_ffxiv,
};
use self::write_plan::ClientWritePlanner;

pub struct FfxivCameraSync {
    attached: Option<AttachedProcess>,
    last_attach_attempt: Option<Instant>,
    last_status: String,
    consecutive_read_failures: u32,
    planner: ClientWritePlanner,
    write_status: Option<String>,
}

impl Default for FfxivCameraSync {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FfxivCameraSync {
    fn drop(&mut self) {
        self.restore_and_disable_write_control();
    }
}

impl FfxivCameraSync {
    pub fn new() -> Self {
        Self {
            attached: None,
            last_attach_attempt: None,
            last_status: "대기 중".to_string(),
            consecutive_read_failures: 0,
            planner: ClientWritePlanner::default(),
            write_status: None,
        }
    }

    pub fn is_attached(&self) -> bool {
        self.attached.is_some()
    }

    pub fn attached_pid(&self) -> Option<u32> {
        self.attached.as_ref().map(|p| p.pid)
    }

    pub fn status(&self) -> &str {
        &self.last_status
    }

    pub fn write_status(&self) -> Option<&str> {
        self.write_status.as_deref()
    }

    pub fn write_control(&self) -> &ClientWriteControlState {
        &self.planner.state
    }

    pub fn write_control_mut(&mut self) -> &mut ClientWriteControlState {
        &mut self.planner.state
    }

    pub fn is_write_control_enabled(&self) -> bool {
        self.planner.state.enabled
    }

    pub fn is_channel_write_owned(&self, channel: WriteChannel) -> bool {
        self.planner.is_channel_write_owned(channel)
    }

    pub fn has_active_overrides(&self) -> bool {
        self.planner.has_pending_overrides()
    }

    pub fn set_write_control_enabled(&mut self, enabled: bool) {
        if enabled == self.planner.state.enabled {
            return;
        }
        if enabled {
            if let Some(proc) = &mut self.attached {
                match proc.ensure_write_handle() {
                    Ok(_) => {
                        self.planner.state.enabled = true;
                        self.planner.clear_last_pushed();
                        self.write_status = Some("쓰기 제어 활성 (로컬 테스트 전용)".to_string());
                    }
                    Err(err) => {
                        self.planner.state.enabled = false;
                        self.write_status = Some(err);
                    }
                }
            } else {
                self.planner.state.enabled = false;
                self.write_status = Some("FFXIV 연결 후 쓰기 제어를 켤 수 있습니다".to_string());
            }
        } else {
            self.restore_and_disable_write_control();
        }
    }

    pub fn restore_and_disable_write_control(&mut self) {
        self.planner.state.enabled = false;
        let had_overrides = self.planner.has_pending_overrides();
        if let Some(proc) = &mut self.attached {
            if had_overrides && is_process_alive(proc.read_handle.0) {
                let has_indoor = proc.has_live_indoor();
                let ops = self.planner.plan_restore_all(has_indoor);
                match execute_restore_ops(proc, &ops) {
                    Ok(()) => {
                        self.write_status = Some("클라이언트 오버라이드 원복 완료".to_string());
                    }
                    Err(err) => {
                        self.write_status = Some(format!("원복 실패: {err}"));
                    }
                }
            } else {
                let _ = self.planner.plan_restore_all(false);
            }
            proc.drop_write_handle();
        } else {
            let _ = self.planner.plan_restore_all(false);
        }
    }

    pub fn detach(&mut self) {
        self.restore_and_disable_write_control();
        if self.attached.take().is_some() {
            self.last_status = "동기화 해제됨".to_string();
        }
        self.consecutive_read_failures = 0;
        self.last_attach_attempt = None;
    }

    pub fn poll(&mut self) -> Option<SyncedCameraSample> {
        if self.attached.is_none() {
            let now = Instant::now();
            if let Some(prev) = self.last_attach_attempt
                && now.duration_since(prev) < Duration::from_secs(1)
            {
                return None;
            }
            self.last_attach_attempt = Some(now);
            match try_attach_ffxiv() {
                Ok(proc) => {
                    self.last_status = format!("연결됨 (PID {})", proc.pid);
                    self.attached = Some(proc);
                    self.consecutive_read_failures = 0;
                }
                Err(msg) => {
                    self.last_status = msg;
                    return None;
                }
            }
        }

        let Some(proc) = &self.attached else {
            return None;
        };

        match read_live_sample(proc) {
            Ok(Some(sample)) => {
                self.consecutive_read_failures = 0;
                self.last_status =
                    format!("동기화 중 (PID {}, Cam[{}])", proc.pid, sample.camera_index);
                Some(sample)
            }
            Ok(None) => {
                self.consecutive_read_failures = 0;
                self.last_status = format!("연결됨 (PID {}, 활성 카메라 대기)", proc.pid);
                None
            }
            Err(reason) => {
                if !is_process_alive(proc.read_handle.0) {
                    self.planner.state.enabled = false;
                    let _ = self.planner.plan_restore_all(false);
                    self.attached = None;
                    self.consecutive_read_failures = 0;
                    self.last_status = "ffxiv_dx11.exe 종료됨 (재연결 대기)".to_string();
                } else {
                    self.consecutive_read_failures += 1;
                    self.last_status = reason;
                    if self.consecutive_read_failures >= 15 {
                        self.restore_and_disable_write_control();
                        self.attached = None;
                        self.consecutive_read_failures = 0;
                    }
                }
                None
            }
        }
    }

    pub fn push_writes(&mut self, sample: &SyncedCameraSample, options: &RenderOptions) {
        if !self.planner.state.enabled {
            return;
        }
        let Some(proc) = &mut self.attached else {
            return;
        };
        let ops = self.planner.plan_frame_writes(sample, options);
        if ops.is_empty() {
            return;
        }
        if let Err(err) = execute_write_ops(proc, &ops) {
            self.planner.clear_last_pushed();
            self.write_status = Some(err);
        } else {
            self.write_status = Some("클라이언트에 설정 반영됨".to_string());
        }
    }
}
