use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_BAD_LENGTH, GetLastError, HANDLE,
};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, PROCESSENTRY32W,
    Process32FirstW, Process32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};

const TARGET_EXE_NAME: &str = "ffxiv_dx11.exe";
const EXIT_CODE_STILL_ACTIVE: u32 = 259;

// Retail Patch 7.58 Client::Graphics::Scene::CameraManager::Instance()
// 48 8B 05 ?? ?? ?? ?? 48 83 C1 10 48 C7 40 ?? ?? ?? ?? ??
pub const CAM_MGR_AOB: [Option<u8>; 19] = [
    Some(0x48),
    Some(0x8B),
    Some(0x05),
    None,
    None,
    None,
    None,
    Some(0x48),
    Some(0x83),
    Some(0xC1),
    Some(0x10),
    Some(0x48),
    Some(0xC7),
    Some(0x40),
    None,
    None,
    None,
    None,
    None,
];
const CAM_MGR_DISP_OFFSET: usize = 3;
const CAM_MGR_INSN_LEN: usize = 7;

// Retail Patch 7.58 Client::System::Framework::Framework::Instance()
// 48 8B 1D ?? ?? ?? ?? 8B 7C 24
pub const FRAMEWORK_AOB: [Option<u8>; 10] = [
    Some(0x48),
    Some(0x8B),
    Some(0x1D),
    None,
    None,
    None,
    None,
    Some(0x8B),
    Some(0x7C),
    Some(0x24),
];
const FRAMEWORK_DISP_OFFSET: usize = 3;
const FRAMEWORK_INSN_LEN: usize = 7;

// Retail Patch 7.58 Client::Game::HousingManager::Instance()
// 48 89 1D ?? ?? ?? ?? EB 07
pub const HOUSING_MGR_AOB: [Option<u8>; 9] = [
    Some(0x48),
    Some(0x89),
    Some(0x1D),
    None,
    None,
    None,
    None,
    Some(0xEB),
    Some(0x07),
];
const HOUSING_MGR_DISP_OFFSET: usize = 3;
const HOUSING_MGR_INSN_LEN: usize = 7;

// Verified FFXIVClientStructs / retail 7.58 offsets:
// Scene::CameraManager: +0x50 CameraIndex (i32), +0x58 Cameras[14] (*Scene::Camera)
const OFF_MGR_CAM_INDEX: usize = 0x50;
const CAM_MGR_BLOCK_SIZE: usize = 0x78; // reads 0x50..0xC8 (14 pointers at +0x08..+0x78)
const MAX_SCENE_CAMERAS: usize = 14;

// Framework::ClientTime (+0x1770): +0x08 EorzeaTime (i64), +0x30 Override (i64), +0x38 IsOverridden (u8)
const OFF_FRAMEWORK_CLIENT_TIME: usize = 0x1770;
const CLIENT_TIME_BLOCK_SIZE: usize = 0x40;
const OFF_CT_EORZEA_TIME_REL: usize = 0x08;
const OFF_CT_OVERRIDE_REL: usize = 0x30;
const OFF_CT_IS_OVERRIDDEN_REL: usize = 0x38;

// HousingManager: +0x10 IndoorTerritory*
// IndoorTerritory: +0x128D0 InvertedBrightness (u8, 0..=5 == RenderOptions::light_level), +0x128E4 SSAOEnable (u8)
const OFF_HOUSING_INDOOR_TERRITORY: usize = 0x10;
const OFF_INDOOR_BRIGHTNESS: usize = 0x128D0;
const INDOOR_STATE_BLOCK_SIZE: usize = 0x18;
const OFF_INDOOR_SSAO_REL: usize = 0x128E4 - OFF_INDOOR_BRIGHTNESS;

// Scene::Camera: +0xA0 ViewMatrix (Mat4), +0xE0 RenderCamera (*Render::Camera)
const OFF_SCENE_START: usize = 0x50;
const SCENE_BLOCK_SIZE: usize = 0x98; // reads 0x50..0xE8
const OFF_SCENE_VIEW_REL: usize = 0xA0 - OFF_SCENE_START;
const OFF_SCENE_RENDER_CAM_REL: usize = 0xE0 - OFF_SCENE_START;

// Render::Camera: +0x1A0 ProjectionMatrix (Mat4), +0x1F0 AspectRatio, +0x1F4 Near, +0x1F8 Far
const OFF_RENDER_PROJ: usize = 0x1A0;
const RENDER_BLOCK_SIZE: usize = 0x60; // reads 0x1A0..0x200
const OFF_RENDER_ASPECT_REL: usize = 0x1F0 - OFF_RENDER_PROJ;
const OFF_RENDER_NEAR_REL: usize = 0x1F4 - OFF_RENDER_PROJ;
const OFF_RENDER_FAR_REL: usize = 0x1F8 - OFF_RENDER_PROJ;

#[derive(Clone, Copy, Debug)]
pub struct SyncedCameraSample {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y_rad: f32,
    pub aspect: f32,
    pub roll_deg: f32,
    pub camera_index: i32,
    #[expect(dead_code, reason = "remediation: retain clip distances in the captured camera sample for projection comparisons")]
    pub near_plane: f32,
    #[expect(dead_code, reason = "remediation: retain clip distances in the captured camera sample for projection comparisons")]
    pub far_plane: f32,
    pub eorzea_hour: Option<f32>,
    pub light_level: Option<u8>,
    pub housing_ssao: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FfxivResolvedRvas {
    pub cam_mgr: u32,
    pub framework: Option<u32>,
    pub housing_mgr: Option<u32>,
}

#[derive(Debug)]
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: OwnedHandle is the unique owner of this non-null native handle.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub fn scan_aob(haystack: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    if pattern.is_empty() || haystack.len() < pattern.len() {
        return None;
    }
    let first = pattern[0];
    let limit = haystack.len() - pattern.len() + 1;
    let mut i = 0usize;
    while i < limit {
        if let Some(b0) = first {
            let pos = haystack[i..limit].iter().position(|&b| b == b0)?;
            i += pos;
        }
        let mut matched = true;
        for (j, pat_byte) in pattern.iter().enumerate() {
            if let Some(expected) = pat_byte
                && haystack[i + j] != *expected
            {
                matched = false;
                break;
            }
        }
        if matched {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[derive(Clone, Copy, Debug)]
struct PeSectionSpan {
    virtual_address: u32,
    virtual_size: u32,
    raw_offset: u32,
    raw_size: u32,
}

fn parse_pe_text_span(pe_header: &[u8]) -> Option<PeSectionSpan> {
    if pe_header.len() < 0x100 || &pe_header[0..2] != b"MZ" {
        return None;
    }
    let e_lfanew = read_u32_le(pe_header, 0x3C)? as usize;
    if e_lfanew.checked_add(24)? > pe_header.len() {
        return None;
    }
    if &pe_header[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
        return None;
    }
    let num_sections = read_u16_le(pe_header, e_lfanew + 6)? as usize;
    let opt_size = read_u16_le(pe_header, e_lfanew + 20)? as usize;
    let sec_table = e_lfanew.checked_add(24)?.checked_add(opt_size)?;

    let mut fallback_exec: Option<PeSectionSpan> = None;
    for idx in 0..num_sections {
        let off = sec_table.checked_add(idx * 40)?;
        if off + 40 > pe_header.len() {
            break;
        }
        let name = &pe_header[off..off + 8];
        let virtual_size = read_u32_le(pe_header, off + 8)?;
        let virtual_address = read_u32_le(pe_header, off + 12)?;
        let raw_size = read_u32_le(pe_header, off + 16)?;
        let raw_offset = read_u32_le(pe_header, off + 20)?;
        let characteristics = read_u32_le(pe_header, off + 36)?;
        if virtual_size < 16 {
            continue;
        }
        let span = PeSectionSpan {
            virtual_address,
            virtual_size: virtual_size.min(64 * 1024 * 1024),
            raw_offset,
            raw_size,
        };
        if name == b".text\0\0\0" {
            return Some(span);
        }
        let is_exec = (characteristics & 0x2000_0000) != 0;
        let is_code = (characteristics & 0x0000_0020) != 0;
        if fallback_exec.is_none() && (is_exec || is_code) {
            fallback_exec = Some(span);
        }
    }
    fallback_exec
}

pub fn parse_pe_text_section(pe_header: &[u8]) -> Option<(u32, u32)> {
    parse_pe_text_span(pe_header).map(|s| (s.virtual_address, s.virtual_size))
}

fn resolve_rip_relative_rva(
    slice: &[u8],
    base_rva: u32,
    match_offset: usize,
    disp_offset: usize,
    insn_len: usize,
) -> Option<u32> {
    let disp = read_i32_le(slice, match_offset.checked_add(disp_offset)?)? as i64;
    let next_rva = base_rva as i64 + match_offset as i64 + insn_len as i64;
    let target = next_rva + disp;
    u32::try_from(target).ok()
}

pub fn resolve_ffxiv_rvas_from_pe_bytes(exe_bytes: &[u8]) -> Option<FfxivResolvedRvas> {
    let header_len = exe_bytes.len().min(0x1000);
    let span = parse_pe_text_span(&exe_bytes[..header_len])?;
    let raw_start = span.raw_offset as usize;
    let raw_len = (span.raw_size.min(span.virtual_size)) as usize;
    let text = exe_bytes.get(raw_start..raw_start.checked_add(raw_len)?)?;
    let cam_hit = scan_aob(text, &CAM_MGR_AOB)?;
    let cam_mgr = resolve_rip_relative_rva(
        text,
        span.virtual_address,
        cam_hit,
        CAM_MGR_DISP_OFFSET,
        CAM_MGR_INSN_LEN,
    )?;
    let framework = scan_aob(text, &FRAMEWORK_AOB).and_then(|hit| {
        resolve_rip_relative_rva(
            text,
            span.virtual_address,
            hit,
            FRAMEWORK_DISP_OFFSET,
            FRAMEWORK_INSN_LEN,
        )
    });
    let housing_mgr = scan_aob(text, &HOUSING_MGR_AOB).and_then(|hit| {
        resolve_rip_relative_rva(
            text,
            span.virtual_address,
            hit,
            HOUSING_MGR_DISP_OFFSET,
            HOUSING_MGR_INSN_LEN,
        )
    });
    Some(FfxivResolvedRvas {
        cam_mgr,
        framework,
        housing_mgr,
    })
}

#[cfg_attr(not(test), expect(dead_code, reason = "available to the offline camera-signature regression"))]
pub fn resolve_cam_mgr_rva_from_pe_bytes(exe_bytes: &[u8]) -> Option<u32> {
    resolve_ffxiv_rvas_from_pe_bytes(exe_bytes).map(|r| r.cam_mgr)
}

pub fn decode_client_time_eorzea_hour(
    eorzea_sec: i64,
    override_sec: i64,
    is_overridden: bool,
) -> f32 {
    let effective = if is_overridden { override_sec } else { eorzea_sec };
    (effective.rem_euclid(86_400) as f32) / 3600.0
}

pub fn extract_camera_from_ffxiv_matrices(
    view_raw: [f32; 16],
    proj_raw: [f32; 16],
    aspect_field: f32,
    near_plane: f32,
    far_plane: f32,
    camera_index: i32,
) -> Option<SyncedCameraSample> {
    if !view_raw.iter().all(|v| v.is_finite()) || !proj_raw.iter().all(|v| v.is_finite()) {
        return None;
    }

    let mut affine_view = view_raw;
    affine_view[3] = 0.0;
    affine_view[7] = 0.0;
    affine_view[11] = 0.0;
    affine_view[15] = 1.0;

    let view = Mat4::from_cols_array(&affine_view);
    if view.determinant().abs() < 1e-4 {
        return None;
    }
    let pos = view.inverse().w_axis.truncate();
    if !pos.is_finite() {
        return None;
    }

    let forward_raw = if proj_raw[11] < -0.5 {
        Vec3::new(-view_raw[2], -view_raw[6], -view_raw[10])
    } else if proj_raw[11] > 0.5 {
        Vec3::new(view_raw[2], view_raw[6], view_raw[10])
    } else {
        return None;
    };
    if forward_raw.length_squared() < 1e-6 {
        return None;
    }
    let forward = forward_raw.normalize();

    let fy = proj_raw[5].abs();
    if !(0.1..=100.0).contains(&fy) || !fy.is_finite() {
        return None;
    }
    let fov_y_rad = (2.0 * (1.0 / fy).atan()).clamp(10.0f32.to_radians(), 140.0f32.to_radians());

    let aspect = if proj_raw[0].abs() > 1e-4 {
        (proj_raw[5] / proj_raw[0]).abs()
    } else if aspect_field.is_finite() && aspect_field > 0.1 {
        aspect_field
    } else {
        16.0 / 9.0
    };

    let pitch = forward.y.clamp(-0.9999, 0.9999).asin();
    let yaw = forward.x.atan2(-forward.z);

    let right = Vec3::new(view_raw[0], view_raw[4], view_raw[8]);
    let up = Vec3::new(view_raw[1], view_raw[5], view_raw[9]);
    let roll_deg = if forward.y.abs() < 0.98 && right.is_finite() && up.is_finite() {
        right.y.atan2(up.y).to_degrees()
    } else {
        0.0
    };

    Some(SyncedCameraSample {
        pos,
        yaw,
        pitch,
        fov_y_rad,
        aspect,
        roll_deg,
        camera_index,
        near_plane,
        far_plane,
        eorzea_hour: None,
        light_level: None,
        housing_ssao: None,
    })
}

pub struct FfxivCameraSync {
    attached: Option<AttachedProcess>,
    last_attach_attempt: Option<Instant>,
    last_status: String,
    consecutive_read_failures: u32,
}

struct AttachedProcess {
    handle: OwnedHandle,
    pid: u32,
    cam_mgr_ptr_va: u64,
    framework_ptr_va: Option<u64>,
    housing_mgr_ptr_va: Option<u64>,
}

impl Default for FfxivCameraSync {
    fn default() -> Self {
        Self::new()
    }
}

impl FfxivCameraSync {
    pub fn new() -> Self {
        Self {
            attached: None,
            last_attach_attempt: None,
            last_status: "대기 중".to_string(),
            consecutive_read_failures: 0,
        }
    }

    pub fn is_attached(&self) -> bool {
        self.attached.is_some()
    }

    pub fn status(&self) -> &str {
        &self.last_status
    }

    pub fn detach(&mut self) {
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

        match read_live_camera(proc.handle.0, proc.cam_mgr_ptr_va) {
            Ok(Some(mut sample)) => {
                self.consecutive_read_failures = 0;
                sample.eorzea_hour = proc
                    .framework_ptr_va
                    .and_then(|va| read_live_eorzea_hour(proc.handle.0, va));
                if let Some((ll, ssao)) = proc
                    .housing_mgr_ptr_va
                    .and_then(|va| read_live_housing_state(proc.handle.0, va))
                {
                    sample.light_level = Some(ll);
                    sample.housing_ssao = Some(ssao);
                }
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
                if !is_process_alive(proc.handle.0) {
                    self.attached = None;
                    self.consecutive_read_failures = 0;
                    self.last_status = "ffxiv_dx11.exe 종료됨 (재연결 대기)".to_string();
                } else {
                    self.consecutive_read_failures += 1;
                    self.last_status = reason;
                    if self.consecutive_read_failures >= 15 {
                        self.attached = None;
                        self.consecutive_read_failures = 0;
                    }
                }
                None
            }
        }
    }
}

fn try_attach_ffxiv() -> Result<AttachedProcess, String> {
    let Some(pid) = find_process_id(TARGET_EXE_NAME)? else {
        return Err("ffxiv_dx11.exe 미실행".to_string());
    };

    // SAFETY: The process identifier is passed by value and the returned handle is immediately owned.
    let raw_handle = unsafe { OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, false, pid) }
        .map_err(|e| {
            if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
                "권한 부족 (ffxiv_dx11.exe가 관리자 권한이면 Mirage Prism도 관리자 권한 필요)"
                    .to_string()
            } else {
                format!("OpenProcess 실패 (PID {pid}): {e}")
            }
        })?;
    let handle = OwnedHandle(raw_handle);

    let module_base = find_module_base(pid, TARGET_EXE_NAME)?;
    let mut pe_header = [0u8; 0x1000];
    if !read_remote_bytes(handle.0, module_base, &mut pe_header) {
        return Err(format!("PE 헤더 읽기 실패 (PID {pid})"));
    }

    let Some((text_rva, text_size)) = parse_pe_text_section(&pe_header) else {
        return Err("ffxiv_dx11.exe .text 섹션 파싱 실패".to_string());
    };

    let rvas = scan_remote_ffxiv_rvas(handle.0, module_base, text_rva, text_size)?;
    Ok(AttachedProcess {
        handle,
        pid,
        cam_mgr_ptr_va: module_base.saturating_add(u64::from(rvas.cam_mgr)),
        framework_ptr_va: rvas
            .framework
            .map(|rva| module_base.saturating_add(u64::from(rva))),
        housing_mgr_ptr_va: rvas
            .housing_mgr
            .map(|rva| module_base.saturating_add(u64::from(rva))),
    })
}

fn scan_remote_ffxiv_rvas(
    handle: HANDLE,
    module_base: u64,
    text_rva: u32,
    text_size: u32,
) -> Result<FfxivResolvedRvas, String> {
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    const OVERLAP: usize = 18; // max(19, 10, 9) - 1

    let total = text_size as usize;
    let mut buf = Vec::with_capacity(CHUNK_SIZE + OVERLAP);
    let mut carry = Vec::<u8>::new();
    let mut offset = 0usize;

    let mut cam_mgr: Option<u32> = None;
    let mut framework: Option<u32> = None;
    let mut housing_mgr: Option<u32> = None;

    while offset < total {
        let step = CHUNK_SIZE.min(total - offset);
        buf.clear();
        buf.extend_from_slice(&carry);
        let prefix_len = buf.len();
        buf.resize(prefix_len + step, 0);

        let chunk_va = module_base + u64::from(text_rva) + offset as u64;
        if !read_remote_bytes(handle, chunk_va, &mut buf[prefix_len..]) {
            // Tail virtual page padding may not be backed identically; stop cleanly if past raw code.
            if offset > 0 {
                break;
            }
            return Err("ffxiv_dx11.exe .text 메모리 읽기 실패".to_string());
        }

        let chunk_start_rva = text_rva + (offset - prefix_len) as u32;
        if cam_mgr.is_none()
            && let Some(hit) = scan_aob(&buf, &CAM_MGR_AOB)
        {
            cam_mgr = resolve_rip_relative_rva(
                &buf,
                chunk_start_rva,
                hit,
                CAM_MGR_DISP_OFFSET,
                CAM_MGR_INSN_LEN,
            );
        }
        if framework.is_none()
            && let Some(hit) = scan_aob(&buf, &FRAMEWORK_AOB)
        {
            framework = resolve_rip_relative_rva(
                &buf,
                chunk_start_rva,
                hit,
                FRAMEWORK_DISP_OFFSET,
                FRAMEWORK_INSN_LEN,
            );
        }
        if housing_mgr.is_none()
            && let Some(hit) = scan_aob(&buf, &HOUSING_MGR_AOB)
        {
            housing_mgr = resolve_rip_relative_rva(
                &buf,
                chunk_start_rva,
                hit,
                HOUSING_MGR_DISP_OFFSET,
                HOUSING_MGR_INSN_LEN,
            );
        }
        if cam_mgr.is_some() && framework.is_some() && housing_mgr.is_some() {
            break;
        }

        let keep = OVERLAP.min(buf.len());
        carry.clear();
        carry.extend_from_slice(&buf[buf.len() - keep..]);
        offset += step;
    }

    let cam_mgr = cam_mgr.ok_or_else(|| "7.58 CameraManager AOB 미발견 (패치 불일치)".to_string())?;
    Ok(FfxivResolvedRvas {
        cam_mgr,
        framework,
        housing_mgr,
    })
}

fn read_live_camera(handle: HANDLE, cam_mgr_ptr_va: u64) -> Result<Option<SyncedCameraSample>, String> {
    let Some(cam_mgr_va) = read_remote_u64(handle, cam_mgr_ptr_va) else {
        return Err("CameraManager 포인터 읽기 실패".to_string());
    };
    if cam_mgr_va < 0x10000 {
        return Ok(None);
    }

    let mut mgr_block = [0u8; CAM_MGR_BLOCK_SIZE];
    if !read_remote_bytes(handle, cam_mgr_va + OFF_MGR_CAM_INDEX as u64, &mut mgr_block) {
        return Err("CameraManager 구조체 읽기 실패".to_string());
    }

    let camera_index = read_i32_le(&mgr_block, 0).unwrap_or(-1);
    if !(0..MAX_SCENE_CAMERAS as i32).contains(&camera_index) {
        return Ok(None);
    }
    let ptr_off = 8 + (camera_index as usize) * 8;
    let scene_cam_va = read_u64_le(&mgr_block, ptr_off).unwrap_or(0);
    if scene_cam_va < 0x10000 {
        return Ok(None);
    }

    let mut scene_block = [0u8; SCENE_BLOCK_SIZE];
    if !read_remote_bytes(handle, scene_cam_va + OFF_SCENE_START as u64, &mut scene_block) {
        return Ok(None);
    }

    let render_cam_va = read_u64_le(&scene_block, OFF_SCENE_RENDER_CAM_REL).unwrap_or(0);
    if render_cam_va < 0x10000 {
        return Ok(None);
    }
    let view_raw = read_mat4_f32(&scene_block[OFF_SCENE_VIEW_REL..OFF_SCENE_VIEW_REL + 64])?;

    let mut render_block = [0u8; RENDER_BLOCK_SIZE];
    if !read_remote_bytes(handle, render_cam_va + OFF_RENDER_PROJ as u64, &mut render_block) {
        return Ok(None);
    }

    let proj_raw = read_mat4_f32(&render_block[0..64])?;
    let aspect_field = read_f32_le(&render_block, OFF_RENDER_ASPECT_REL).unwrap_or(16.0 / 9.0);
    let near_plane = read_f32_le(&render_block, OFF_RENDER_NEAR_REL).unwrap_or(0.1);
    let far_plane = read_f32_le(&render_block, OFF_RENDER_FAR_REL).unwrap_or(1000.0);

    Ok(extract_camera_from_ffxiv_matrices(
        view_raw,
        proj_raw,
        aspect_field,
        near_plane,
        far_plane,
        camera_index,
    ))
}

fn read_live_eorzea_hour(handle: HANDLE, framework_ptr_va: u64) -> Option<f32> {
    let fw_va = read_remote_u64(handle, framework_ptr_va)?;
    if fw_va < 0x10000 {
        return None;
    }
    let mut ct_block = [0u8; CLIENT_TIME_BLOCK_SIZE];
    if !read_remote_bytes(
        handle,
        fw_va + OFF_FRAMEWORK_CLIENT_TIME as u64,
        &mut ct_block,
    ) {
        return None;
    }
    let eorzea_sec = read_i64_le(&ct_block, OFF_CT_EORZEA_TIME_REL)?;
    let override_sec = read_i64_le(&ct_block, OFF_CT_OVERRIDE_REL).unwrap_or(eorzea_sec);
    let is_overridden = ct_block.get(OFF_CT_IS_OVERRIDDEN_REL).copied().unwrap_or(0) != 0;
    Some(decode_client_time_eorzea_hour(
        eorzea_sec,
        override_sec,
        is_overridden,
    ))
}

fn read_live_housing_state(handle: HANDLE, housing_mgr_ptr_va: u64) -> Option<(u8, bool)> {
    let hm_va = read_remote_u64(handle, housing_mgr_ptr_va)?;
    if hm_va < 0x10000 {
        return None;
    }
    let indoor_va = read_remote_u64(handle, hm_va + OFF_HOUSING_INDOOR_TERRITORY as u64)?;
    if indoor_va < 0x10000 {
        return None;
    }
    let mut block = [0u8; INDOOR_STATE_BLOCK_SIZE];
    if !read_remote_bytes(handle, indoor_va + OFF_INDOOR_BRIGHTNESS as u64, &mut block) {
        return None;
    }
    let inv_b = block[0];
    if inv_b > 5 {
        return None;
    }
    let ssao_enable = block.get(OFF_INDOOR_SSAO_REL).copied().unwrap_or(1) != 0;
    Some((inv_b, ssao_enable))
}

fn find_process_id(target_name: &str) -> Result<Option<u32>, String> {
    // SAFETY: The snapshot is obtained by value and its lifetime is managed by OwnedHandle below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| format!("프로세스 목록 조회 실패: {e}"))?;
    let _guard = OwnedHandle(snap);

    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    // SAFETY: The snapshot is still owned and entry has the required dwSize and writable storage.
    if unsafe { Process32FirstW(snap, &mut entry) }.is_err() {
        return Ok(None);
    }

    loop {
        if utf16_z_to_string(&entry.szExeFile).eq_ignore_ascii_case(target_name) {
            return Ok(Some(entry.th32ProcessID));
        }
        // SAFETY: The same initialized entry and process snapshot remain alive during enumeration.
        if unsafe { Process32NextW(snap, &mut entry) }.is_err() {
            break;
        }
    }

    Ok(None)
}

fn find_module_base(pid: u32, target_module: &str) -> Result<u64, String> {
    for attempt in 0..3 {
        // SAFETY: This call takes a process id by value and returns an owned module snapshot.
        let snap = match unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid)
        } {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: GetLastError reads the calling thread's last-error value and takes no pointers.
                let err = unsafe { GetLastError() };
                if err == ERROR_BAD_LENGTH && attempt < 2 {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                return Err(format!("모듈 스냅샷 실패 (PID {pid}): {e}"));
            }
        };
        let _guard = OwnedHandle(snap);

        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: The snapshot is still owned and the writable entry has the required dwSize.
        if unsafe { Module32FirstW(snap, &mut entry) }.is_err() {
            return Err(format!("모듈 열거 실패 (PID {pid})"));
        }
        loop {
            if utf16_z_to_string(&entry.szModule).eq_ignore_ascii_case(target_module) {
                return Ok(entry.modBaseAddr as u64);
            }
            // SAFETY: The same initialized entry and module snapshot remain alive during enumeration.
            if unsafe { Module32NextW(snap, &mut entry) }.is_err() {
                break;
            }
        }
        return Err(format!("{target_module} 모듈 미발견 (PID {pid})"));
    }

    Err(format!("모듈 스냅샷 재시도 초과 (PID {pid})"))
}

fn is_process_alive(handle: HANDLE) -> bool {
    let mut exit_code = 0u32;
    // SAFETY: The attached process handle remains live and exit_code is writable for this call.
    unsafe { GetExitCodeProcess(handle, &mut exit_code).is_ok() && exit_code == EXIT_CODE_STILL_ACTIVE }
}

fn read_remote_u64(handle: HANDLE, addr: u64) -> Option<u64> {
    let mut buf = [0u8; 8];
    if read_remote_bytes(handle, addr, &mut buf) {
        Some(u64::from_le_bytes(buf))
    } else {
        None
    }
}

fn read_remote_bytes(handle: HANDLE, addr: u64, dst: &mut [u8]) -> bool {
    if dst.is_empty() {
        return true;
    }
    let mut bytes_read = 0usize;
    // SAFETY: The OS validates the remote address; the local destination has exactly dst.len() writable bytes.
    let ok = unsafe {
        ReadProcessMemory(
            handle,
            addr as usize as *const c_void,
            dst.as_mut_ptr().cast(),
            dst.len(),
            Some(&mut bytes_read),
        )
        .is_ok()
    };
    ok && bytes_read == dst.len()
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let s: [u8; 2] = bytes.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(s))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(s))
}

fn read_i32_le(bytes: &[u8], off: usize) -> Option<i32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(s))
}

fn read_i64_le(bytes: &[u8], off: usize) -> Option<i64> {
    let s: [u8; 8] = bytes.get(off..off + 8)?.try_into().ok()?;
    Some(i64::from_le_bytes(s))
}

fn read_u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    let s: [u8; 8] = bytes.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(s))
}

fn read_f32_le(bytes: &[u8], off: usize) -> Option<f32> {
    let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(f32::from_le_bytes(s))
}

fn read_mat4_f32(bytes: &[u8]) -> Result<[f32; 16], String> {
    if bytes.len() < 64 {
        return Err("행렬 버퍼 크기 부족".to_string());
    }
    let mut out = [0.0f32; 16];
    for (i, dst) in out.iter_mut().enumerate() {
        let s: [u8; 4] = bytes[i * 4..(i + 1) * 4]
            .try_into()
            .map_err(|_| "행렬 디코드 실패".to_string())?;
        *dst = f32::from_le_bytes(s);
    }
    Ok(out)
}
