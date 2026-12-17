//! iOS: a `UIView` whose layer is a `CAMetalLayer`, and a wgpu surface made from that
//! layer (Metal).
//!
//! The view's `layerClass` is `CAMetalLayer`, so UIKit keeps the layer's bounds on the
//! view's. The layer's `contentsScale` is set from the scale naui reports, and wgpu
//! sets its `drawableSize` to the physical size on each `configure`.

use std::ffi::c_void;

use naui::{HostSize, NativeHost};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, NSObjectProtocol};
use objc2::{define_class, msg_send, ClassType, MainThreadMarker, MainThreadOnly};
use objc2_foundation::NSObject;
use objc2_quartz_core::CAMetalLayer;
use objc2_ui_kit::{UIApplication, UIApplicationState, UIResponder, UIView};

use crate::{Error, Gpu};

define_class!(
    #[unsafe(super(UIView, UIResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiWgpuMetalView"]
    /// A view whose layer is a `CAMetalLayer`.
    struct MetalView;

    unsafe impl NSObjectProtocol for MetalView {}

    impl MetalView {
        #[unsafe(method(layerClass))]
        fn layer_class() -> &'static AnyClass {
            CAMetalLayer::class()
        }
    }
);

impl MetalView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

pub(crate) struct Target {
    /// Kept so that the layer's view lives as long as the surface.
    _view: Retained<MetalView>,
    layer: Retained<CAMetalLayer>,
}

impl Target {
    pub(crate) fn new(host: &NativeHost) -> naui::Result<Self> {
        let mtm = MainThreadMarker::new()
            .ok_or_else(|| naui::Error::new("create the Metal view", "not on the main thread"))?;
        let view = MetalView::new(mtm);
        view.setOpaque(true);
        let layer = view.layer().downcast::<CAMetalLayer>().map_err(|_| {
            naui::Error::new(
                "create the Metal view",
                "the view's layer is not a CAMetalLayer",
            )
        })?;
        // 大きさが変わる間 (回転など) は、新しい絵が届くまで古い絵を引き伸ばさず
        // 左上に置いたままにする (引き伸ばすと絵がゆがんで見える)。
        // SAFETY: QuartzCore が持つ定数の文字列を読むだけ。
        layer.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityTopLeft });
        layer.setContentsScale(host.scale_factor());
        host.backend().set_hosted_view(Some(&view));
        Ok(Self { _view: view, layer })
    }

    pub(crate) fn default_backends() -> wgpu::Backends {
        wgpu::Backends::METAL
    }

    pub(crate) async fn instance(descriptor: wgpu::InstanceDescriptor) -> wgpu::Instance {
        wgpu::Instance::new(descriptor)
    }

    pub(crate) fn create_surface(
        &self,
        instance: &wgpu::Instance,
    ) -> Result<Option<wgpu::Surface<'static>>, Error> {
        let layer: *const CAMetalLayer = &*self.layer;
        // SAFETY: the layer is a `CAMetalLayer` and `self.layer` keeps it alive as
        // long as the view (and the surface, which `Inner` drops first) lives.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
                layer as *mut c_void,
            ))
        }
        .map_err(Error::CreateSurface)?;
        Ok(Some(surface))
    }

    /// Keeps the layer's scale on the display's, so that a drawable of the
    /// physical size is shown at the view's size.
    pub(crate) fn resize(&self, size: HostSize) {
        if size.scale.is_finite() && size.scale > 0.0 && self.layer.contentsScale() != size.scale {
            self.layer.setContentsScale(size.scale);
        }
    }

    pub(crate) fn configured(&self, _surface: &wgpu::Surface<'static>, size: HostSize) {
        self.resize(size);
    }

    pub(crate) fn present(&self, _gpu: &Gpu, _texture: &wgpu::Texture, _size: HostSize) {}

    /// Whether the app may use the GPU now. iOS rejects the Metal work of an app in the
    /// background, so the view waits until it is back.
    pub(crate) fn may_draw(&self) -> bool {
        MainThreadMarker::new().is_none_or(|mtm| {
            UIApplication::sharedApplication(mtm).applicationState()
                != UIApplicationState::Background
        })
    }
}
