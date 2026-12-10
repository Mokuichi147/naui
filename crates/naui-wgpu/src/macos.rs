//! macOS: an `NSView` whose backing layer is a `CAMetalLayer`, and a wgpu surface
//! made from that layer (Metal).
//!
//! The view is layer-backed (`makeBackingLayer` returns the `CAMetalLayer`), so
//! AppKit keeps the layer's bounds on the view's. The layer's `contentsScale` is
//! set from the scale naui reports, and wgpu sets its `drawableSize` to the
//! physical size on each `configure`.

use std::ffi::c_void;

use naui::{HostSize, NativeHost};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSView;
use objc2_quartz_core::{CALayer, CAMetalLayer};

use crate::{Error, Gpu};

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NauiWgpuMetalView"]
    /// A view backed by a `CAMetalLayer`.
    struct MetalView;

    unsafe impl NSObjectProtocol for MetalView {}

    impl MetalView {
        #[unsafe(method_id(makeBackingLayer))]
        fn make_backing_layer(&self) -> Retained<CALayer> {
            let layer = CAMetalLayer::new();
            Retained::into_super(layer)
        }

        /// The layer's content comes from Metal, not from `drawRect:`.
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            true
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
        view.setWantsLayer(true);
        let layer = view
            .layer()
            .and_then(|layer| layer.downcast::<CAMetalLayer>().ok())
            .ok_or_else(|| {
                naui::Error::new(
                    "create the Metal view",
                    "the backing layer is not a CAMetalLayer",
                )
            })?;
        // ウィンドウの大きさを変える間は、新しい絵が届くまで古い絵を引き伸ばさず
        // 左上に置いたままにする (引き伸ばすと絵がゆがんで見える)。
        unsafe { layer.setContentsGravity(objc2_quartz_core::kCAGravityTopLeft) };
        layer.setContentsScale(host.scale_factor());
        let ns_view: &NSView = &view;
        host.backend().set_hosted_view(Some(ns_view));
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
}
