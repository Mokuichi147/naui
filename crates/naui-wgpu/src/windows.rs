//! Windows: a XAML `SwapChainPanel`, and a wgpu surface on it (DirectX 12).
//!
//! naui's projection of WinUI 3 (`naui-winui3`) has no `SwapChainPanel`, so the
//! panel is made here through its activation factory
//! (`ISwapChainPanelFactory::CreateInstance`) and passed to naui as a `UIElement`.
//! wgpu makes a composition swap chain and connects it with
//! `ISwapChainPanelNative::SetSwapChain`.
//!
//! A swap chain on a panel is shown one buffer pixel per DIP, so a buffer of the
//! physical size would be shown `scale` times too large. After each `configure`
//! the swap chain gets the inverse scale as its matrix transform
//! (`IDXGISwapChain2::SetMatrixTransform`), as Microsoft's samples do.
//!
//! The IIDs and the vtable slot are from the Windows App SDK's metadata
//! (`Microsoft.UI.Xaml.Controls.ISwapChainPanelFactory`) and from
//! `microsoft.ui.xaml.media.dxinterop.h` (`ISwapChainPanelNative`, the same IID
//! wgpu-hal uses).

use std::ffi::c_void;

use naui::{HostSize, NativeHost};
use naui_winui3::Microsoft::UI::Xaml::UIElement;
use windows::Win32::Graphics::Dxgi::{IDXGISwapChain2, DXGI_MATRIX_3X2_F};
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows_core::{IInspectable, IInspectable_Vtbl, IUnknown, Interface, GUID, HRESULT, HSTRING};

use crate::{Error, Gpu};

/// `Microsoft.UI.Xaml.Controls.ISwapChainPanelFactory`.
const IID_SWAP_CHAIN_PANEL_FACTORY: GUID = GUID::from_u128(0x38d00b69_5759_5f37_9e1c_3ae0d4288b26);
/// `ISwapChainPanelNative` of WinUI 3 (`microsoft.ui.xaml.media.dxinterop.h`).
const IID_SWAP_CHAIN_PANEL_NATIVE: GUID = GUID::from_u128(0x63aad0b8_7c24_40ff_85a8_640d944cc325);

/// The vtable of `ISwapChainPanelFactory`: `IInspectable`, then `CreateInstance`
/// (slot 6).
#[repr(C)]
struct SwapChainPanelFactoryVtbl {
    base: IInspectable_Vtbl,
    create_instance: unsafe extern "system" fn(
        this: *mut c_void,
        base_interface: *mut c_void,
        inner_interface: *mut *mut c_void,
        result: *mut *mut c_void,
    ) -> HRESULT,
}

/// Makes a `SwapChainPanel` (not aggregated).
fn create_panel() -> windows_core::Result<IInspectable> {
    let class = HSTRING::from("Microsoft.UI.Xaml.Controls.SwapChainPanel");
    let factory: IUnknown = unsafe { RoGetActivationFactory(&class) }?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: `query` writes an owned pointer for the IID on success.
    unsafe { factory.query(&IID_SWAP_CHAIN_PANEL_FACTORY, &mut raw) }.ok()?;
    // SAFETY: `raw` is an owned `ISwapChainPanelFactory`; wrapping it as `IUnknown`
    // releases it when dropped.
    let factory = unsafe { IUnknown::from_raw(raw) };
    let mut inner = std::ptr::null_mut();
    let mut panel = std::ptr::null_mut();
    // SAFETY: the vtable of an `ISwapChainPanelFactory` starts with
    // `IInspectable`'s and has `CreateInstance` next.
    unsafe {
        let vtbl = *(factory.as_raw() as *const *const SwapChainPanelFactoryVtbl);
        ((*vtbl).create_instance)(
            factory.as_raw(),
            std::ptr::null_mut(),
            &mut inner,
            &mut panel,
        )
        .ok()?;
        if !inner.is_null() {
            drop(IInspectable::from_raw(inner));
        }
        if panel.is_null() {
            return Err(windows_core::Error::from_hresult(HRESULT(
                0x80004003u32 as i32,
            )));
        }
        Ok(IInspectable::from_raw(panel))
    }
}

pub(crate) struct Target {
    panel: IInspectable,
}

impl Target {
    pub(crate) fn new(host: &NativeHost) -> naui::Result<Self> {
        let panel = create_panel()
            .map_err(|e| naui::Error::new("create the SwapChainPanel", e.to_string()))?;
        let element: UIElement = panel
            .cast()
            .map_err(|e| naui::Error::new("create the SwapChainPanel", e.to_string()))?;
        host.backend().set_hosted_element(Some(&element));
        Ok(Self { panel })
    }

    pub(crate) fn default_backends() -> wgpu::Backends {
        wgpu::Backends::DX12
    }

    pub(crate) async fn instance(descriptor: wgpu::InstanceDescriptor) -> wgpu::Instance {
        wgpu::Instance::new(descriptor)
    }

    pub(crate) fn create_surface(
        &self,
        instance: &wgpu::Instance,
    ) -> Result<Option<wgpu::Surface<'static>>, Error> {
        let mut native = std::ptr::null_mut();
        // SAFETY: `query` writes an owned pointer for the IID on success.
        unsafe { self.panel.query(&IID_SWAP_CHAIN_PANEL_NATIVE, &mut native) }
            .ok()
            .map_err(|_| Error::Unsupported("the panel has no ISwapChainPanelNative"))?;
        // SAFETY: wgpu-hal reads the pointer as an `ISwapChainPanelNative` (it does no
        // `QueryInterface`) and takes its own reference, so ours is released after.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::SwapChainPanel(native))
        };
        // SAFETY: `native` is the owned pointer `query` returned.
        drop(unsafe { IUnknown::from_raw(native) });
        Ok(Some(surface.map_err(Error::CreateSurface)?))
    }

    pub(crate) fn resize(&self, _size: HostSize) {}

    /// Shows the swap chain's physical pixels at the panel's size in DIPs.
    pub(crate) fn configured(&self, surface: &wgpu::Surface<'static>, size: HostSize) {
        if !(size.scale.is_finite() && size.scale > 0.0) {
            return;
        }
        // SAFETY: the swap chain is only read to set its transform; it is not
        // destroyed or kept.
        let Some(hal) = (unsafe { surface.as_hal::<wgpu::hal::api::Dx12>() }) else {
            return;
        };
        let Some(swap_chain) = hal.swap_chain() else {
            return;
        };
        let Ok(swap_chain) = swap_chain.cast::<IDXGISwapChain2>() else {
            return;
        };
        let inverse = (1.0 / size.scale) as f32;
        let matrix = DXGI_MATRIX_3X2_F {
            _11: inverse,
            _22: inverse,
            ..Default::default()
        };
        // SAFETY: a plain call on a live swap chain.
        if let Err(error) = unsafe { swap_chain.SetMatrixTransform(&matrix) } {
            eprintln!("naui-wgpu: failed to set the swap chain's scale: {error}");
        }
    }

    pub(crate) fn present(&self, _gpu: &Gpu, _texture: &wgpu::Texture, _size: HostSize) {}
}
