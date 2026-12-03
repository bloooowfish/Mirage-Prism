use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow};
use mirage_ui::onboarding::{
    OnboardingAction, OnboardingOutcome, OnboardingState, draw_onboarding_ui,
};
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
use crate::settings::{AppSettings, compute_effective_ppp, save_settings};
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

pub fn run_onboarding(settings: &mut AppSettings, presets_root: &Path) -> Result<Option<PathBuf>> {
    let mut window = NativeWindow::create_with_mode(760, 680, false, (760, 680))?;
    window.title("Mirage Prism — Setup".to_owned());
    let (init_w, init_h) = window.client_size();
    let mut gpu = OnboardingSwapChain::new(window.hwnd, init_w, init_h)?;
    let mut ui = UiOverlay::new(&gpu.device)?;
    let mut state = OnboardingState::from_settings(settings);
    let mut pending_outcome = OnboardingOutcome::default();

    window.show();
    let mut last_tick = Instant::now();
    loop {
        window.pump();
        let (w, h) = window.client_size();
        ui.set_ui_scale_override(Some(window.dpi_scale().clamp(1.0, 2.0)));
        ui.set_pixels_per_point(w, h, window.dpi_scale());
        dispatch_onboarding_inputs(&window, &mut ui, &state, &mut pending_outcome);
        window.messages.finish_pointer_dispatch(window.hwnd);

        if window.messages.closing.get() {
            return Ok(None);
        }
        if let Some(exit_result) = handle_onboarding_action(
            &window,
            &mut state,
            settings,
            presets_root,
            pending_outcome.take(),
        ) {
            return Ok(exit_result);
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
        let (outcome, platform) = ui.render_custom(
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
        pending_outcome = outcome;
        sync_onboarding_platform(&mut window, &platform, ppp);
        gpu.present();
    }
}

fn handle_onboarding_action(
    window: &NativeWindow,
    state: &mut OnboardingState,
    settings: &mut AppSettings,
    presets_root: &Path,
    action: Option<OnboardingAction>,
) -> Option<Option<PathBuf>> {
    match action? {
        OnboardingAction::Exit => Some(None),
        OnboardingAction::BrowseGameDir => {
            let initial = state.initial_browse_dir();
            if let Some(picked) = pick_folder_dialog(
                Some(window.hwnd),
                state.browse_game_dir_title(),
                initial.as_deref(),
            ) {
                state.apply_picked_game_dir(&picked);
            }
            None
        }
        OnboardingAction::AddExtraDir => {
            if let Some(picked) =
                pick_folder_dialog(Some(window.hwnd), state.browse_extra_dir_title(), None)
            {
                state.try_add_extra_dir(&picked);
            }
            None
        }
        OnboardingAction::Start => {
            let dir = state.apply_to_settings(settings)?;
            let _ = save_settings(presets_root, settings);
            Some(Some(dir))
        }
    }
}

fn dispatch_onboarding_inputs(
    window: &NativeWindow,
    ui: &mut UiOverlay,
    state: &OnboardingState,
    outcome: &mut OnboardingOutcome,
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
                if down && !repeat && VIRTUAL_KEY(vk) == VK_RETURN && state.can_start() {
                    outcome.request(OnboardingAction::Start);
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
            InputEvent::CloseRequested => outcome.request(OnboardingAction::Exit),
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
