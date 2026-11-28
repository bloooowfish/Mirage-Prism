use super::*;
use windows::Win32::Graphics::Dxgi::DXGI_MWA_NO_ALT_ENTER;

pub(super) struct GpuDeviceAndTargets {
    pub(super) device: ID3D11Device,
    pub(super) ctx: ID3D11DeviceContext,
    pub(super) swap_chain: Option<IDXGISwapChain>,
    pub(super) targets: FrameTargets,
    pub(super) bank1: Bank1Targets,
    pub(super) bank1_active: bool,
    pub(super) frame_query: ID3D11Query,
}

fn log_device_created(device: &ID3D11Device, hwnd: Option<HWND>, width: u32, height: u32) {
    crate::logging::mark_stage("device_ready");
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
    let dpi = hwnd
        .map(|hwnd| {
            // SAFETY: The interactive window loop owns the HWND during device creation.
            unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }
        })
        .filter(|&dpi| dpi != 0);
    // SAFETY: The initialized device supplies its negotiated feature level by value.
    let feature_level = unsafe { device.GetFeatureLevel() }.0;
    tracing::info!(target: "mirage_prism::renderer::d3d11",
        stage = "device_ready", adapter = name.as_deref(), feature_level,
        vendor_id = desc.as_ref().map(|d| d.VendorId), device_id = desc.as_ref().map(|d| d.DeviceId),
        vram_mib = desc.as_ref().map(|d| d.DedicatedVideoMemory / (1024 * 1024)),
        width, height, dpi, "D3D11 device created");
}

impl GpuDeviceAndTargets {
    pub(super) fn new(hwnd: Option<HWND>, width: u32, height: u32) -> Result<Self> {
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
            crate::logging::ClassifiedError::new("missing_d3d_device", "D3D11 device was null")
        })?;
        let ctx = ctx.ok_or_else(|| {
            crate::logging::ClassifiedError::new(
                "missing_d3d_context",
                "D3D11 immediate context was null",
            )
        })?;
        log_device_created(&device, hwnd, width, height);

        let swap_chain = if let Some(hwnd) = hwnd {
            let dxgi_dev: IDXGIDevice = device.cast()?;
            // SAFETY: The retained DXGI device supplies a referenced adapter through its COM interface.
            let adapter: IDXGIAdapter = unsafe { dxgi_dev.GetAdapter()? };
            // SAFETY: The live adapter returns an AddRef-owned factory for its parent.
            let factory: IDXGIFactory = unsafe { adapter.GetParent()? };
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
                    .CreateSwapChain(&device, &sc_desc, &mut sc)
                    .ok()
                    .context("CreateSwapChain failed")?;
                // Disabling DXGI's exclusive Alt+Enter lets NativeWindow toggle per-monitor borderless fullscreen cleanly.
                let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            }
            Some(sc.ok_or_else(|| {
                crate::logging::ClassifiedError::new("missing_swapchain", "SwapChain returned null")
            })?)
        } else {
            None
        };

        let targets = create_frame_targets(&device, swap_chain.as_ref(), width, height)?;

        let bank1 = create_bank1_targets(&device, width, height)?;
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
            targets,
            bank1,
            bank1_active: false,
            frame_query: frame_query.context("CreateQuery returned no event")?,
        })
    }
    pub(super) fn resize_targets(&mut self, width: u32, height: u32) -> Result<()> {
        // SAFETY: Both operations use the retained immediate context; null targets release its OM bindings.
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.Flush();
        }
        if let Some(sc) = &self.swap_chain {
            let dummy = create_frame_targets(&self.device, None, 64, 64)?;
            self.targets = dummy;
            // SAFETY: The context was unbound and the swap-chain views were dropped before replacing the buffers.
            unsafe {
                sc.ResizeBuffers(
                    0,
                    width,
                    height,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
        }
        self.targets = create_frame_targets(&self.device, self.swap_chain.as_ref(), width, height)?;
        self.bank1 = create_bank1_targets(&self.device, width, height)?;
        Ok(())
    }
    pub(super) fn present(&self, vsync: bool) -> Result<()> {
        if let Some(sc) = &self.swap_chain {
            // SAFETY: The swap chain and its HWND remain live throughout presentation.
            unsafe {
                let hr = sc.Present(if vsync { 1 } else { 0 }, Default::default());
                if hr.is_err() {
                    return Err(crate::logging::ClassifiedError::new(
                        "swapchain_present_failed",
                        format!("IDXGISwapChain::Present failed: {hr:?}"),
                    )
                    .with_hresult(hr)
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
