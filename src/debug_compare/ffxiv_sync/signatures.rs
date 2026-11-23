use super::decode::{read_i32_le, read_u16_le, read_u32_le};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DerefMode {
    Pointer,
    Inline,
}

#[derive(Clone, Copy, Debug)]
pub struct AobSignature {
    #[expect(
        dead_code,
        reason = "retains human-readable singleton name alongside each AOB descriptor for diagnostics"
    )]
    pub name: &'static str,
    pub pattern: &'static [Option<u8>],
    pub disp_offset: usize,
    pub insn_len: usize,
    #[expect(
        dead_code,
        reason = "documents pointer vs inline resolution semantics directly on each verified signature"
    )]
    pub deref_mode: DerefMode,
}

// Retail Patch 7.58 Client::Graphics::Scene::CameraManager::Instance()
// 48 8B 05 ?? ?? ?? ?? 48 83 C1 10 48 C7 40 ?? ?? ?? ?? ?? (RVA 0x0290_BEF8, Pointer)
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

// Retail Patch 7.58 Client::System::Framework::Framework::Instance()
// 48 8B 1D ?? ?? ?? ?? 8B 7C 24 (RVA 0x0290_4928 == 0x0290_BE90, Pointer)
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

// Retail Patch 7.58 Client::Game::HousingManager::Instance()
// 48 89 1D ?? ?? ?? ?? EB 07 (RVA 0x02AF_B680, Pointer)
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

// Retail Patch 7.58 Client::Graphics::Environment::EnvManager::Instance()
// 0F 28 F2 48 8B 05 ?? ?? ?? ?? 0F B6 EA 48 8B F9 (RVA 0x0290_B4A0, Pointer)
pub const ENV_MGR_AOB: [Option<u8>; 16] = [
    Some(0x0F),
    Some(0x28),
    Some(0xF2),
    Some(0x48),
    Some(0x8B),
    Some(0x05),
    None,
    None,
    None,
    None,
    Some(0x0F),
    Some(0xB6),
    Some(0xEA),
    Some(0x48),
    Some(0x8B),
    Some(0xF9),
];

// Retail Patch 7.58 Client::Game::WeatherManager::Instance()
// 48 8D 0D ?? ?? ?? ?? 44 0F B7 45 ?? (RVA 0x028C_4B90, Inline — ZERO deref!)
pub const WEATHER_MGR_AOB: [Option<u8>; 12] = [
    Some(0x48),
    Some(0x8D),
    Some(0x0D),
    None,
    None,
    None,
    None,
    Some(0x44),
    Some(0x0F),
    Some(0xB7),
    Some(0x45),
    None,
];

// Retail Patch 7.58 Client::Graphics::Kernel::GraphicsConfig::Instance()
// 48 8B 05 ?? ?? ?? ?? 0F B6 8B ?? ?? ?? ?? 88 48 45 (RVA 0x0290_B470, Pointer)
pub const GRAPHICS_CONFIG_AOB: [Option<u8>; 17] = [
    Some(0x48),
    Some(0x8B),
    Some(0x05),
    None,
    None,
    None,
    None,
    Some(0x0F),
    Some(0xB6),
    Some(0x8B),
    None,
    None,
    None,
    None,
    Some(0x88),
    Some(0x48),
    Some(0x45),
];

// Retail Patch 7.58 Client::Game::GameMain::Instance()
// 48 8D 0D ?? ?? ?? ?? 0F 28 F2 48 89 44 24 ?? (RVA 0x02AA_9BE8, Inline — ZERO deref!)
pub const GAME_MAIN_AOB: [Option<u8>; 15] = [
    Some(0x48),
    Some(0x8D),
    Some(0x0D),
    None,
    None,
    None,
    None,
    Some(0x0F),
    Some(0x28),
    Some(0xF2),
    Some(0x48),
    Some(0x89),
    Some(0x44),
    Some(0x24),
    None,
];

pub const SIG_CAM_MGR: AobSignature = AobSignature {
    name: "CameraManager",
    pattern: &CAM_MGR_AOB,
    disp_offset: 3,
    insn_len: 7,
    deref_mode: DerefMode::Pointer,
};

pub const SIG_FRAMEWORK: AobSignature = AobSignature {
    name: "Framework",
    pattern: &FRAMEWORK_AOB,
    disp_offset: 3,
    insn_len: 7,
    deref_mode: DerefMode::Pointer,
};

pub const SIG_HOUSING_MGR: AobSignature = AobSignature {
    name: "HousingManager",
    pattern: &HOUSING_MGR_AOB,
    disp_offset: 3,
    insn_len: 7,
    deref_mode: DerefMode::Pointer,
};

pub const SIG_ENV_MGR: AobSignature = AobSignature {
    name: "EnvManager",
    pattern: &ENV_MGR_AOB,
    disp_offset: 6,
    insn_len: 10,
    deref_mode: DerefMode::Pointer,
};

pub const SIG_WEATHER_MGR: AobSignature = AobSignature {
    name: "WeatherManager",
    pattern: &WEATHER_MGR_AOB,
    disp_offset: 3,
    insn_len: 7,
    deref_mode: DerefMode::Inline,
};

pub const SIG_GRAPHICS_CONFIG: AobSignature = AobSignature {
    name: "GraphicsConfig",
    pattern: &GRAPHICS_CONFIG_AOB,
    disp_offset: 3,
    insn_len: 7,
    deref_mode: DerefMode::Pointer,
};

pub const SIG_GAME_MAIN: AobSignature = AobSignature {
    name: "GameMain",
    pattern: &GAME_MAIN_AOB,
    disp_offset: 3,
    insn_len: 7,
    deref_mode: DerefMode::Inline,
};

/// Maximum pattern length minus 1 across all 7 AOB patterns (`CAM_MGR_AOB` = 19 -> 18).
pub const MAX_AOB_OVERLAP: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FfxivResolvedRvas {
    pub cam_mgr: u32,
    pub framework: Option<u32>,
    pub housing_mgr: Option<u32>,
    pub env_mgr: Option<u32>,
    pub weather_mgr: Option<u32>,
    pub graphics_config: Option<u32>,
    pub game_main: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PartialResolvedRvas {
    pub cam_mgr: Option<u32>,
    pub framework: Option<u32>,
    pub housing_mgr: Option<u32>,
    pub env_mgr: Option<u32>,
    pub weather_mgr: Option<u32>,
    pub graphics_config: Option<u32>,
    pub game_main: Option<u32>,
}

impl PartialResolvedRvas {
    pub(super) fn scan_chunk(&mut self, buf: &[u8], chunk_start_rva: u32) {
        let slots: [(&mut Option<u32>, AobSignature); 7] = [
            (&mut self.cam_mgr, SIG_CAM_MGR),
            (&mut self.framework, SIG_FRAMEWORK),
            (&mut self.housing_mgr, SIG_HOUSING_MGR),
            (&mut self.env_mgr, SIG_ENV_MGR),
            (&mut self.weather_mgr, SIG_WEATHER_MGR),
            (&mut self.graphics_config, SIG_GRAPHICS_CONFIG),
            (&mut self.game_main, SIG_GAME_MAIN),
        ];
        for (slot, sig) in slots {
            if slot.is_none() {
                *slot = resolve_signature_in_slice(buf, chunk_start_rva, sig);
            }
        }
    }

    pub(super) fn all_found(&self) -> bool {
        self.cam_mgr.is_some()
            && self.framework.is_some()
            && self.housing_mgr.is_some()
            && self.env_mgr.is_some()
            && self.weather_mgr.is_some()
            && self.graphics_config.is_some()
            && self.game_main.is_some()
    }

    pub(super) fn finalize(self) -> Option<FfxivResolvedRvas> {
        Some(FfxivResolvedRvas {
            cam_mgr: self.cam_mgr?,
            framework: self.framework,
            housing_mgr: self.housing_mgr,
            env_mgr: self.env_mgr,
            weather_mgr: self.weather_mgr,
            graphics_config: self.graphics_config,
            game_main: self.game_main,
        })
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

#[cfg(test)]
pub fn count_aob_matches(haystack: &[u8], pattern: &[Option<u8>]) -> usize {
    if pattern.is_empty() || haystack.len() < pattern.len() {
        return 0;
    }
    let mut count = 0usize;
    let mut start = 0usize;
    while let Some(rel) = scan_aob(&haystack[start..], pattern) {
        count += 1;
        start += rel + 1;
        if start >= haystack.len() {
            break;
        }
    }
    count
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PeSectionSpan {
    pub virtual_address: u32,
    pub virtual_size: u32,
    pub raw_offset: u32,
    pub raw_size: u32,
}

pub(super) fn parse_pe_text_span(pe_header: &[u8]) -> Option<PeSectionSpan> {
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

pub fn resolve_rip_relative_rva(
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

pub fn resolve_signature_in_slice(slice: &[u8], base_rva: u32, sig: AobSignature) -> Option<u32> {
    let hit = scan_aob(slice, sig.pattern)?;
    resolve_rip_relative_rva(slice, base_rva, hit, sig.disp_offset, sig.insn_len)
}

pub fn resolve_ffxiv_rvas_from_pe_bytes(exe_bytes: &[u8]) -> Option<FfxivResolvedRvas> {
    let header_len = exe_bytes.len().min(0x1000);
    let span = parse_pe_text_span(&exe_bytes[..header_len])?;
    let raw_start = span.raw_offset as usize;
    let raw_len = span.raw_size.min(span.virtual_size) as usize;
    let text = exe_bytes.get(raw_start..raw_start.checked_add(raw_len)?)?;
    let mut partial = PartialResolvedRvas::default();
    partial.scan_chunk(text, span.virtual_address);
    partial.finalize()
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "available to the offline camera-signature regression"
    )
)]
pub fn resolve_cam_mgr_rva_from_pe_bytes(exe_bytes: &[u8]) -> Option<u32> {
    resolve_ffxiv_rvas_from_pe_bytes(exe_bytes).map(|r| r.cam_mgr)
}
