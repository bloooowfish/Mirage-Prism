use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs::File;
use std::io::BufWriter;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC,
    HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PW_CLIENTONLY, PrintWindow};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
    IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetClientRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

use crate::assets::env::WeatherCatalog;
use crate::renderer::RenderOptions;
use crate::renderer::camera::{Camera, vfov_rad_to_hfov16x9_deg};

use super::ffxiv_sync::options::{
    OptionParityState, evaluate_option_parity, format_upscaler_metadata,
};
use super::ffxiv_sync::{SyncedCameraSample, find_ffxiv_pid};
use super::format_compare_cli_args;

const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;
const MAX_CAPTURE_DIM: i32 = 16384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMethod {
    PrintWindow,
    ScreenBitBlt,
}

impl CaptureMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::PrintWindow => "PrintWindow(PW_RENDERFULLCONTENT)",
            Self::ScreenBitBlt => "ScreenBitBlt",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowCandidateMeta {
    pub is_ffxiv_class: bool,
    pub width: u32,
    pub height: u32,
}

pub fn is_better_window_candidate(
    cand: WindowCandidateMeta,
    current: Option<WindowCandidateMeta>,
) -> bool {
    let Some(cur) = current else {
        return true;
    };
    if cand.is_ffxiv_class != cur.is_ffxiv_class {
        return cand.is_ffxiv_class;
    }
    let cand_area = u64::from(cand.width).saturating_mul(u64::from(cand.height));
    let cur_area = u64::from(cur.width).saturating_mul(u64::from(cur.height));
    cand_area > cur_area
}

pub fn parse_pair_sequence_prefix(filename: &str) -> Option<u32> {
    let (prefix, rest) = filename.split_once('-')?;
    if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let valid_suffix =
        rest.ends_with("-app.png") || rest.ends_with("-game.png") || rest.ends_with("-meta.txt");
    if !valid_suffix {
        return None;
    }
    let seq = prefix.parse::<u32>().ok()?;
    (seq > 0).then_some(seq)
}

pub fn next_pair_sequence(existing_names: &[String]) -> u32 {
    existing_names
        .iter()
        .filter_map(|name| parse_pair_sequence_prefix(name))
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

pub fn format_pair_stem(seq: u32, camera: &Camera, options: &RenderOptions) -> String {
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
        "{seq:03}-et{hh:02}{mm:02}{weather_seg}-b{ui_bright}-ssao{ssao}-fov{:.1}",
        camera.hfov_deg()
    )
}

pub fn bgra_top_down_to_rgba(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    if width == 0 || height == 0 {
        bail!("캡처 크기가 올바르지 않습니다: {width}x{height}");
    }
    let px_count = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| anyhow!("캡처 픽셀 수 오버플로우: {width}x{height}"))?;
    let expected_len = px_count
        .checked_mul(4)
        .ok_or_else(|| anyhow!("캡처 바이트 수 오버플로우: {width}x{height}"))?;
    if bgra.len() != expected_len {
        bail!(
            "BGRA 버퍼 크기 불일치: expected {expected_len}B, got {}B",
            bgra.len()
        );
    }
    let mut rgba = Vec::with_capacity(expected_len);
    for px in bgra.chunks_exact(4) {
        // GDI 32bpp DIBs leave the alpha byte zeroed; force opaque alpha for valid PNG/overlay output.
        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
    }
    Ok(rgba)
}

pub fn is_uniform_black_rgba(rgba: &[u8]) -> bool {
    if rgba.is_empty() {
        return true;
    }
    rgba.chunks_exact(4)
        .all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0)
}

pub struct PairMetadataInput<'a> {
    pub seq: u32,
    pub stem: &'a str,
    pub game_file: &'a str,
    pub app_file: &'a str,
    pub game_dims: [u32; 2],
    pub app_dims: [u32; 2],
    pub capture_method: CaptureMethod,
    pub sync_enabled: bool,
    pub write_control_enabled: bool,
    pub camera: &'a Camera,
    pub options: &'a RenderOptions,
    pub weather_catalog: &'a WeatherCatalog,
    pub client_sample: Option<&'a SyncedCameraSample>,
    pub adapted_lum: Option<f32>,
}

pub fn format_pair_metadata(input: &PairMetadataInput<'_>) -> String {
    let mut out = String::with_capacity(1024);
    let _ = writeln!(out, "[Capture]");
    let _ = writeln!(out, "seq={:03}", input.seq);
    let _ = writeln!(out, "stem={}", input.stem);
    let _ = writeln!(
        out,
        "game_file={} ({}x{}, method={})",
        input.game_file,
        input.game_dims[0],
        input.game_dims[1],
        input.capture_method.label()
    );
    let _ = writeln!(
        out,
        "app_file={} ({}x{}, UI excluded)",
        input.app_file, input.app_dims[0], input.app_dims[1]
    );
    let _ = writeln!(out, "sync_enabled={}", input.sync_enabled);
    let _ = writeln!(out, "write_control_enabled={}", input.write_control_enabled);

    append_repro_section(&mut out, input.camera, input.options);
    append_app_options_section(&mut out, input.options, input.weather_catalog);
    if let Some(value) = input.adapted_lum {
        let _ = writeln!(out, "adapt_lum_r={value:.7}");
    }
    if let Some(sample) = input.client_sample {
        append_client_sample_section(&mut out, sample, input.options, input.weather_catalog);
    }
    out
}

fn append_repro_section(out: &mut String, camera: &Camera, options: &RenderOptions) {
    let _ = writeln!(out);
    let _ = writeln!(out, "[Repro CLI]");
    let _ = writeln!(out, "cli={}", format_compare_cli_args(camera, options));
    let _ = writeln!(
        out,
        "camera=pos({:.4}, {:.4}, {:.4}) yaw={:.4} pitch={:.4} vfov_deg={:.2} hfov_16x9_deg={:.2}",
        camera.pos.x,
        camera.pos.y,
        camera.pos.z,
        camera.yaw,
        camera.pitch,
        camera.fov_y_deg(),
        camera.hfov_deg(),
    );
}

fn append_app_options_section(
    out: &mut String,
    options: &RenderOptions,
    weather_catalog: &WeatherCatalog,
) {
    let et_total_min = ((options.eorzea_hour.rem_euclid(24.0) * 60.0).round() as u32) % (24 * 60);
    let hh = et_total_min / 60;
    let mm = et_total_min % 60;
    let ui_bright = 5u8.saturating_sub(options.light_level.min(5));

    let _ = writeln!(out);
    let _ = writeln!(out, "[Mirage Prism Options]");
    let _ = writeln!(
        out,
        "eorzea_time={hh:02}:{mm:02} ({:.2}h)",
        options.eorzea_hour
    );
    let _ = writeln!(
        out,
        "weather={} ({})",
        weather_catalog.label(options.weather_id),
        options.weather_id
    );
    let _ = writeln!(
        out,
        "brightness=UI {} (pkt {})",
        ui_bright,
        options.light_level.min(5)
    );
    let _ = writeln!(
        out,
        "indoor={} housing_ssao={} gtao={}:{:?} ssr={:?}",
        options.is_indoor,
        options.enable_housing_ssao,
        options.enable_gtao,
        options.gtao_quality,
        options.ssr_quality,
    );
    let _ = writeln!(
        out,
        "post=bloom:{} gamma:{:.2} exposure:{:.2} vignette:{} dof:{} taa:{} fxaa:{}",
        options.enable_bloom,
        options.gamma,
        options.exposure,
        options.enable_vignette,
        options.enable_dof,
        options.enable_taa,
        options.enable_fxaa,
    );
    let _ = writeln!(
        out,
        "lights=shadows:{} omni_shadows:{} vfx:{} lightshafts:{}",
        options.enable_shadows,
        options.enable_omni_shadows,
        options.enable_vfx,
        options.enable_lightshafts,
    );
}

fn append_client_sample_section(
    out: &mut String,
    sample: &SyncedCameraSample,
    options: &RenderOptions,
    weather_catalog: &WeatherCatalog,
) {
    let _ = writeln!(out);
    let _ = writeln!(out, "[FFXIV Client Sample]");
    let _ = writeln!(
        out,
        "camera=cam[{}] pos({:.4}, {:.4}, {:.4}) hfov_16x9_deg={:.2} aspect={:.4} roll_deg={:.2}",
        sample.camera_index,
        sample.pos.x,
        sample.pos.y,
        sample.pos.z,
        vfov_rad_to_hfov16x9_deg(sample.fov_y_rad),
        sample.aspect,
        sample.roll_deg,
    );
    if let Some(terr) = sample.territory {
        let _ = writeln!(
            out,
            "territory=id:{:?} intended_use={} load_state={}",
            terr.territory_type_id, terr.intended_use_id, terr.load_state
        );
    }
    if let Some(env) = sample.env {
        let _ = writeln!(
            out,
            "env=day_sec:{:.1} weather:{} trans:{:.0}% rain:{:.2} color_filter_override:{}",
            env.day_time_seconds,
            env.active_weather,
            env.transition_progress * 100.0,
            env.rain,
            env.color_filter_override_active,
        );
    }
    if let Some(indoor) = sample.indoor {
        let _ = writeln!(
            out,
            "indoor=brightness_ui:{} cur:{:.2} target:{:.2} transitioning:{} housing_ssao:{}",
            5u8.saturating_sub(indoor.inverted_brightness.min(5)),
            indoor.brightness_current,
            indoor.brightness_target,
            indoor.is_brightness_transitioning,
            indoor.housing_ssao_enable,
        );
    }
    if let Some(g) = sample.graphics {
        let _ = writeln!(
            out,
            "upscaler_info_only={}",
            format_upscaler_metadata(&g.upscaler)
        );
    }

    let report = evaluate_option_parity(sample, options, weather_catalog);
    let _ = writeln!(out, "parity_diffs={}", report.diff_count);
    for row in &report.rows {
        let tag = match row.state {
            OptionParityState::Matched => "OK",
            OptionParityState::Diff => "DIFF",
            OptionParityState::InfoOnly => "INFO",
        };
        let _ = writeln!(
            out,
            "  [{tag}] {}: client={} | app={}",
            row.label, row.client_value, row.app_value
        );
    }
}

pub struct CapturedGameFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub method: CaptureMethod,
}

struct OwnedMemDc(HDC);

impl OwnedMemDc {
    fn new() -> Result<Self> {
        // SAFETY: Passing None creates a memory DC compatible with the primary display surface.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() || dc.0.is_null() {
            bail!("CreateCompatibleDC 실패");
        }
        Ok(Self(dc))
    }
}

impl Drop for OwnedMemDc {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: OwnedMemDc uniquely owns this memory DC after selected bitmaps are restored.
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct OwnedScreenDc(HDC);

impl OwnedScreenDc {
    fn new() -> Result<Self> {
        // SAFETY: Passing None retrieves the shared virtual-screen DC paired with ReleaseDC in Drop.
        let dc = unsafe { GetDC(None) };
        if dc.is_invalid() || dc.0.is_null() {
            bail!("GetDC(None) 실패");
        }
        Ok(Self(dc))
    }
}

impl Drop for OwnedScreenDc {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: Releases the virtual-screen DC previously acquired via GetDC(None).
            unsafe {
                let _ = ReleaseDC(None, self.0);
            }
        }
    }
}

struct SelectedBitmap {
    dc: HDC,
    old: HGDIOBJ,
    bmp: HBITMAP,
}

impl Drop for SelectedBitmap {
    fn drop(&mut self) {
        // SAFETY: Restores the DC's original GDI object before deleting the DIB section handle.
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bmp.0));
        }
    }
}

struct ComInitGuard {
    uninit_on_drop: bool,
}

impl ComInitGuard {
    fn enter() -> Result<Self> {
        // SAFETY: Initializes COM STA on the current UI thread without external pointers.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                uninit_on_drop: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                uninit_on_drop: false,
            })
        } else {
            Err(anyhow!("CoInitializeEx 실패: {hr:?}"))
        }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.uninit_on_drop {
            // SAFETY: Balances the successful CoInitializeEx call made on this thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct CoTaskPwstr(PWSTR);

impl Drop for CoTaskPwstr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Releases a COM task-allocated UTF-16 string returned by IShellItem::GetDisplayName.
            unsafe {
                CoTaskMemFree(Some(self.0.0.cast()));
            }
        }
    }
}

struct WindowSearch {
    target_pid: u32,
    best: Option<(HWND, WindowCandidateMeta)>,
    saw_minimized: bool,
}

unsafe extern "system" fn enum_ffxiv_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search_ptr = lparam.0 as *mut WindowSearch;
    if search_ptr.is_null() {
        return BOOL(0);
    }
    // SAFETY: EnumWindows runs synchronously on the calling thread while WindowSearch stays pinned on the stack.
    let search = unsafe { &mut *search_ptr };

    let mut win_pid = 0u32;
    // SAFETY: GetWindowThreadProcessId accepts any HWND and writes into stack-local win_pid.
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
    }
    if win_pid != search.target_pid {
        return BOOL(1);
    }

    // SAFETY: IsWindowVisible inspects window state by value without retaining pointers.
    if !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return BOOL(1);
    }

    let mut class_buf = [0u16; 64];
    // SAFETY: class_buf provides 64 UTF-16 code units for GetClassNameW to write.
    let len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
    let is_ffxiv_class = if len > 0 {
        let name = String::from_utf16_lossy(&class_buf[..len as usize]);
        name.eq_ignore_ascii_case("FFXIVGAME")
    } else {
        false
    };

    // SAFETY: IsIconic checks minimized window state by value.
    if unsafe { IsIconic(hwnd).as_bool() } {
        search.saw_minimized = true;
        return BOOL(1);
    }

    let mut rect = RECT::default();
    // SAFETY: rect is stack-allocated and valid for GetClientRect.
    if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
        return BOOL(1);
    }
    let w = rect.right.saturating_sub(rect.left);
    let h = rect.bottom.saturating_sub(rect.top);
    if w <= 0 || h <= 0 {
        return BOOL(1);
    }

    let cand = WindowCandidateMeta {
        is_ffxiv_class,
        width: w as u32,
        height: h as u32,
    };
    let current = search.best.map(|(_, meta)| meta);
    if is_better_window_candidate(cand, current) {
        search.best = Some((hwnd, cand));
    }
    BOOL(1)
}

pub fn find_ffxiv_main_hwnd(pid: u32) -> Result<HWND> {
    let mut search = WindowSearch {
        target_pid: pid,
        best: None,
        saw_minimized: false,
    };
    // SAFETY: enum_ffxiv_windows_proc borrows search only for the duration of this synchronous EnumWindows call.
    unsafe {
        EnumWindows(
            Some(enum_ffxiv_windows_proc),
            LPARAM((&raw mut search) as isize),
        )
    }
    .map_err(|e| anyhow!("EnumWindows 실패: {e}"))?;

    if let Some((hwnd, _)) = search.best {
        return Ok(hwnd);
    }
    if search.saw_minimized {
        bail!("ffxiv_dx11.exe 창이 최소화되어 있어 캡처할 수 없습니다");
    }
    bail!("표시 중인 ffxiv_dx11.exe 창을 찾을 수 없습니다 (PID {pid})");
}

pub fn capture_hwnd_client_rgba(hwnd: HWND) -> Result<CapturedGameFrame> {
    let mut rect = RECT::default();
    // SAFETY: rect is writable stack storage for GetClientRect.
    unsafe { GetClientRect(hwnd, &mut rect) }
        .map_err(|e| anyhow!("FFXIV GetClientRect 실패: {e}"))?;
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width <= 0 || height <= 0 || width > MAX_CAPTURE_DIM || height > MAX_CAPTURE_DIM {
        bail!("비정상적인 FFXIV 클라이언트 영역 크기: {width}x{height}");
    }

    let w_u32 = width as u32;
    let h_u32 = height as u32;
    let byte_len = (w_u32 as usize) * (h_u32 as usize) * 4;

    let mem_dc = OwnedMemDc::new()?;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative height creates a top-down DIB matching PNG scanline order directly.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    // SAFETY: bmi defines a 32bpp top-down DIB section and bits_ptr receives its GDI-owned pixel backing store.
    let bmp = unsafe {
        CreateDIBSection(Some(mem_dc.0), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            .map_err(|e| anyhow!("CreateDIBSection 실패: {e}"))?
    };
    if bits_ptr.is_null() {
        // SAFETY: Deletes the bitmap created above before returning on null pixel pointer.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(bmp.0));
        }
        bail!("CreateDIBSection 픽셀 버퍼가 null입니다");
    }

    // SAFETY: Selects bmp into mem_dc; SelectedBitmap restores old before deleting bmp and mem_dc drops after.
    let old = unsafe { SelectObject(mem_dc.0, HGDIOBJ(bmp.0)) };
    if old.is_invalid() {
        // SAFETY: bmp is not selected in mem_dc, so deleting it directly cleans up the GDI object.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(bmp.0));
        }
        bail!("SelectObject 실패");
    }
    let _selected = SelectedBitmap {
        dc: mem_dc.0,
        old,
        bmp,
    };

    let pw_flags = PRINT_WINDOW_FLAGS(PW_CLIENTONLY.0 | PW_RENDERFULLCONTENT);
    // SAFETY: mem_dc holds an active DIB matching the target window client size.
    let pw_ok = unsafe { PrintWindow(hwnd, mem_dc.0, pw_flags).as_bool() };
    if pw_ok {
        // SAFETY: Flushes GDI operations before reading the DIB backing memory.
        unsafe {
            let _ = GdiFlush();
        }
        // SAFETY: CreateDIBSection allocated byte_len readable bytes backing the selected DIB until _selected drops.
        let bgra = unsafe { std::slice::from_raw_parts(bits_ptr.cast::<u8>(), byte_len) };
        let rgba = bgra_top_down_to_rgba(bgra, w_u32, h_u32)?;
        if !is_uniform_black_rgba(&rgba) {
            return Ok(CapturedGameFrame {
                width: w_u32,
                height: h_u32,
                rgba,
                method: CaptureMethod::PrintWindow,
            });
        }
    }

    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: ClientToScreen converts client (0,0) into desktop coordinates in origin.
    if !unsafe { ClientToScreen(hwnd, &mut origin).as_bool() } {
        bail!("PrintWindow 검은 화면 및 ClientToScreen 실패");
    }
    let screen_dc = OwnedScreenDc::new()?;
    // SAFETY: Copies the visible desktop rectangle of the client window into mem_dc's matching DIB.
    unsafe {
        BitBlt(
            mem_dc.0,
            0,
            0,
            width,
            height,
            Some(screen_dc.0),
            origin.x,
            origin.y,
            SRCCOPY,
        )
    }
    .map_err(|e| anyhow!("PrintWindow 검은 화면 후 화면 BitBlt 백업 실패: {e}"))?;
    // SAFETY: Ensures BitBlt writes are visible in the DIB backing memory.
    unsafe {
        let _ = GdiFlush();
    }
    // SAFETY: The DIB backing memory of byte_len bytes remains valid while _selected is in scope.
    let bgra = unsafe { std::slice::from_raw_parts(bits_ptr.cast::<u8>(), byte_len) };
    let rgba = bgra_top_down_to_rgba(bgra, w_u32, h_u32)?;
    Ok(CapturedGameFrame {
        width: w_u32,
        height: h_u32,
        rgba,
        method: CaptureMethod::ScreenBitBlt,
    })
}

pub fn capture_ffxiv_client_rgba(attached_pid: Option<u32>) -> Result<CapturedGameFrame> {
    let pid = match attached_pid {
        Some(p) => p,
        None => find_ffxiv_pid()
            .map_err(anyhow::Error::msg)?
            .ok_or_else(|| anyhow!("ffxiv_dx11.exe가 실행 중이 아닙니다"))?,
    };
    let hwnd = find_ffxiv_main_hwnd(pid)?;
    capture_hwnd_client_rgba(hwnd)
}

pub fn scan_next_pair_sequence(dir: &Path) -> u32 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 1;
    };
    let names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    next_pair_sequence(&names)
}

pub fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let file =
        File::create(path).with_context(|| format!("PNG 파일 생성 실패: {}", path.display()))?;
    let bw = BufWriter::new(file);
    let mut encoder = png::Encoder::new(bw, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    Ok(())
}

pub fn pick_folder_dialog(hwnd: Option<HWND>, initial_dir: Option<&Path>) -> Option<PathBuf> {
    let _com = ComInitGuard::enter().ok()?;
    pick_folder_dialog_inner(hwnd, initial_dir)
}

fn pick_folder_dialog_inner(hwnd: Option<HWND>, initial_dir: Option<&Path>) -> Option<PathBuf> {
    // SAFETY: COM STA is initialized by ComInitGuard in the caller and dropped only after all COM objects here drop.
    let dialog = unsafe {
        CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
    }
    .ok()?;

    // SAFETY: Retrieves current FileOpenDialog flags and restricts selection to existing filesystem folders.
    let opts = unsafe { dialog.GetOptions() }.ok()?;
    // SAFETY: Applies folder-picker options before displaying the modal dialog.
    unsafe {
        dialog
            .SetOptions(
                opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
            )
            .ok()?;
    }

    let title: Vec<u16> = "A/B 동시 촬영 저장 폴더 선택"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: title stays pinned for the synchronous SetTitle call.
    let _ = unsafe { dialog.SetTitle(PCWSTR(title.as_ptr())) };

    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        let abs = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let wide: Vec<u16> = abs
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: wide is NUL-terminated for SHCreateItemFromParsingName on this initialized COM STA thread.
        if let Ok(item) = unsafe {
            SHCreateItemFromParsingName::<PCWSTR, Option<&IBindCtx>, IShellItem>(
                PCWSTR(wide.as_ptr()),
                None,
            )
        } {
            // SAFETY: item is a valid IShellItem representing the initial folder.
            let _ = unsafe { dialog.SetFolder(&item) };
        }
    }

    // SAFETY: Show runs synchronously with optional parent HWND.
    unsafe { dialog.Show(hwnd) }.ok()?;
    // SAFETY: GetResult retrieves the single chosen folder IShellItem.
    let result_item = unsafe { dialog.GetResult() }.ok()?;
    // SAFETY: GetDisplayName allocates a CoTaskMem UTF-16 path freed by CoTaskPwstr on Drop.
    let pwstr = CoTaskPwstr(unsafe { result_item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?);
    if pwstr.0.is_null() {
        return None;
    }
    // SAFETY: pwstr holds a valid non-null NUL-terminated UTF-16 string from SIGDN_FILESYSPATH.
    let selected = unsafe { String::from_utf16_lossy(pwstr.0.as_wide()) };
    (!selected.is_empty()).then(|| PathBuf::from(selected))
}
