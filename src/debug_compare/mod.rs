pub mod ffxiv_sync;
pub mod ref_overlay;

use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PCWSTR, PWSTR};

use self::ffxiv_sync::{FfxivCameraSync, SyncedCameraSample};
use self::ref_overlay::{RefOverlayMode, RefOverlayPass, load_png_rgba8};
use crate::renderer::RenderOptions;
use crate::renderer::camera::{Camera, vfov_rad_to_hfov16x9_deg};

const CF_UNICODETEXT_ID: u32 = 13;

#[derive(Clone, Debug, Default)]
pub struct DebugCompareInit {
    pub ref_image: Option<PathBuf>,
    pub sync_ffxiv: bool,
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
    format!(
        "shot-et{hh:02}{mm:02}-b{ui_bright}-ssao{ssao}-fov{:.1}-{ts_ms}.png",
        camera.hfov_deg()
    )
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: The guard is created only after OpenClipboard succeeds and closes it on this thread.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

#[expect(
    clippy::undocumented_unsafe_blocks,
    reason = "remediation: review clipboard ownership and HGLOBAL transfer when passing the owner HWND"
)]
pub fn copy_text_to_clipboard(text: &str) -> Result<()> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * size_of::<u16>();

    let hmem =
        unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) }.context("GlobalAlloc (클립보드) 실패")?;
    let ptr = unsafe { GlobalLock(hmem) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(anyhow!("GlobalLock (클립보드) 실패"));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
        let _ = GlobalUnlock(hmem);
    }

    if let Err(e) = unsafe { OpenClipboard(None) } {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(anyhow!("OpenClipboard 실패: {e}"));
    }
    let _guard = ClipboardGuard;

    if let Err(e) = unsafe { EmptyClipboard() } {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(anyhow!("EmptyClipboard 실패: {e}"));
    }

    if let Err(e) = unsafe { SetClipboardData(CF_UNICODETEXT_ID, Some(HANDLE(hmem.0))) } {
        unsafe {
            let _ = GlobalFree(Some(hmem));
        }
        return Err(anyhow!("SetClipboardData 실패: {e}"));
    }

    // Ownership transferred to Windows clipboard on success; do not GlobalFree.
    Ok(())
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
    sync_enabled: bool,
    sync_client: FfxivCameraSync,
    last_sync_sample: Option<SyncedCameraSample>,
    overlay_mode: RefOverlayMode,
    last_active_overlay_mode: RefOverlayMode,
    overlay_opacity: f32,
    overlay_split_x: f32,
    overlay_diff_gain: f32,
    ref_path_input: String,
    ref_status: String,
    ref_overlay: RefOverlayPass,
    last_copied_at: Option<Instant>,
    clipboard_err: Option<String>,
    auto_open_ui: bool,
}

impl DebugCompareState {
    pub fn new(device: &ID3D11Device, init: DebugCompareInit) -> Result<Self> {
        let ref_overlay = RefOverlayPass::new(device)?;
        let auto_open_ui = init.sync_ffxiv || init.ref_image.is_some();
        let mut state = Self {
            sync_enabled: init.sync_ffxiv,
            sync_client: FfxivCameraSync::new(),
            last_sync_sample: None,
            overlay_mode: RefOverlayMode::Off,
            last_active_overlay_mode: RefOverlayMode::OnionSkin,
            overlay_opacity: 0.5,
            overlay_split_x: 0.5,
            overlay_diff_gain: 4.0,
            ref_path_input: String::new(),
            ref_status: "미로드 (PNG 파일을 드래그하거나 선택하세요)".to_string(),
            ref_overlay,
            last_copied_at: None,
            clipboard_err: None,
            auto_open_ui,
        };
        if let Some(ref_path) = init.ref_image {
            state.load_ref_image(device, &ref_path);
        }
        Ok(state)
    }

    pub fn load_ref_image(&mut self, device: &ID3D11Device, path: &Path) {
        self.ref_path_input = path.display().to_string();
        match load_png_rgba8(path) {
            Ok((w, h, rgba)) => match self.ref_overlay.set_ref_rgba8(device, w, h, &rgba) {
                Ok(()) => {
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
            },
            Err(err) => {
                self.ref_status = format!("로드 실패: {err:#}");
            }
        }
    }

    pub fn clear_ref_image(&mut self) {
        self.ref_overlay.clear_ref();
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
            if let Some(hour) = sample.eorzea_hour {
                options.eorzea_hour = hour;
            }
            if let Some(ll) = sample.light_level {
                options.light_level = ll;
            }
            if let Some(ssao) = sample.housing_ssao {
                options.enable_housing_ssao = ssao;
            }
            self.last_sync_sample = Some(sample);
        } else if !self.sync_client.is_attached() {
            self.last_sync_sample = None;
        }
    }

    pub fn is_sync_controlling_camera(&self) -> bool {
        self.sync_enabled && self.last_sync_sample.is_some()
    }

    pub fn is_sync_controlling_eorzea_time(&self) -> bool {
        self.sync_enabled
            && self
                .last_sync_sample
                .is_some_and(|s| s.eorzea_hour.is_some())
    }

    pub fn is_sync_controlling_lighting(&self) -> bool {
        self.sync_enabled
            && self
                .last_sync_sample
                .is_some_and(|s| s.light_level.is_some())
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

    #[expect(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        reason = "remediation: move modal and clipboard requests out of the comparison panel"
    )]
    pub fn draw_ui(
        &mut self,
        ui: &mut egui::Ui,
        device: &ID3D11Device,
        hwnd: HWND,
        camera: &Camera,
        options: &RenderOptions,
        viewport_w: u32,
        viewport_h: u32,
    ) {
        ui.separator();
        let header = egui::CollapsingHeader::new("[DEBUG] 인게임 A/B 비교 도구")
            .default_open(self.auto_open_ui || self.sync_enabled || self.ref_overlay.has_ref());
        header.show(ui, |ui| {
            let mut sync = self.sync_enabled;
            if ui
                .checkbox(&mut sync, "FFXIV 카메라 실시간 동기화 (Read-Only) [F10]")
                .changed()
            {
                self.set_sync_enabled(sync);
            }
            ui.label(format!("상태: {}", self.sync_client.status()));

            if let Some(sample) = self.last_sync_sample {
                ui.label(format!(
                    "FFXIV: Pos({:.2}, {:.2}, {:.2}) | FOV {:.1}° (v {:.1}° / {:.3} rad) | Aspect {:.3}",
                    sample.pos.x,
                    sample.pos.y,
                    sample.pos.z,
                    vfov_rad_to_hfov16x9_deg(sample.fov_y_rad),
                    sample.fov_y_rad.to_degrees(),
                    sample.fov_y_rad,
                    sample.aspect
                ));
                let vp_aspect = viewport_w.max(1) as f32 / viewport_h.max(1) as f32;
                let aspect_rel_diff = ((sample.aspect - vp_aspect) / vp_aspect).abs();
                if aspect_rel_diff > 0.02 {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        format!(
                            "창 종횡비 불일치: FFXIV {:.3} vs 뷰포트 {:.3}",
                            sample.aspect, vp_aspect
                        ),
                    );
                }
                if sample.roll_deg.abs() > 0.5 {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        format!(
                            "FFXIV 카메라 Roll 기울어짐: {:.1}° (현재 뷰어는 Roll=0)",
                            sample.roll_deg
                        ),
                    );
                }
                let et_str = match sample.eorzea_hour {
                    Some(hr) => {
                        let mins = ((hr.rem_euclid(24.0) * 60.0).round() as u32) % (24 * 60);
                        format!("ET {:02}:{:02}", mins / 60, mins % 60)
                    }
                    None => "ET -".to_string(),
                };
                let light_str = match sample.light_level {
                    Some(ll) => format!("실내 밝기 {} (lv {})", 5u8.saturating_sub(ll.min(5)), ll),
                    None => "실내 밝기 -".to_string(),
                };
                let ssao_str = match sample.housing_ssao {
                    Some(true) => "SSAO ON",
                    Some(false) => "SSAO OFF",
                    None => "SSAO -",
                };
                ui.label(format!("상태 동기화: {et_str} | {light_str} | {ssao_str}"));
            }

            ui.separator();
            ui.strong("레퍼런스 PNG 오버레이 (창으로 드래그 지원)");
            ui.horizontal(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.ref_path_input)
                        .desired_width(165.0)
                        .hint_text("PNG 경로..."),
                );
                let enter_pressed =
                    edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.small_button("불러오기").clicked() || enter_pressed {
                    let trimmed = self.ref_path_input.trim().trim_matches('"').to_owned();
                    if !trimmed.is_empty() {
                        self.load_ref_image(device, Path::new(&trimmed));
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.small_button("파일 선택...").clicked()
                    && let Some(picked) = pick_png_file_dialog(Some(hwnd))
                {
                    self.load_ref_image(device, &picked);
                }
                if ui
                    .add_enabled(self.ref_overlay.has_ref(), egui::Button::new("해제").small())
                    .clicked()
                {
                    self.clear_ref_image();
                }
                if let Some((rw, rh)) = self.ref_overlay.ref_dimensions() {
                    ui.label(format!("{rw}x{rh}"));
                }
            });
            ui.label(&self.ref_status);

            let prev_mode = self.overlay_mode;
            ui.add_enabled_ui(self.ref_overlay.has_ref(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("모드 [F9]:");
                    for m in [
                        RefOverlayMode::Off,
                        RefOverlayMode::OnionSkin,
                        RefOverlayMode::Swipe,
                        RefOverlayMode::Diff,
                        RefOverlayMode::RefOnly,
                    ] {
                        ui.selectable_value(&mut self.overlay_mode, m, m.label());
                    }
                });
            });
            if self.overlay_mode != prev_mode && self.overlay_mode != RefOverlayMode::Off {
                self.last_active_overlay_mode = self.overlay_mode;
            }

            match self.overlay_mode {
                RefOverlayMode::OnionSkin => {
                    ui.add(
                        egui::Slider::new(&mut self.overlay_opacity, 0.0..=1.0)
                            .step_by(0.02)
                            .text("레퍼런스 투명도"),
                    );
                }
                RefOverlayMode::Swipe => {
                    ui.add(
                        egui::Slider::new(&mut self.overlay_split_x, 0.0..=1.0)
                            .step_by(0.01)
                            .text("스와이프 X (좌=실시간 / 우=레퍼런스)"),
                    );
                }
                RefOverlayMode::Diff => {
                    ui.add(
                        egui::Slider::new(&mut self.overlay_diff_gain, 1.0..=16.0)
                            .step_by(0.5)
                            .text("차분 증폭 (×)"),
                    );
                }
                RefOverlayMode::Off | RefOverlayMode::RefOnly => {}
            }

            ui.separator();
            let cli_cmd = format_compare_cli_args(camera, options);
            ui.horizontal(|ui| {
                if ui.small_button("비교 CLI 복사").clicked() {
                    println!("[debug-compare] {cli_cmd}");
                    match copy_text_to_clipboard(&cli_cmd) {
                        Ok(()) => {
                            self.last_copied_at = Some(Instant::now());
                            self.clipboard_err = None;
                        }
                        Err(err) => {
                            self.clipboard_err = Some(format!("복사 실패: {err:#}"));
                        }
                    }
                }
                if let Some(t) = self.last_copied_at
                    && t.elapsed() < Duration::from_secs(2)
                {
                    ui.colored_label(egui::Color32::LIGHT_GREEN, "클립보드에 복사됨");
                } else if let Some(err) = &self.clipboard_err {
                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                }
            });
            ui.label(egui::RichText::new(cli_cmd).monospace().size(11.0));
        });
    }
}
