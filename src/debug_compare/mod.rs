pub mod capture;
mod clipboard;
pub(crate) use clipboard::copy_text as copy_text_to_clipboard;
pub mod ffxiv_sync;
pub mod ref_overlay;
mod ui;

use std::fmt::Write as _;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PCWSTR, PWSTR};

use self::ffxiv_sync::{FfxivCameraSync, SyncedCameraSample, WriteChannel};
use self::ref_overlay::{RefOverlayMode, RefOverlayPass, load_png_rgba8};
use crate::assets::env::WeatherCatalog;
use crate::renderer::RenderOptions;
use crate::renderer::camera::Camera;

#[derive(Clone, Debug, Default)]
pub struct DebugCompareInit {
    pub ref_image: Option<PathBuf>,
    pub sync_ffxiv: bool,
    pub pair_dir: PathBuf,
    pub weather_catalog: WeatherCatalog,
}

pub fn format_camera_cli_args(camera: &Camera) -> String {
    let look = camera.look_target(10.0);
    format!(
        "--cam {:.3},{:.3},{:.3} --look {:.3},{:.3},{:.3} --fov {:.2}",
        camera.pos.x,
        camera.pos.y,
        camera.pos.z,
        look.x,
        look.y,
        look.z,
        camera.hfov_deg()
    )
}

pub fn format_compare_cli_args(camera: &Camera, options: &RenderOptions) -> String {
    let mut s = format!(
        "{} --eorzea-time {:.2} --light-level {}",
        format_camera_cli_args(camera),
        options.eorzea_hour.rem_euclid(24.0),
        options.light_level.min(5),
    );
    if options.weather_id != 0 {
        let _ = write!(s, " --weather {}", options.weather_id);
    }
    if !options.enable_housing_ssao {
        s.push_str(" --no-housing-ssao");
    }
    s
}

pub fn format_debug_capture_filename(
    camera: &Camera,
    options: &RenderOptions,
    ts_ms: u128,
) -> String {
    let et_total_min = ((options.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32) % (24 * 60);
    let hh = et_total_min / 60;
    let mm = et_total_min % 60;
    let ui_bright = 5u8.saturating_sub(options.light_level.min(5));
    let ssao = u8::from(options.enable_housing_ssao);
    let weather_seg = if options.weather_id != 0 {
        format!("-w{}", options.weather_id)
    } else {
        String::new()
    };
    format!(
        "shot-et{hh:02}{mm:02}{weather_seg}-b{ui_bright}-ssao{ssao}-fov{:.1}-{ts_ms}.png",
        camera.hfov_deg()
    )
}

pub fn pick_png_file_dialog(hwnd: Option<HWND>) -> Option<PathBuf> {
    let filter: Vec<u16> = "PNG Images (*.png)\0*.png\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "레퍼런스 PNG 선택 (A/B 비교)"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut file_buf = vec![0u16; 4096];

    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd.unwrap_or_default(),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    // SAFETY: ofn references the live UTF-16 filter/title and writable file_buf for the entire modal call.
    if unsafe { GetOpenFileNameW(&mut ofn).as_bool() } {
        let nul = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        if nul > 0 {
            return Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..nul])));
        }
    }
    None
}

pub struct DebugCompareState {
    pub(super) sync_enabled: bool,
    pub(super) sync_client: FfxivCameraSync,
    pub(super) last_sync_sample: Option<SyncedCameraSample>,
    pub(super) weather_catalog: WeatherCatalog,
    last_app_weather_id: u16,
    pub(super) match_status: Option<String>,
    pub(super) overlay_mode: RefOverlayMode,
    pub(super) last_active_overlay_mode: RefOverlayMode,
    pub(super) overlay_opacity: f32,
    pub(super) overlay_split_x: f32,
    pub(super) overlay_diff_gain: f32,
    pub(super) ref_path_input: String,
    loaded_ref_path: Option<PathBuf>,
    pub(super) ref_status: String,
    pub(super) ref_overlay: RefOverlayPass,
    pub(super) last_copied_at: Option<Instant>,
    pub(super) clipboard_err: Option<String>,
    pub(super) auto_open_ui: bool,
    pub(super) pair_dir_input: String,
    pub(super) pair_auto_load_ref: bool,
    pub(super) pair_save_meta: bool,
    pub(super) f12_captures_pair: bool,
    pub(super) pair_status: Option<(bool, String)>,
}

impl DebugCompareState {
    pub fn new(device: &ID3D11Device, init: DebugCompareInit) -> Result<Self> {
        let ref_overlay = RefOverlayPass::new(device)?;
        let auto_open_ui = init.sync_ffxiv || init.ref_image.is_some();
        let default_pair_dir = if init.pair_dir.as_os_str().is_empty() {
            PathBuf::from("captures").join("AB-pair")
        } else {
            init.pair_dir
        };
        let mut state = Self {
            sync_enabled: init.sync_ffxiv,
            sync_client: FfxivCameraSync::new(),
            last_sync_sample: None,
            weather_catalog: init.weather_catalog,
            last_app_weather_id: 0,
            match_status: None,
            overlay_mode: RefOverlayMode::Off,
            last_active_overlay_mode: RefOverlayMode::OnionSkin,
            overlay_opacity: 0.5,
            overlay_split_x: 0.5,
            overlay_diff_gain: 4.0,
            ref_path_input: String::new(),
            loaded_ref_path: None,
            ref_status: "미로드 (PNG 파일을 드래그하거나 선택하세요)".to_string(),
            ref_overlay,
            last_copied_at: None,
            clipboard_err: None,
            auto_open_ui,
            pair_dir_input: default_pair_dir.display().to_string(),
            pair_auto_load_ref: true,
            pair_save_meta: true,
            f12_captures_pair: false,
            pair_status: None,
        };
        if let Some(ref_path) = init.ref_image {
            state.load_ref_image(device, &ref_path);
        }
        Ok(state)
    }

    pub(crate) fn restore_graphics(&mut self, device: &ID3D11Device) -> Result<()> {
        let reload_ref = self.loaded_ref_path.clone();
        let mode = self.overlay_mode;
        self.ref_overlay = RefOverlayPass::new(device)?;
        if let Some(path) = reload_ref {
            let input = self.ref_path_input.clone();
            self.load_ref_image(device, &path);
            self.ref_path_input = input;
            self.overlay_mode = mode;
        }
        Ok(())
    }

    pub fn load_ref_image(&mut self, device: &ID3D11Device, path: &Path) {
        self.ref_path_input = path.display().to_string();
        match load_png_rgba8(path) {
            Ok((w, h, rgba)) => self.set_captured_ref_rgba(device, path, w, h, &rgba),
            Err(err) => {
                self.ref_status = format!("로드 실패: {err:#}");
            }
        }
    }

    pub fn set_captured_ref_rgba(
        &mut self,
        device: &ID3D11Device,
        path: &Path,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) {
        self.ref_path_input = path.display().to_string();
        match self.ref_overlay.set_ref_rgba8(device, w, h, rgba) {
            Ok(()) => {
                self.loaded_ref_path = Some(path.to_path_buf());
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("image.png");
                self.ref_status = format!("로드됨: {name} ({w}x{h})");
                if self.overlay_mode == RefOverlayMode::Off {
                    self.overlay_mode = self.last_active_overlay_mode;
                }
                self.auto_open_ui = true;
            }
            Err(err) => {
                self.ref_status = format!("GPU 업로드 실패: {err:#}");
            }
        }
    }

    pub fn clear_ref_image(&mut self) {
        self.ref_overlay.clear_ref();
        self.loaded_ref_path = None;
        self.overlay_mode = RefOverlayMode::Off;
        self.ref_status = "해제됨".to_string();
    }

    pub fn poll_ffxiv_camera(&mut self, camera: &mut Camera, options: &mut RenderOptions) {
        if !self.sync_enabled {
            self.sync_client.detach();
            self.last_sync_sample = None;
            return;
        }
        if let Some(sample) = self.sync_client.poll() {
            camera.pos = sample.pos;
            camera.yaw = sample.yaw;
            camera.pitch = sample.pitch;
            camera.fov_y_rad = sample.fov_y_rad;
            self.apply_read_channels(&sample, options);
            self.sync_write_target_weather(options);
            self.sync_client.push_writes(&sample, options);
            self.last_sync_sample = Some(sample);
        } else if !self.sync_client.is_attached() {
            self.last_sync_sample = None;
        }
    }

    fn apply_read_channels(&self, sample: &SyncedCameraSample, options: &mut RenderOptions) {
        if !self.sync_client.is_channel_write_owned(WriteChannel::Time)
            && let Some(hour) = sample.eorzea_hour
        {
            options.eorzea_hour = hour;
        }
        if !self
            .sync_client
            .is_channel_write_owned(WriteChannel::Weather)
            && let Some(wid) = sample.weather_id
            && self.weather_catalog.supports(wid)
        {
            options.weather_id = wid;
        }
        if !self
            .sync_client
            .is_channel_write_owned(WriteChannel::LightLevel)
            && let Some(ll) = sample.light_level
        {
            options.light_level = ll;
        }
        if !self
            .sync_client
            .is_channel_write_owned(WriteChannel::HousingSsao)
            && let Some(ssao) = sample.housing_ssao
        {
            options.enable_housing_ssao = ssao;
        }
    }

    fn sync_write_target_weather(&mut self, options: &RenderOptions) {
        if self
            .sync_client
            .is_channel_write_owned(WriteChannel::Weather)
            && options.weather_id != 0
            && (options.weather_id != self.last_app_weather_id
                || self.sync_client.write_control().target_weather_id == 0)
        {
            self.sync_client.write_control_mut().target_weather_id = options.weather_id;
        }
        self.last_app_weather_id = options.weather_id;
    }

    pub fn is_sync_controlling_camera(&self) -> bool {
        self.sync_enabled && self.last_sync_sample.is_some()
    }

    pub fn is_sync_controlling_eorzea_time(&self) -> bool {
        self.sync_enabled
            && !self.sync_client.is_channel_write_owned(WriteChannel::Time)
            && self
                .last_sync_sample
                .is_some_and(|s| s.eorzea_hour.is_some())
    }

    pub fn is_sync_controlling_lighting(&self) -> bool {
        self.sync_enabled
            && !self
                .sync_client
                .is_channel_write_owned(WriteChannel::LightLevel)
            && self
                .last_sync_sample
                .is_some_and(|s| s.light_level.is_some())
    }

    pub fn is_sync_controlling_housing_ssao(&self) -> bool {
        self.sync_enabled
            && !self
                .sync_client
                .is_channel_write_owned(WriteChannel::HousingSsao)
            && self
                .last_sync_sample
                .is_some_and(|s| s.housing_ssao.is_some())
    }

    pub fn is_sync_controlling_weather(&self) -> bool {
        self.sync_enabled
            && !self
                .sync_client
                .is_channel_write_owned(WriteChannel::Weather)
            && self
                .last_sync_sample
                .and_then(|s| s.weather_id)
                .is_some_and(|w| self.weather_catalog.supports(w))
    }

    pub fn is_write_control_enabled(&self) -> bool {
        self.sync_enabled && self.sync_client.is_write_control_enabled()
    }

    pub fn is_sync_enabled(&self) -> bool {
        self.sync_enabled
    }

    pub fn set_sync_enabled(&mut self, enabled: bool) {
        self.sync_enabled = enabled;
        if !enabled {
            self.sync_client.detach();
            self.last_sync_sample = None;
        }
    }

    pub fn toggle_sync(&mut self) {
        self.set_sync_enabled(!self.sync_enabled);
    }

    pub fn toggle_overlay(&mut self) {
        if !self.ref_overlay.has_ref() {
            return;
        }
        if self.overlay_mode == RefOverlayMode::Off {
            self.overlay_mode = self.last_active_overlay_mode;
        } else {
            self.last_active_overlay_mode = self.overlay_mode;
            self.overlay_mode = RefOverlayMode::Off;
        }
    }

    pub fn is_overlay_active(&self) -> bool {
        self.overlay_mode != RefOverlayMode::Off && self.ref_overlay.has_ref()
    }

    pub fn render_overlay(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        rtv: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.ref_overlay.draw(
            device,
            ctx,
            rtv,
            width,
            height,
            self.overlay_mode,
            self.overlay_opacity,
            self.overlay_split_x,
            self.overlay_diff_gain,
        )
    }

    pub fn draw_ui(
        &mut self,
        ui: &mut egui::Ui,
        device: &ID3D11Device,
        camera: &Camera,
        options: &mut RenderOptions,
        viewport_size: [u32; 2],
    ) -> Option<CompareRequest> {
        ui::draw_debug_compare_panel(self, ui, device, camera, options, viewport_size)
    }

    pub fn copied(&mut self, result: Result<()>) {
        self.last_copied_at = result.is_ok().then(Instant::now);
        self.clipboard_err = result.err().map(|err| format!("복사 실패: {err:#}"));
    }

    pub fn f12_captures_pair(&self) -> bool {
        self.f12_captures_pair
    }

    pub fn pair_output_dir(&self) -> PathBuf {
        let trimmed = self.pair_dir_input.trim().trim_matches('"');
        if trimmed.is_empty() {
            PathBuf::from("captures").join("AB-pair")
        } else {
            PathBuf::from(trimmed)
        }
    }

    pub fn set_pair_output_dir(&mut self, dir: &Path) {
        self.pair_dir_input = dir.display().to_string();
    }

    pub fn capture_ab_pair(
        &mut self,
        device: &ID3D11Device,
        renderer: &crate::renderer::Renderer,
        camera: &Camera,
        options: &RenderOptions,
    ) -> Result<()> {
        if let Err(err) = self.capture_ab_pair_inner(device, renderer, camera, options) {
            self.pair_status = Some((false, format!("촬영 실패: {err:#}")));
            return Err(err);
        }
        Ok(())
    }

    fn capture_ab_pair_inner(
        &mut self,
        device: &ID3D11Device,
        renderer: &crate::renderer::Renderer,
        camera: &Camera,
        options: &RenderOptions,
    ) -> Result<()> {
        // Capture FFXIV first while Mirage Prism's clean backbuffer is already rendered in VRAM.
        let game = capture::capture_ffxiv_client_rgba(self.sync_client.attached_pid())?;
        let out_dir = self.pair_output_dir();
        std::fs::create_dir_all(&out_dir)?;

        let seq = capture::scan_next_pair_sequence(&out_dir);
        let stem = capture::format_pair_stem(seq, camera, options);
        let game_file = format!("{stem}-game.png");
        let app_file = format!("{stem}-app.png");
        let game_path = out_dir.join(&game_file);
        let app_path = out_dir.join(&app_file);

        crate::screenshot::save_renderer_png(renderer, &app_path)?;
        capture::save_rgba_png(&game_path, game.width, game.height, &game.rgba)?;

        let (_, _, _, app_w, app_h) = renderer.present_ui_targets();
        if self.pair_save_meta {
            let meta_path = out_dir.join(format!("{stem}-meta.txt"));
            let meta = capture::format_pair_metadata(&capture::PairMetadataInput {
                seq,
                stem: &stem,
                game_file: &game_file,
                app_file: &app_file,
                game_dims: [game.width, game.height],
                app_dims: [app_w, app_h],
                capture_method: game.method,
                sync_enabled: self.sync_enabled,
                write_control_enabled: self.is_write_control_enabled(),
                camera,
                options,
                weather_catalog: &self.weather_catalog,
                client_sample: self.last_sync_sample.as_ref(),
                adapted_lum: renderer.captured_adapt_lum(options),
            });
            std::fs::write(&meta_path, meta)?;
        }

        if self.pair_auto_load_ref {
            self.set_captured_ref_rgba(device, &game_path, game.width, game.height, &game.rgba);
        }

        println!(
            "[debug-compare] saved A/B pair #{seq:03}: game={} ({}x{}, {}) app={} ({app_w}x{app_h})",
            game_path.display(),
            game.width,
            game.height,
            game.method.label(),
            app_path.display(),
        );
        self.pair_status = Some((
            true,
            format!(
                "저장 완료 #{seq:03} (game {}x{} [{}] / app {app_w}x{app_h})",
                game.width,
                game.height,
                game.method.label()
            ),
        ));
        Ok(())
    }
}

pub enum CompareRequest {
    PickPng,
    Copy(String),
    FitWindowedAspect(f32),
    FitBorderlessAspect(f32),
    CapturePair,
    PickPairDir,
}
