use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use egui::{Align, FontId, Frame, Layout, Margin, RichText};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_MODE_DESC, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_MWA_NO_ALT_ENTER, DXGI_SWAP_CHAIN_DESC, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice, IDXGIFactory, IDXGISwapChain,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_RETURN};
use windows::core::Interface;

use super::clipboard;
use super::file_dialog::pick_folder_dialog;
use super::native::NativeWindow;
use super::wndproc::{ImeInput, InputEvent};
use crate::game_path::{
    GameDirError, GameDirInfo, discover_installed_game_dirs, format_languages_summary,
    inspect_game_dir, inspect_language_client_dir, paths_same,
};
use crate::i18n::UiLanguage;
use crate::settings::{AppSettings, GraphicsPreset, compute_effective_ppp, save_settings};
use crate::ui::editor::theme::{
    self, ButtonTone, GLASS_DANGER_TEXT, GLASS_HUD_BG, GLASS_MUTED, GLASS_OK, GLASS_TEXT, sp,
};
use crate::ui::{CustomUiFrame, UiOverlay, UiPlatformSync};

struct OnboardingSwapChain {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain,
    rtv: ID3D11RenderTargetView,
    width: u32,
    height: u32,
}

impl OnboardingSwapChain {
    fn new(hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        let mut device = None;
        let mut ctx = None;
        let levels = [D3D_FEATURE_LEVEL_11_0];
        // SAFETY: Stack feature levels and COM out pointers remain valid for D3D11CreateDevice.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .context("Onboarding D3D11CreateDevice failed")?;
        }
        let device = device.ok_or_else(|| anyhow!("D3D11 device null"))?;
        let ctx = ctx.ok_or_else(|| anyhow!("D3D11 context null"))?;

        let dxgi_dev: IDXGIDevice = device.cast()?;
        // SAFETY: Live DXGI device returns referenced adapter and factory.
        let adapter: IDXGIAdapter = unsafe { dxgi_dev.GetAdapter()? };
        // SAFETY: Adapter provides its parent factory.
        let factory: IDXGIFactory = unsafe { adapter.GetParent()? };
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Width: width.max(64),
                Height: height.max(64),
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            OutputWindow: hwnd,
            Windowed: true.into(),
            SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
            Flags: 0,
        };
        let mut sc = None;
        // SAFETY: HWND stays live through swap-chain creation.
        unsafe {
            factory
                .CreateSwapChain(&device, &desc, &mut sc)
                .ok()
                .context("Onboarding CreateSwapChain failed")?;
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
        }
        let swap_chain = sc.ok_or_else(|| anyhow!("SwapChain null"))?;
        let rtv = create_backbuffer_rtv(&device, &swap_chain)?;
        Ok(Self {
            device,
            ctx,
            swap_chain,
            rtv,
            width: width.max(64),
            height: height.max(64),
        })
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let w = width.max(64);
        let h = height.max(64);
        let mut dummy = None;
        // SAFETY: Immediate context is unbound and backbuffer view replaced atomically.
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.Flush();
        }
        let desc = windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC {
            Width: 8,
            Height: 8,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let mut dummy_tex = None;
        // SAFETY: Temporary render target is released immediately after ResizeBuffers replaces self.rtv.
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut dummy_tex))?;
            let tex = dummy_tex.ok_or_else(|| anyhow!("dummy tex null"))?;
            self.device
                .CreateRenderTargetView(&tex, None, Some(&mut dummy))?;
        }
        self.rtv = dummy.ok_or_else(|| anyhow!("dummy rtv null"))?;
        // SAFETY: Backbuffer references were released above before ResizeBuffers.
        unsafe {
            self.swap_chain
                .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.rtv = create_backbuffer_rtv(&self.device, &self.swap_chain)?;
        self.width = w;
        self.height = h;
        Ok(())
    }

    fn clear(&self) {
        // SAFETY: self.rtv is the active backbuffer render target view.
        unsafe {
            self.ctx
                .ClearRenderTargetView(&self.rtv, &[0.055, 0.070, 0.098, 1.0]);
        }
    }

    fn present(&self) {
        // SAFETY: Swap chain and HWND remain live across Present.
        unsafe {
            let _ = self.swap_chain.Present(1, Default::default());
        }
    }
}

fn create_backbuffer_rtv(
    device: &ID3D11Device,
    swap_chain: &IDXGISwapChain,
) -> Result<ID3D11RenderTargetView> {
    // SAFETY: Buffer 0 of a valid IDXGISwapChain yields an AddRef'd ID3D11Texture2D.
    let tex: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0)? };
    let mut rtv = None;
    // SAFETY: tex is a valid swap-chain backbuffer.
    unsafe {
        device.CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
    }
    rtv.ok_or_else(|| anyhow!("Failed to create backbuffer RTV"))
}

struct OnboardingState {
    ui_lang: UiLanguage,
    path_text: String,
    detected: Vec<GameDirInfo>,
    validation: Result<GameDirInfo, GameDirError>,
    extra_dirs: Vec<GameDirInfo>,
    preset: GraphicsPreset,
    browse_requested: bool,
    add_extra_requested: bool,
    remove_extra_idx: Option<usize>,
    start_requested: bool,
    exit_requested: bool,
}

impl OnboardingState {
    fn from_settings(settings: &AppSettings) -> Self {
        let detected = discover_installed_game_dirs();
        let initial_path = settings
            .game_dir
            .clone()
            .or_else(|| detected.first().map(|d| d.game_dir.clone()))
            .unwrap_or_default();
        let path_text = initial_path.to_string_lossy().into_owned();
        let validation = inspect_game_dir(Path::new(&path_text));
        let extra_dirs = settings
            .extra_game_dirs
            .iter()
            .filter_map(|p| inspect_language_client_dir(p).ok())
            .filter(|info| !info.languages.is_empty())
            .collect();
        Self {
            ui_lang: settings.resolved_ui_language(),
            path_text,
            detected,
            validation,
            extra_dirs,
            preset: GraphicsPreset::detect_settings(&settings.graphics)
                .unwrap_or(GraphicsPreset::Maximum),
            browse_requested: false,
            add_extra_requested: false,
            remove_extra_idx: None,
            start_requested: false,
            exit_requested: false,
        }
    }

    fn revalidate(&mut self) {
        let primary = Path::new(self.path_text.trim());
        self.validation = inspect_game_dir(primary);
        self.extra_dirs
            .retain(|info| !paths_same(&info.game_dir, primary));
    }

    fn add_extra_dir(&mut self, info: GameDirInfo) {
        let primary = Path::new(self.path_text.trim());
        if info.languages.is_empty()
            || paths_same(&info.game_dir, primary)
            || self
                .extra_dirs
                .iter()
                .any(|e| paths_same(&e.game_dir, &info.game_dir))
        {
            return;
        }
        self.extra_dirs.push(info);
    }
}

pub fn run_onboarding(settings: &mut AppSettings, presets_root: &Path) -> Result<Option<PathBuf>> {
    let mut window = NativeWindow::create_with_mode(760, 680, false, (760, 680))?;
    window.title("Mirage Prism — Setup".to_owned());
    let (init_w, init_h) = window.client_size();
    let mut gpu = OnboardingSwapChain::new(window.hwnd, init_w, init_h)?;
    let mut ui = UiOverlay::new(&gpu.device)?;
    let mut state = OnboardingState::from_settings(settings);

    window.show();
    let mut last_tick = Instant::now();
    loop {
        window.pump();
        let (w, h) = window.client_size();
        ui.set_ui_scale_override(Some(window.dpi_scale().clamp(1.0, 2.0)));
        ui.set_pixels_per_point(w, h, window.dpi_scale());
        dispatch_onboarding_inputs(&window, &mut ui, &mut state);
        window.messages.finish_pointer_dispatch(window.hwnd);

        if state.exit_requested || window.messages.closing.get() {
            return Ok(None);
        }
        if state.browse_requested {
            state.browse_requested = false;
            let initial = PathBuf::from(state.path_text.trim());
            let title = state.ui_lang.pick(
                "FFXIV 게임 설치 폴더 선택 (game 또는 설치 루트)",
                "Select FFXIV installation folder",
                "FFXIV インストールフォルダーを選択",
            );
            if let Some(picked) = pick_folder_dialog(
                Some(window.hwnd),
                title,
                initial.is_dir().then_some(&initial),
            ) {
                state.path_text = crate::game_path::normalize_game_dir(&picked)
                    .to_string_lossy()
                    .into_owned();
                state.revalidate();
            }
        }
        if state.add_extra_requested {
            state.add_extra_requested = false;
            let title = state.ui_lang.pick(
                "추가 언어 데이터를 불러올 FFXIV 클라이언트 폴더 선택",
                "Select additional FFXIV client folder for language data",
                "言語データを読み込むFFXIVクライアントを選択",
            );
            if let Some(picked) = pick_folder_dialog(Some(window.hwnd), title, None)
                && let Ok(info) = inspect_language_client_dir(&picked)
            {
                state.add_extra_dir(info);
            }
        }
        if let Some(idx) = state.remove_extra_idx.take()
            && idx < state.extra_dirs.len()
        {
            state.extra_dirs.remove(idx);
        }
        if state.start_requested {
            state.start_requested = false;
            if let Ok(valid) = &state.validation {
                settings.interface.ui_language = Some(state.ui_lang);
                settings.game_dir = Some(valid.game_dir.clone());
                settings.extra_game_dirs = state
                    .extra_dirs
                    .iter()
                    .map(|info| info.game_dir.clone())
                    .collect();
                settings.onboarding_completed = true;
                state.preset.apply_to_settings(&mut settings.graphics);
                let _ = save_settings(presets_root, settings);
                return Ok(Some(valid.game_dir.clone()));
            }
        }

        if let Some((rw, rh)) = window.messages.resize.take() {
            gpu.resize(rw, rh)?;
        }

        let now = Instant::now();
        let dt = now
            .duration_since(last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.1);
        last_tick = now;

        gpu.clear();
        let lang = state.ui_lang;
        let ppp = compute_effective_ppp(
            w,
            h,
            window.dpi_scale(),
            Some(window.dpi_scale().clamp(1.0, 2.0)),
        );
        let ((), platform) = ui.render_custom(
            CustomUiFrame {
                device: &gpu.device,
                ctx: &gpu.ctx,
                rtv: &gpu.rtv,
                width: gpu.width,
                height: gpu.height,
                dpi_scale: window.dpi_scale(),
                dt_sec: dt,
            },
            lang,
            14.0,
            |ctx| draw_onboarding_ui(ctx, &mut state),
        )?;
        sync_onboarding_platform(&mut window, &platform, ppp);
        gpu.present();
    }
}

fn dispatch_onboarding_inputs(
    window: &NativeWindow,
    ui: &mut UiOverlay,
    state: &mut OnboardingState,
) {
    for event in window.messages.take() {
        match event {
            InputEvent::Key {
                vk,
                down,
                repeat,
                modifiers: [shift, ctrl, alt],
            } => {
                ui.on_modifiers(shift, ctrl, alt);
                if down && ctrl && !alt {
                    match vk as u8 {
                        b'C' => ui.on_copy(),
                        b'X' => ui.on_cut(),
                        b'V' => {
                            if let Ok(Some(text)) = clipboard::read_text(window.hwnd) {
                                ui.on_paste(text);
                            }
                        }
                        _ => {}
                    }
                }
                ui.on_key(vk, down, repeat);
                if down && !repeat && VIRTUAL_KEY(vk) == VK_RETURN && state.validation.is_ok() {
                    state.start_requested = true;
                }
            }
            InputEvent::Char(ch) => ui.on_char(ch),
            InputEvent::Ime(ime) => {
                let mapped = match ime {
                    ImeInput::Enabled => egui::ImeEvent::Enabled,
                    ImeInput::Preedit(s) => egui::ImeEvent::Preedit(s),
                    ImeInput::Commit(s) => egui::ImeEvent::Commit(s),
                    ImeInput::Disabled => egui::ImeEvent::Disabled,
                };
                ui.on_ime(mapped);
            }
            InputEvent::FocusGained(mods) => ui.gain_focus(mods),
            InputEvent::FocusLost | InputEvent::CaptureLost => {
                let _ = ui.cancel_input(matches!(event, InputEvent::FocusLost));
            }
            InputEvent::CloseRequested => state.exit_requested = true,
            InputEvent::Move(x, y) => ui.on_mouse_move(x, y),
            InputEvent::Button {
                x,
                y,
                button,
                down,
                modifiers: [shift, ctrl, alt],
            } => {
                ui.on_modifiers(shift, ctrl, alt);
                ui.on_mouse_button(x, y, button, down);
            }
            InputEvent::Wheel {
                delta,
                modifiers: [shift, ctrl, alt],
                ..
            } => {
                ui.on_modifiers(shift, ctrl, alt);
                ui.on_mouse_wheel(delta);
            }
            InputEvent::ToggleFullscreen | InputEvent::Rotate(_, _) => {}
            #[cfg(any(debug_assertions, feature = "debug-compare"))]
            InputEvent::DropFile(_) => {}
        }
    }
}

fn sync_onboarding_platform(window: &mut NativeWindow, platform: &UiPlatformSync, ppp: f32) {
    window.sync_ime(platform.ime, ppp);
    if let Some(text) = &platform.copy_text {
        let _ = clipboard::copy_text(window.hwnd, text);
    }
    window.apply_cursor_icon(platform.cursor_icon);
}

fn draw_onboarding_ui(ctx: &egui::Context, state: &mut OnboardingState) {
    let lang = state.ui_lang;
    let panel_frame = Frame::NONE
        .fill(GLASS_HUD_BG)
        .inner_margin(Margin::same(22));
    egui::CentralPanel::default()
        .frame(panel_frame)
        .show(ctx, |ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            theme::VScroll::new("mp_onboarding_scroll")
                .max_height((ui.available_height() - 48.0).max(160.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(lang.pick(
                            "Mirage Prism 초기 설정",
                            "Mirage Prism Setup",
                            "Mirage Prism 初期設定",
                        ))
                        .font(FontId::proportional(20.0))
                        .strong()
                        .color(GLASS_TEXT),
                    );
                    ui.add_space(sp::XS);
                    ui.add(
                        egui::Label::new(
                            RichText::new(lang.pick(
                                "사용할 언어와 FFXIV 클라이언트 설치 경로, 기본 그래픽 품질을 선택해 주세요.",
                                "Choose your interface language, FFXIV installation path, and default graphics preset.",
                                "表示言語、FFXIVクライアントのインストール先、および画質プリセットを設定します。",
                            ))
                            .small()
                            .color(GLASS_MUTED),
                        )
                        .wrap(),
                    );
                    ui.add_space(sp::L);

                    draw_language_section(ui, state);
                    ui.add_space(sp::M);
                    draw_path_section(ui, state);
                    ui.add_space(sp::M);
                    draw_preset_section(ui, state);
                });

            ui.add_space(sp::M);
            theme::hairline(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = sp::M;
                let can_start = state.validation.is_ok();
                if theme::toned_button(
                    ui,
                    lang.pick("시작하기", "Start", "始める"),
                    ButtonTone::Primary,
                    false,
                    can_start,
                )
                .clicked()
                {
                    state.start_requested = true;
                }
                if theme::toned_button(
                    ui,
                    lang.pick("종료", "Exit", "終了"),
                    ButtonTone::Ghost,
                    false,
                    true,
                )
                .clicked()
                {
                    state.exit_requested = true;
                }
            });
        });
}

fn draw_language_section(ui: &mut egui::Ui, state: &mut OnboardingState) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick(
                "인터페이스 언어",
                "Interface Language",
                "インターフェース言語",
            ),
            |_| {},
        );
        ui.add_space(sp::S);
        let choices = [
            (UiLanguage::Ko, UiLanguage::Ko.display_label(), ""),
            (UiLanguage::En, UiLanguage::En.display_label(), ""),
            (UiLanguage::Ja, UiLanguage::Ja.display_label(), ""),
        ];
        theme::segmented(ui, &mut state.ui_lang, &choices);
    });
}

fn draw_path_section(ui: &mut egui::Ui, state: &mut OnboardingState) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick(
                "FFXIV 게임 설치 경로",
                "FFXIV Installation Folder",
                "FFXIV インストールフォルダー",
            ),
            |_| {},
        );
        ui.add_space(sp::S);

        if !state.detected.is_empty() {
            ui.label(
                RichText::new(lang.pick(
                    "자동 감지된 클라이언트:",
                    "Detected installations:",
                    "検出されたクライアント:",
                ))
                .small()
                .color(GLASS_MUTED),
            );
            ui.add_space(sp::XS);
            for info in state.detected.clone() {
                let path_str = info.game_dir.to_string_lossy().into_owned();
                let selected =
                    Path::new(state.path_text.trim()) == info.game_dir.as_path();
                let ver = info.version.as_deref().unwrap_or("7.x");
                let langs = format_languages_summary(&info.languages);
                let label = format!("{path_str}  ({ver} · {langs})");
                if ui.selectable_label(selected, label).clicked() {
                    state.path_text = path_str;
                    state.revalidate();
                }
            }
            ui.add_space(sp::S);
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            let btn_lbl = lang.pick("폴더 찾아보기...", "Browse...", "参照...");
            let btn_w = 112.0;
            let edit_w = (ui.available_width() - btn_w - sp::S).max(120.0);
            let resp = ui
                .scope(|ui| {
                    theme::apply_recessed_input_visuals(ui);
                    ui.add(
                        egui::TextEdit::singleline(&mut state.path_text)
                            .desired_width(edit_w)
                            .hint_text(r"C:\Program Files (x86)\SquareEnix\FINAL FANTASY XIV - A Realm Reborn\game"),
                    )
                })
                .inner;
            if resp.changed() {
                state.revalidate();
            }
            if theme::toned_button(ui, btn_lbl, ButtonTone::Secondary, false, true).clicked() {
                state.browse_requested = true;
            }
        });
        ui.add_space(sp::S);

        match &state.validation {
            Ok(info) => {
                let ver = info.version.as_deref().unwrap_or("7.x");
                let langs = format_languages_summary(&info.languages);
                let msg = match lang {
                    UiLanguage::Ko => {
                        format!("확인됨 · 버전 {ver} · 지원 데이터 언어: {langs}")
                    }
                    UiLanguage::En => format!("Verified · Version {ver} · Client languages: {langs}"),
                    UiLanguage::Ja => format!("確認済み · バージョン {ver} · 対応言語: {langs}"),
                };
                ui.add(
                    egui::Label::new(RichText::new(msg).small().color(GLASS_OK)).wrap(),
                );
            }
            Err(GameDirError::MissingDirectory) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(lang.pick(
                            "유효한 폴더를 선택해 주세요.",
                            "Please select an existing FFXIV folder.",
                            "存在するFFXIVフォルダーを選択してください。",
                        ))
                        .small()
                        .color(GLASS_DANGER_TEXT),
                    )
                    .wrap(),
                );
            }
            Err(GameDirError::MissingSqPack) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(lang.pick(
                            "sqpack 데이터를 찾을 수 없습니다. `game` 폴더 또는 상위 설치 폴더를 지정해 주세요.",
                            "Could not find sqpack data. Select the `game` folder or the installation root folder.",
                            "sqpackデータが見つかりません。`game`フォルダーまたはインストール先を選択してください。",
                        ))
                        .small()
                        .color(GLASS_DANGER_TEXT),
                    )
                    .wrap(),
                );
            }
            Err(GameDirError::PreDawntrail { version }) => {
                let ver_str = version.as_deref().unwrap_or("unknown");
                let msg = match lang {
                    UiLanguage::Ko => format!(
                        "7.x(황금의 유산) 이후 클라이언트만 지원합니다 (감지된 버전: {ver_str})."
                    ),
                    UiLanguage::En => {
                        format!("FFXIV 7.x (Dawntrail) or newer is required (detected: {ver_str}).")
                    }
                    UiLanguage::Ja => {
                        format!("FFXIV 7.x（黄金のレガシー）以降のみ対応しています（検出: {ver_str}）。")
                    }
                };
                ui.add(
                    egui::Label::new(RichText::new(msg).small().color(GLASS_DANGER_TEXT)).wrap(),
                );
            }
        }

        ui.add_space(sp::S);
        draw_extra_paths_section(ui, state, lang);

        ui.add_space(sp::S);
        let baseline_note = lang.pick(
            "Mirage Prism은 글로벌 7.x 클라이언트를 기준으로 개발·검증됩니다. 한국/중국/대만 7.x 클라이언트도 사용할 수 있으며, 클라이언트에 없는 가구는 원본 데이터를 보존한 채 플레이스홀더로 표시됩니다.",
            "Mirage Prism is developed and verified on the Global 7.x client. KR/CN/TW 7.x clients also work; furnishings missing from a local client are preserved cleanly and shown as placeholders.",
            "Mirage Prismはグローバル版7.xを基準に開発されています。韓国/中国/台湾版7.xも利用でき、未収録の家具は元のデータを保持したままプレースホルダーとして表示されます。",
        );
        ui.add(
            egui::Label::new(RichText::new(baseline_note).small().color(GLASS_MUTED)).wrap(),
        );
    });
}

fn draw_extra_paths_section(ui: &mut egui::Ui, state: &mut OnboardingState, lang: UiLanguage) {
    theme::hairline(ui);
    ui.add_space(sp::S);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(lang.pick(
                "추가 언어 데이터 클라이언트 (선택)",
                "Additional Language Clients (Optional)",
                "追加言語データクライアント（任意）",
            ))
            .small()
            .color(GLASS_TEXT),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::toned_button(
                ui,
                lang.pick("경로 추가...", "Add...", "パス追加..."),
                ButtonTone::Secondary,
                false,
                true,
            )
            .clicked()
            {
                state.add_extra_requested = true;
            }
        });
    });

    let primary_trimmed = state.path_text.trim().to_owned();
    let mut quick_add = None;
    for info in &state.detected {
        let already = paths_same(&info.game_dir, Path::new(&primary_trimmed))
            || state
                .extra_dirs
                .iter()
                .any(|e| paths_same(&e.game_dir, &info.game_dir));
        if already || info.languages.is_empty() {
            continue;
        }
        ui.add_space(sp::XS);
        let langs = format_languages_summary(&info.languages);
        let btn_text = format!("+ {}  ({langs})", info.game_dir.display());
        if ui.selectable_label(false, btn_text).clicked() {
            quick_add = Some(info.clone());
        }
    }
    if let Some(info) = quick_add {
        state.add_extra_dir(info);
    }

    for (idx, info) in state.extra_dirs.iter().enumerate() {
        ui.add_space(sp::XS);
        let langs = format_languages_summary(&info.languages);
        let label = format!("[{langs}] {}", info.game_dir.display());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            ui.add(egui::Label::new(RichText::new(label).small().color(GLASS_TEXT)).truncate());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::toned_button(
                    ui,
                    lang.pick("제거", "Remove", "削除"),
                    ButtonTone::Ghost,
                    false,
                    true,
                )
                .clicked()
                {
                    state.remove_extra_idx = Some(idx);
                }
            });
        });
    }
}

fn draw_preset_section(ui: &mut egui::Ui, state: &mut OnboardingState) {
    let lang = state.ui_lang;
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::section_header(
            ui,
            None,
            lang.pick(
                "그래픽 간단 설정",
                "Graphics Presets",
                "グラフィック設定プリセット",
            ),
            |_| {},
        );
        ui.add_space(sp::S);
        let combo_w = ui.available_width().clamp(200.0, 320.0);
        egui::ComboBox::from_id_salt("mp_onboard_graphics_preset")
            .width(combo_w)
            .selected_text(state.preset.label(lang))
            .show_ui(ui, |ui| {
                for preset in GraphicsPreset::ALL {
                    ui.selectable_value(&mut state.preset, preset, preset.label(lang));
                }
            });
        ui.add_space(sp::XS);
        ui.add(
            egui::Label::new(
                RichText::new(state.preset.description(lang))
                    .small()
                    .color(GLASS_MUTED),
            )
            .wrap(),
        );
    });
}
