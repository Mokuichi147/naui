//! The Web: a `<canvas>`, and a wgpu surface on it (WebGPU, or WebGL2 where the
//! browser has no WebGPU).
//!
//! naui stretches the canvas over the host's frame with CSS; the canvas's own
//! `width` and `height` (its drawing buffer) are set here to the physical size, so
//! that it is drawn one buffer pixel per device pixel.

use naui::{HostSize, NativeHost};
use wasm_bindgen::JsCast;
use web_sys::HtmlCanvasElement;

use crate::{Error, Gpu};

pub(crate) struct Target {
    canvas: HtmlCanvasElement,
}

impl Target {
    pub(crate) fn new(host: &NativeHost) -> naui::Result<Self> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or_else(|| naui::Error::new("create the canvas", "no document"))?;
        let canvas: HtmlCanvasElement = document
            .create_element("canvas")
            .map_err(|_| naui::Error::new("create the canvas", "createElement failed"))?
            .unchecked_into();
        // インラインの要素のままだと、下に行の余白が付いて枠より高くなる。
        let _ = canvas.style().set_property("display", "block");
        // 描画用の大きさは最初の resize で物理画素に合わせる。
        canvas.set_width(1);
        canvas.set_height(1);
        host.backend().set_hosted_element(Some(canvas.as_ref()));
        Ok(Self { canvas })
    }

    pub(crate) fn default_backends() -> wgpu::Backends {
        wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL
    }

    /// WebGPU when the browser has an adapter for it, WebGL2 otherwise.
    pub(crate) async fn instance(descriptor: wgpu::InstanceDescriptor) -> wgpu::Instance {
        wgpu::util::new_instance_with_webgpu_detection(descriptor).await
    }

    pub(crate) fn create_surface(
        &self,
        instance: &wgpu::Instance,
    ) -> Result<Option<wgpu::Surface<'static>>, Error> {
        instance
            .create_surface(wgpu::SurfaceTarget::Canvas(self.canvas.clone()))
            .map(Some)
            .map_err(Error::CreateSurface)
    }

    /// Sizes the canvas's drawing buffer to the physical size.
    pub(crate) fn resize(&self, size: HostSize) {
        let (width, height) = size.physical_size();
        if width == 0 || height == 0 {
            return;
        }
        if self.canvas.width() != width {
            self.canvas.set_width(width);
        }
        if self.canvas.height() != height {
            self.canvas.set_height(height);
        }
    }

    pub(crate) fn configured(&self, _surface: &wgpu::Surface<'static>, size: HostSize) {
        self.resize(size);
    }

    pub(crate) fn present(&self, _gpu: &Gpu, _texture: &wgpu::Texture, _size: HostSize) {}

    /// The canvas (for tests).
    #[allow(dead_code)]
    pub(crate) fn canvas(&self) -> &HtmlCanvasElement {
        &self.canvas
    }
}
