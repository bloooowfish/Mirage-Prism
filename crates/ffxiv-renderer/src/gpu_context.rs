use super::*;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_IGNORE;
use windows::Win32::Graphics::Dxgi::{
    DXGI_FEATURE_PRESENT_ALLOW_TEARING, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
    DXGI_PRESENT_ALLOW_TEARING, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, IDXGIFactory2, IDXGIFactory5, IDXGISwapChain2,
};
use windows::Win32::System::Threading::WaitForSingleObjectEx;

struct WaitableLatencyHandle(usize);

impl WaitableLatencyHandle {
    fn from_raw(handle: HANDLE) -> Option<Self> {
        (!handle.is_invalid() && !handle.0.is_null()).then_some(Self(handle.0 as usize))
    }

    fn wait(&self, timeout_ms: u32) {
        // SAFETY: `self.0` stores a live frame-latency waitable handle owned by this struct until Drop.
        unsafe {
            let _ = WaitForSingleObjectEx(HANDLE(self.0 as *mut _), timeout_ms, false);
        }
    }
}

impl Drop for WaitableLatencyHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: `self.0` was returned by `GetFrameLatencyWaitableObject` and is closed once here.
            unsafe {
                let _ = CloseHandle(HANDLE(self.0 as *mut _));
            }
            self.0 = 0;
        }
    }
}

pub(crate) struct GpuDeviceAndTargets {
    pub(crate) device: ID3D11Device,
    pub(super) ctx: ID3D11DeviceContext,
    pub(super) swap_chain: Option<IDXGISwapChain>,
    is_flip_model: bool,
    allow_tearing: bool,
    latency_waitable: Option<WaitableLatencyHandle>,
    pub(super) targets: FrameTargets,
    /// Created on the first water frame (`ensure_bank1`) and dropped on resize.
    pub(super) bank1: Option<Bank1Targets>,
    pub(super) bank1_active: bool,
    pub(super) frame_query: ID3D11Query,
}

fn check_allow_tearing(factory: &IDXGIFactory) -> bool {
    let Ok(factory5) = factory.cast::<IDXGIFactory5>() else {
        return false;
    };
    let mut allow_tearing: u32 = 0;
    // SAFETY: `allow_tearing` is a writable 4-byte stack buffer matching `DXGI_FEATURE_PRESENT_ALLOW_TEARING`.
    unsafe {
        factory5
            .CheckFeatureSupport(
                DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                (&raw mut allow_tearing).cast(),
                size_of::<u32>() as u32,
            )
            .is_ok()
            && allow_tearing != 0
    }
}

struct SwapChainSetup {
    swap_chain: IDXGISwapChain,
    is_flip_model: bool,
    allow_tearing: bool,
    latency_waitable: Option<WaitableLatencyHandle>,
}

fn try_create_flip_swap_chain(
    device: &ID3D11Device,
    factory: &IDXGIFactory,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> Option<SwapChainSetup> {
    let factory2 = factory.cast::<IDXGIFactory2>().ok()?;
    let allow_tearing = check_allow_tearing(factory);
    let mut flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32;
    if allow_tearing {
        flags |= DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32;
    }
    let desc1 = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: flags,
    };
    // SAFETY: `device`, `hwnd`, and `desc1` are valid on the calling window thread.
    let sc1 = unsafe { factory2.CreateSwapChainForHwnd(device, hwnd, &desc1, None, None) }.ok()?;
    let swap_chain: IDXGISwapChain = sc1.cast().ok()?;
    // SAFETY: `hwnd` is owned by the application loop and the factory is live.
    unsafe {
        let _ = factory2.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
    }
    let latency_waitable = swap_chain.cast::<IDXGISwapChain2>().ok().and_then(|sc2| {
        // SAFETY: `sc2` is a live FLIP_DISCARD swap chain created with FRAME_LATENCY_WAITABLE_OBJECT.
        unsafe {
            sc2.SetMaximumFrameLatency(1).ok()?;
            WaitableLatencyHandle::from_raw(sc2.GetFrameLatencyWaitableObject())
        }
    });
    Some(SwapChainSetup {
        swap_chain,
        is_flip_model: true,
        allow_tearing,
        latency_waitable,
    })
}

fn create_swap_chain_for_hwnd(
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> Result<SwapChainSetup> {
    let dxgi_dev: IDXGIDevice = device.cast()?;
    // SAFETY: The retained DXGI device supplies a referenced adapter through its COM interface.
    let adapter: IDXGIAdapter = unsafe { dxgi_dev.GetAdapter()? };
    // SAFETY: The live adapter returns an AddRef-owned factory for its parent.
    let factory: IDXGIFactory = unsafe { adapter.GetParent()? };
    if let Some(setup) = try_create_flip_swap_chain(device, &factory, hwnd, width, height) {
        return Ok(setup);
    }
    let sc_desc = DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: width,
            Height: height,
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
    // SAFETY: The HWND is owned by the window loop and the descriptor and output slot live through this call.
    unsafe {
        factory
            .CreateSwapChain(device, &sc_desc, &mut sc)
            .ok()
            .context("CreateSwapChain failed")?;
        // Disabling DXGI's exclusive Alt+Enter lets NativeWindow toggle per-monitor borderless fullscreen cleanly.
        let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
    }
    let swap_chain = sc.ok_or_else(|| {
        crate::diag::CoreError::new("missing_swapchain", "SwapChain returned null")
    })?;
    Ok(SwapChainSetup {
        swap_chain,
        is_flip_model: false,
        allow_tearing: false,
        latency_waitable: None,
    })
}

fn log_device_created(
    device: &ID3D11Device,
    window_dpi: Option<u32>,
    width: u32,
    height: u32,
    diag: &dyn crate::diag::CoreDiagSink,
) {
    diag.mark_stage("device_ready");
    if !tracing::enabled!(target: "mirage_prism::renderer::d3d11", tracing::Level::INFO) {
        return;
    }
    // SAFETY: The device is live; DXGI returns owned COM references and a copied descriptor.
    let desc = unsafe {
        device
            .cast::<IDXGIDevice>()
            .and_then(|dxgi| dxgi.GetAdapter())
            .and_then(|adapter| adapter.GetDesc())
            .ok()
    };
    let name = desc.as_ref().map(|desc| {
        let end = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        String::from_utf16_lossy(&desc.Description[..end])
    });
    let dpi = window_dpi.filter(|&dpi| dpi != 0);
    // SAFETY: The initialized device supplies its negotiated feature level by value.
    let feature_level = unsafe { device.GetFeatureLevel() }.0;
    tracing::info!(target: "mirage_prism::renderer::d3d11",
        stage = "device_ready", adapter = name.as_deref(), feature_level,
        vendor_id = desc.as_ref().map(|d| d.VendorId), device_id = desc.as_ref().map(|d| d.DeviceId),
        vram_mib = desc.as_ref().map(|d| d.DedicatedVideoMemory / (1024 * 1024)),
        width, height, dpi, "D3D11 device created");
}

/// A D3D11 device and immediate context created before the renderer, typically on a background
/// thread while game assets and the scene load. Hand it to the renderer via
/// [`crate::RendererConfig::prepared_device`].
pub struct PreparedD3dDevice {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
}

impl PreparedD3dDevice {
    /// Creates a hardware feature-level 11.0 device (the slow driver-initialization step of
    /// renderer startup). Safe to call from any thread.
    pub fn create() -> Result<Self> {
        let (device, ctx) = create_d3d11_device()?;
        Ok(Self { device, ctx })
    }
}

fn create_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut ctx = None;
    let levels = [D3D_FEATURE_LEVEL_11_0];
    // SAFETY: The feature-level slice and writable COM out parameters remain live until device creation returns.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut ctx),
        )
        .context("D3D11CreateDevice failed")?;
    }
    let device = device.ok_or_else(|| {
        crate::diag::CoreError::new("missing_d3d_device", "D3D11 device was null")
    })?;
    let ctx = ctx.ok_or_else(|| {
        crate::diag::CoreError::new("missing_d3d_context", "D3D11 immediate context was null")
    })?;
    Ok((device, ctx))
}

impl GpuDeviceAndTargets {
    /// Creates the device (or adopts `config.prepared_device`), swap chain and frame targets.
    pub(crate) fn from_config(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        config: &crate::RendererConfig<'_>,
        diag: &dyn crate::diag::CoreDiagSink,
    ) -> Result<Self> {
        Self::new(
            hwnd,
            width,
            height,
            config.window_dpi,
            diag,
            config.prepared_device,
        )
    }

    pub(crate) fn new(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        window_dpi: Option<u32>,
        diag: &dyn crate::diag::CoreDiagSink,
        prepared: Option<&PreparedD3dDevice>,
    ) -> Result<Self> {
        let (device, ctx) = match prepared {
            Some(prepared) => (prepared.device.clone(), prepared.ctx.clone()),
            None => create_d3d11_device()?,
        };
        log_device_created(&device, window_dpi, width, height, diag);

        let (swap_chain, is_flip_model, allow_tearing, latency_waitable) = if let Some(hwnd) = hwnd
        {
            let setup = create_swap_chain_for_hwnd(&device, hwnd, width, height)?;
            (
                Some(setup.swap_chain),
                setup.is_flip_model,
                setup.allow_tearing,
                setup.latency_waitable,
            )
        } else {
            (None, false, false, None)
        };

        let targets = create_frame_targets(&device, swap_chain.as_ref(), width, height)?;

        let mut frame_query = None;
        // SAFETY: The EVENT descriptor is initialized and the query output points to live local storage.
        unsafe {
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut frame_query),
            )?;
        }

        Ok(Self {
            device,
            ctx,
            swap_chain,
            is_flip_model,
            allow_tearing,
            latency_waitable,
            targets,
            bank1: None,
            bank1_active: false,
            frame_query: frame_query.context("CreateQuery returned no event")?,
        })
    }

    fn swap_chain_flags(&self) -> DXGI_SWAP_CHAIN_FLAG {
        if !self.is_flip_model {
            return DXGI_SWAP_CHAIN_FLAG(0);
        }
        let mut raw = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0;
        if self.allow_tearing {
            raw |= DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0;
        }
        DXGI_SWAP_CHAIN_FLAG(raw)
    }

    pub(super) fn wait_for_frame_latency(&self) {
        if let Some(waitable) = &self.latency_waitable {
            waitable.wait(1000);
        }
    }

    pub(super) fn resize_targets(&mut self, width: u32, height: u32) -> Result<()> {
        // SAFETY: Both operations use the retained immediate context; null targets release its OM bindings.
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.Flush();
        }
        let flags = self.swap_chain_flags();
        if let Some(sc) = &self.swap_chain {
            let dummy = create_frame_targets(&self.device, None, 64, 64)?;
            self.targets = dummy;
            // SAFETY: The context was unbound and the swap-chain views were dropped before replacing the buffers.
            unsafe {
                sc.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, flags)?;
            }
        }
        self.targets = create_frame_targets(&self.device, self.swap_chain.as_ref(), width, height)?;
        self.bank1 = None;
        self.bank1_active = false;
        Ok(())
    }

    /// Returns the water (Bank 1) targets, creating them at the current size on first use.
    pub(super) fn ensure_bank1(&mut self) -> Result<&Bank1Targets> {
        let bank1 = match self.bank1.take() {
            Some(bank1) => bank1,
            None => create_bank1_targets(&self.device, self.targets.width, self.targets.height)?,
        };
        Ok(self.bank1.insert(bank1))
    }

    /// Bank 1 targets when this frame's water pass has written them.
    pub(super) fn active_bank1(&self) -> Option<&Bank1Targets> {
        self.bank1.as_ref().filter(|_| self.bank1_active)
    }
    pub(super) fn present(&self, vsync: bool) -> Result<()> {
        if let Some(sc) = &self.swap_chain {
            let sync_interval = u32::from(vsync);
            let flags = if !vsync && self.is_flip_model && self.allow_tearing {
                DXGI_PRESENT_ALLOW_TEARING
            } else {
                DXGI_PRESENT(0)
            };
            // SAFETY: The swap chain and its HWND remain live throughout presentation.
            unsafe {
                let hr = sc.Present(sync_interval, flags);
                if hr.is_err() {
                    return Err(crate::diag::CoreError::new(
                        "swapchain_present_failed",
                        format!("IDXGISwapChain::Present failed: {hr:?}"),
                    )
                    .with_hresult(hr.0)
                    .into());
                }
            }
        }
        Ok(())
    }
    pub(super) fn finish_gpu(&self) -> Result<()> {
        gpu_wait::wait_for_frame(&self.device, &self.ctx, &self.frame_query)
    }

    pub(super) fn bind_full_viewport(&self) -> D3D11_VIEWPORT {
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.targets.width as f32,
            Height: self.targets.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // SAFETY: The positive dimensions come from the live frame targets and the viewport slice lasts through the bind.
        unsafe {
            self.ctx.RSSetViewports(Some(&[vp]));
        }
        vp
    }
}
