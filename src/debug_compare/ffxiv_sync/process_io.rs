use std::ffi::c_void;
use std::mem::size_of;
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_BAD_LENGTH, GetLastError, HANDLE,
};
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, PROCESSENTRY32W,
    Process32FirstW, Process32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE,
};

use super::decode::{
    CLIENT_TIME_BLOCK_SIZE, ClientEnvSample, ClientGraphicsSample, ClientIndoorSample,
    ClientTerritorySample, ClientTimeSample, ClientWeatherSample, ENV_MGR_BLOCK_SIZE,
    ENV_SCENE_WEATHER_ID_COUNT, GAME_MAIN_TERRITORY_BLOCK_SIZE, GRAPHICS_CONFIG_BLOCK_SIZE,
    INDOOR_STATE_BLOCK_SIZE, OFF_ENV_SCENE_WEATHER_IDS, OFF_FRAMEWORK_CLIENT_TIME,
    OFF_GAME_MAIN_TERRITORY_START, OFF_HOUSING_INDOOR_TERRITORY, OFF_INDOOR_BRIGHTNESS,
    SyncedCameraSample, WEATHER_MGR_BLOCK_SIZE, decode_client_time_block, decode_env_manager_block,
    decode_game_main_territory_block, decode_graphics_config_block, decode_indoor_territory_block,
    decode_weather_manager_block, extract_camera_from_ffxiv_matrices, read_f32_le, read_i32_le,
    read_mat4_f32, read_u64_le, utf16_z_to_string,
};
use super::signatures::{
    FfxivResolvedRvas, MAX_AOB_OVERLAP, PartialResolvedRvas, parse_pe_text_section,
};
use super::write_plan::{WriteOp, WriteTarget};

const TARGET_EXE_NAME: &str = "ffxiv_dx11.exe";
const EXIT_CODE_STILL_ACTIVE: u32 = 259;

// Scene::CameraManager: +0x50 CameraIndex (i32), +0x58 Cameras[14] (*Scene::Camera)
const OFF_MGR_CAM_INDEX: usize = 0x50;
const CAM_MGR_BLOCK_SIZE: usize = 0x78;
const MAX_SCENE_CAMERAS: usize = 14;

// Scene::Camera: +0xA0 ViewMatrix (Mat4), +0xE0 RenderCamera (*Render::Camera)
const OFF_SCENE_START: usize = 0x50;
const SCENE_BLOCK_SIZE: usize = 0x98;
const OFF_SCENE_VIEW_REL: usize = 0xA0 - OFF_SCENE_START;
const OFF_SCENE_RENDER_CAM_REL: usize = 0xE0 - OFF_SCENE_START;

// Render::Camera: +0x1A0 ProjectionMatrix (Mat4), +0x1F0 AspectRatio, +0x1F4 Near, +0x1F8 Far
const OFF_RENDER_PROJ: usize = 0x1A0;
const RENDER_BLOCK_SIZE: usize = 0x60;
const OFF_RENDER_ASPECT_REL: usize = 0x1F0 - OFF_RENDER_PROJ;
const OFF_RENDER_NEAR_REL: usize = 0x1F4 - OFF_RENDER_PROJ;
const OFF_RENDER_FAR_REL: usize = 0x1F8 - OFF_RENDER_PROJ;

#[derive(Debug)]
pub(super) struct OwnedHandle(pub(super) HANDLE);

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

pub(super) struct AttachedProcess {
    pub(super) read_handle: OwnedHandle,
    pub(super) write_handle: Option<OwnedHandle>,
    pub(super) pid: u32,
    pub(super) cam_mgr_ptr_va: u64,
    pub(super) framework_ptr_va: Option<u64>,
    pub(super) housing_mgr_ptr_va: Option<u64>,
    pub(super) env_mgr_ptr_va: Option<u64>,
    /// Inline static object (ZERO deref!).
    pub(super) weather_mgr_va: Option<u64>,
    pub(super) graphics_config_ptr_va: Option<u64>,
    /// Inline static object (ZERO deref!).
    pub(super) game_main_va: Option<u64>,
}

impl AttachedProcess {
    pub(super) fn ensure_write_handle(&mut self) -> Result<HANDLE, String> {
        if let Some(h) = &self.write_handle {
            return Ok(h.0);
        }
        let access =
            PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_VM_OPERATION | PROCESS_QUERY_INFORMATION;
        // SAFETY: The process identifier is passed by value and the returned handle is immediately owned.
        let raw = unsafe { OpenProcess(access, false, self.pid) }.map_err(|e| {
            if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
                "쓰기 권한 부족 (ffxiv_dx11.exe와 동일한 권한으로 Mirage Prism 실행 필요)"
                    .to_string()
            } else {
                format!("쓰기 OpenProcess 실패 (PID {}): {e}", self.pid)
            }
        })?;
        self.write_handle = Some(OwnedHandle(raw));
        Ok(raw)
    }

    pub(super) fn drop_write_handle(&mut self) {
        self.write_handle = None;
    }

    pub(super) fn has_live_indoor(&self) -> bool {
        resolve_indoor_territory_va(self.read_handle.0, self.housing_mgr_ptr_va).is_some()
    }
}

pub(crate) fn find_ffxiv_pid() -> Result<Option<u32>, String> {
    find_process_id(TARGET_EXE_NAME)
}

pub(super) fn try_attach_ffxiv() -> Result<AttachedProcess, String> {
    let Some(pid) = find_process_id(TARGET_EXE_NAME)? else {
        return Err("ffxiv_dx11.exe 미실행".to_string());
    };

    let access = PROCESS_VM_READ | PROCESS_QUERY_INFORMATION;
    // SAFETY: The process identifier is passed by value and the returned handle is immediately owned.
    let raw_handle = unsafe { OpenProcess(access, false, pid) }.map_err(|e| {
        if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
            "권한 부족 (ffxiv_dx11.exe가 관리자 권한이면 Mirage Prism도 관리자 권한 필요)"
                .to_string()
        } else {
            format!("OpenProcess 실패 (PID {pid}): {e}")
        }
    })?;
    let read_handle = OwnedHandle(raw_handle);

    let module_base = find_module_base(pid, TARGET_EXE_NAME)?;
    let mut pe_header = [0u8; 0x1000];
    if !read_remote_bytes(read_handle.0, module_base, &mut pe_header) {
        return Err(format!("PE 헤더 읽기 실패 (PID {pid})"));
    }

    let Some((text_rva, text_size)) = parse_pe_text_section(&pe_header) else {
        return Err("ffxiv_dx11.exe .text 섹션 파싱 실패".to_string());
    };

    let rvas = scan_remote_ffxiv_rvas(read_handle.0, module_base, text_rva, text_size)?;
    Ok(AttachedProcess {
        read_handle,
        write_handle: None,
        pid,
        cam_mgr_ptr_va: module_base.saturating_add(u64::from(rvas.cam_mgr)),
        framework_ptr_va: rvas
            .framework
            .map(|r| module_base.saturating_add(u64::from(r))),
        housing_mgr_ptr_va: rvas
            .housing_mgr
            .map(|r| module_base.saturating_add(u64::from(r))),
        env_mgr_ptr_va: rvas
            .env_mgr
            .map(|r| module_base.saturating_add(u64::from(r))),
        weather_mgr_va: rvas
            .weather_mgr
            .map(|r| module_base.saturating_add(u64::from(r))),
        graphics_config_ptr_va: rvas
            .graphics_config
            .map(|r| module_base.saturating_add(u64::from(r))),
        game_main_va: rvas
            .game_main
            .map(|r| module_base.saturating_add(u64::from(r))),
    })
}

fn scan_remote_ffxiv_rvas(
    handle: HANDLE,
    module_base: u64,
    text_rva: u32,
    text_size: u32,
) -> Result<FfxivResolvedRvas, String> {
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;

    let total = text_size as usize;
    let mut buf = Vec::with_capacity(CHUNK_SIZE + MAX_AOB_OVERLAP);
    let mut carry = Vec::<u8>::new();
    let mut offset = 0usize;
    let mut partial = PartialResolvedRvas::default();

    while offset < total {
        let step = CHUNK_SIZE.min(total - offset);
        buf.clear();
        buf.extend_from_slice(&carry);
        let prefix_len = buf.len();
        buf.resize(prefix_len + step, 0);

        let chunk_va = module_base + u64::from(text_rva) + offset as u64;
        if !read_remote_bytes(handle, chunk_va, &mut buf[prefix_len..]) {
            if offset > 0 {
                break;
            }
            return Err("ffxiv_dx11.exe .text 메모리 읽기 실패".to_string());
        }

        let chunk_start_rva = text_rva + (offset - prefix_len) as u32;
        partial.scan_chunk(&buf, chunk_start_rva);
        if partial.all_found() {
            break;
        }

        let keep = MAX_AOB_OVERLAP.min(buf.len());
        carry.clear();
        carry.extend_from_slice(&buf[buf.len() - keep..]);
        offset += step;
    }

    partial
        .finalize()
        .ok_or_else(|| "7.58 CameraManager AOB 미발견 (패치 불일치)".to_string())
}

pub(super) fn read_live_sample(
    proc: &AttachedProcess,
) -> Result<Option<SyncedCameraSample>, String> {
    let h = proc.read_handle.0;
    let Some(mut sample) = read_live_camera(h, proc.cam_mgr_ptr_va)? else {
        return Ok(None);
    };

    let client_time = proc
        .framework_ptr_va
        .and_then(|va| read_live_client_time(h, va));
    let env = proc.env_mgr_ptr_va.and_then(|va| read_live_env(h, va));
    let weather = proc.weather_mgr_va.and_then(|va| read_live_weather(h, va));
    let graphics = proc
        .graphics_config_ptr_va
        .and_then(|va| read_live_graphics(h, va));
    let indoor = read_live_indoor(h, proc.housing_mgr_ptr_va);
    let territory = proc.game_main_va.and_then(|va| read_live_territory(h, va));

    let hp_time = weather.is_some_and(|w| w.high_precision_time);
    sample.eorzea_hour = env
        .and_then(|e| e.day_time_hour())
        .or_else(|| client_time.map(|ct| ct.effective_eorzea_hour(hp_time)));
    sample.weather_id = env
        .and_then(|e| (e.active_weather != 0).then_some(u16::from(e.active_weather)))
        .or_else(|| weather.and_then(|w| (w.weather_id != 0).then_some(u16::from(w.weather_id))));
    sample.light_level = indoor.map(|i| i.inverted_brightness);
    sample.housing_ssao = indoor
        .map(|i| i.housing_ssao_enable)
        .or_else(|| graphics.map(|g| g.housing_ssao_enable));
    sample.client_time = client_time;
    sample.env = env;
    sample.weather = weather;
    sample.graphics = graphics;
    sample.indoor = indoor;
    sample.territory = territory;

    Ok(Some(sample))
}

pub(super) fn execute_write_ops(proc: &mut AttachedProcess, ops: &[WriteOp]) -> Result<(), String> {
    execute_ops_impl(proc, ops, false)
}

/// Best-effort restore executor: attempts every write operation even if an earlier target
/// (e.g., `IndoorTerritory` during a zone transition) becomes null or fails, ensuring
/// independent singletons like `Framework`, `WeatherManager`, and `GraphicsConfig` still restore.
pub(super) fn execute_restore_ops(
    proc: &mut AttachedProcess,
    ops: &[WriteOp],
) -> Result<(), String> {
    execute_ops_impl(proc, ops, true)
}

fn execute_ops_impl(
    proc: &mut AttachedProcess,
    ops: &[WriteOp],
    best_effort: bool,
) -> Result<(), String> {
    if ops.is_empty() {
        return Ok(());
    }
    let write_h = proc.ensure_write_handle()?;
    let read_h = proc.read_handle.0;
    let mut errors = Vec::new();
    for op in ops {
        let Some(base) = resolve_write_target_base(proc, read_h, op.target) else {
            let msg = format!("쓰기 대상 포인터 해석 실패 ({:?})", op.target);
            if !best_effort {
                return Err(msg);
            }
            errors.push(msg);
            continue;
        };
        let addr = base.saturating_add(op.offset);
        if !write_remote_bytes(write_h, addr, &op.bytes) {
            let msg = format!(
                "WriteProcessMemory 실패 ({:?}+0x{:X}, {}B)",
                op.target,
                op.offset,
                op.bytes.len()
            );
            if !best_effort {
                return Err(msg);
            }
            errors.push(msg);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn resolve_write_target_base(
    proc: &AttachedProcess,
    read_h: HANDLE,
    target: WriteTarget,
) -> Option<u64> {
    match target {
        WriteTarget::Framework => {
            let ptr = read_remote_u64(read_h, proc.framework_ptr_va?)?;
            (ptr >= 0x10000).then_some(ptr)
        }
        WriteTarget::WeatherManager => proc.weather_mgr_va.filter(|&va| va >= 0x10000),
        WriteTarget::GraphicsConfig => {
            let ptr = read_remote_u64(read_h, proc.graphics_config_ptr_va?)?;
            (ptr >= 0x10000).then_some(ptr)
        }
        WriteTarget::IndoorTerritory => {
            resolve_indoor_territory_va(read_h, proc.housing_mgr_ptr_va)
        }
    }
}

fn read_live_camera(
    handle: HANDLE,
    cam_mgr_ptr_va: u64,
) -> Result<Option<SyncedCameraSample>, String> {
    let Some(cam_mgr_va) = read_remote_u64(handle, cam_mgr_ptr_va) else {
        return Err("CameraManager 포인터 읽기 실패".to_string());
    };
    if cam_mgr_va < 0x10000 {
        return Ok(None);
    }

    let mut mgr_block = [0u8; CAM_MGR_BLOCK_SIZE];
    if !read_remote_bytes(
        handle,
        cam_mgr_va + OFF_MGR_CAM_INDEX as u64,
        &mut mgr_block,
    ) {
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
    if !read_remote_bytes(
        handle,
        scene_cam_va + OFF_SCENE_START as u64,
        &mut scene_block,
    ) {
        return Ok(None);
    }

    let render_cam_va = read_u64_le(&scene_block, OFF_SCENE_RENDER_CAM_REL).unwrap_or(0);
    if render_cam_va < 0x10000 {
        return Ok(None);
    }
    let view_raw = read_mat4_f32(&scene_block[OFF_SCENE_VIEW_REL..OFF_SCENE_VIEW_REL + 64])?;

    let mut render_block = [0u8; RENDER_BLOCK_SIZE];
    if !read_remote_bytes(
        handle,
        render_cam_va + OFF_RENDER_PROJ as u64,
        &mut render_block,
    ) {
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

fn read_live_client_time(handle: HANDLE, framework_ptr_va: u64) -> Option<ClientTimeSample> {
    let fw_va = read_remote_u64(handle, framework_ptr_va)?;
    if fw_va < 0x10000 {
        return None;
    }
    let mut block = [0u8; CLIENT_TIME_BLOCK_SIZE];
    if !read_remote_bytes(handle, fw_va + OFF_FRAMEWORK_CLIENT_TIME as u64, &mut block) {
        return None;
    }
    decode_client_time_block(&block)
}

fn read_live_env(handle: HANDLE, env_mgr_ptr_va: u64) -> Option<ClientEnvSample> {
    let env_va = read_remote_u64(handle, env_mgr_ptr_va)?;
    if env_va < 0x10000 {
        return None;
    }
    let mut block = [0u8; ENV_MGR_BLOCK_SIZE];
    if !read_remote_bytes(handle, env_va, &mut block) {
        return None;
    }
    let (mut sample, env_scene_va) = decode_env_manager_block(&block)?;
    if env_scene_va >= 0x10000 {
        let mut weather_ids = [0u8; ENV_SCENE_WEATHER_ID_COUNT];
        if read_remote_bytes(
            handle,
            env_scene_va + OFF_ENV_SCENE_WEATHER_IDS as u64,
            &mut weather_ids,
        ) {
            sample.zone_weather_ids = weather_ids;
        }
    }
    Some(sample)
}

fn read_live_weather(handle: HANDLE, weather_mgr_va: u64) -> Option<ClientWeatherSample> {
    if weather_mgr_va < 0x10000 {
        return None;
    }
    let mut block = [0u8; WEATHER_MGR_BLOCK_SIZE];
    if !read_remote_bytes(handle, weather_mgr_va, &mut block) {
        return None;
    }
    decode_weather_manager_block(&block)
}

fn read_live_graphics(handle: HANDLE, graphics_config_ptr_va: u64) -> Option<ClientGraphicsSample> {
    let gc_va = read_remote_u64(handle, graphics_config_ptr_va)?;
    if gc_va < 0x10000 {
        return None;
    }
    let mut block = [0u8; GRAPHICS_CONFIG_BLOCK_SIZE];
    if !read_remote_bytes(handle, gc_va, &mut block) {
        return None;
    }
    decode_graphics_config_block(&block)
}

fn resolve_indoor_territory_va(handle: HANDLE, housing_mgr_ptr_va: Option<u64>) -> Option<u64> {
    let hm_va = read_remote_u64(handle, housing_mgr_ptr_va?)?;
    if hm_va < 0x10000 {
        return None;
    }
    let indoor_va = read_remote_u64(handle, hm_va + OFF_HOUSING_INDOOR_TERRITORY as u64)?;
    (indoor_va >= 0x10000).then_some(indoor_va)
}

fn read_live_indoor(handle: HANDLE, housing_mgr_ptr_va: Option<u64>) -> Option<ClientIndoorSample> {
    let indoor_va = resolve_indoor_territory_va(handle, housing_mgr_ptr_va)?;
    let mut block = [0u8; INDOOR_STATE_BLOCK_SIZE];
    if !read_remote_bytes(handle, indoor_va + OFF_INDOOR_BRIGHTNESS as u64, &mut block) {
        return None;
    }
    decode_indoor_territory_block(&block)
}

fn read_live_territory(handle: HANDLE, game_main_va: u64) -> Option<ClientTerritorySample> {
    if game_main_va < 0x10000 {
        return None;
    }
    let mut block = [0u8; GAME_MAIN_TERRITORY_BLOCK_SIZE];
    if !read_remote_bytes(
        handle,
        game_main_va + OFF_GAME_MAIN_TERRITORY_START as u64,
        &mut block,
    ) {
        return None;
    }
    decode_game_main_territory_block(&block)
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
        let flags = TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32;
        // SAFETY: This call takes a process id by value and returns an owned module snapshot.
        let snap_res = unsafe { CreateToolhelp32Snapshot(flags, pid) };
        let snap = match snap_res {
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

pub(super) fn is_process_alive(handle: HANDLE) -> bool {
    let mut exit_code = 0u32;
    // SAFETY: The attached process handle remains live and exit_code is writable for this call.
    unsafe {
        GetExitCodeProcess(handle, &mut exit_code).is_ok() && exit_code == EXIT_CODE_STILL_ACTIVE
    }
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

fn write_remote_bytes(handle: HANDLE, addr: u64, src: &[u8]) -> bool {
    if src.is_empty() {
        return true;
    }
    let mut bytes_written = 0usize;
    // SAFETY: The OS validates the remote writable address; src provides exactly src.len() readable bytes.
    let ok = unsafe {
        WriteProcessMemory(
            handle,
            addr as usize as *const c_void,
            src.as_ptr().cast(),
            src.len(),
            Some(&mut bytes_written),
        )
        .is_ok()
    };
    ok && bytes_written == src.len()
}
