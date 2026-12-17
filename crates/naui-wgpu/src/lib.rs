//! A [wgpu] drawing surface for naui.
//!
//! [`GpuView`] is a widget that wgpu draws into. It sits among ordinary naui
//! widgets (it goes into containers through [`AsWidget`]), and naui lays it out,
//! sizes it and reports its size and the display scale. Everything about the GPU
//! (shaders, pipelines, what is drawn) is the app's, through the [`wgpu`] crate
//! this crate re-exports.
//!
//! ```no_run
//! use naui::{AsWidget, Sizing, Ui};
//! use naui_wgpu::{wgpu, GpuView};
//!
//! fn build(ui: &Ui) -> naui::Result<GpuView> {
//!     let view = GpuView::new(ui)?;
//!     view.set_sizing(Sizing::fill());
//!     view.on_ready(|gpu, format| {
//!         // Make pipelines for `format` with `gpu.device` here.
//!         let _ = (gpu, format);
//!     });
//!     view.on_render(|frame| {
//!         let mut encoder = frame.device().create_command_encoder(&Default::default());
//!         {
//!             let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
//!                 label: None,
//!                 color_attachments: &[Some(wgpu::RenderPassColorAttachment {
//!                     view: frame.view(),
//!                     depth_slice: None,
//!                     resolve_target: None,
//!                     ops: wgpu::Operations {
//!                         load: wgpu::LoadOp::Clear(wgpu::Color::BLUE),
//!                         store: wgpu::StoreOp::Store,
//!                     },
//!                 })],
//!                 ..Default::default()
//!             });
//!         }
//!         frame.queue().submit([encoder.finish()]);
//!     });
//!     Ok(view)
//! }
//! ```
//!
//! # How it is put on screen
//!
//! naui itself has no GPU dependency. This crate makes a native view of its own and
//! places it with [`naui::NativeHost`]:
//!
//! | Platform | View | wgpu backend |
//! | --- | --- | --- |
//! | macOS | An `NSView` backed by a `CAMetalLayer` | Metal |
//! | iOS | A `UIView` whose layer is a `CAMetalLayer` | Metal |
//! | Windows | A XAML `SwapChainPanel` | DirectX 12 |
//! | Web | A `<canvas>` | WebGPU, or WebGL2 where the browser has no WebGPU |
//! | Linux | A GTK widget showing frames rendered offscreen, as `GdkTexture`s | Vulkan, or OpenGL |
//!
//! GTK 4 has no native child windows, so on Linux the frames are drawn into a
//! texture off screen and handed to GTK, which composites them with the rest of the
//! window. Each frame is copied back from the GPU, so drawing is slower there than
//! on the other platforms. See the README for why this way was chosen over
//! `GtkGLArea`.
//!
//! # When it draws
//!
//! The view draws (calls [`on_render`](GpuView::on_render)) once the GPU is ready,
//! after each change of size or display scale, and after
//! [`request_redraw`](GpuView::request_redraw). Several requests before the next
//! turn of the event loop make one draw. For animation, request a redraw from a
//! timer ([`naui::Tasks::every`]) or at the end of each draw.
//!
//! Drawing happens on the UI thread, on a later turn of the event loop than the
//! request, so the closures can touch other widgets.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use naui::{AsWidget, HostSize, NativeHost, Sizing, Tasks, Ui, Widget};

pub use wgpu;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

#[cfg(target_os = "ios")]
#[path = "ios.rs"]
mod platform;

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
#[path = "gtk.rs"]
mod platform;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod platform;

/// The GPU a view draws with: the wgpu instance, adapter, device and queue.
///
/// Cloning it is cheap (the wgpu handles are reference counted). Pass it to
/// [`Options::gpu`] to make another view draw with the same device, so that the two
/// can share buffers, textures and pipelines.
#[derive(Clone, Debug)]
pub struct Gpu {
    /// The wgpu instance the surfaces are made from.
    pub instance: wgpu::Instance,
    /// The adapter (the physical GPU) the device was opened on.
    pub adapter: wgpu::Adapter,
    /// The device to create resources with.
    pub device: wgpu::Device,
    /// The queue to submit work to.
    pub queue: wgpu::Queue,
}

/// How a [`GpuView`] picks and opens its GPU.
#[derive(Clone, Debug)]
pub struct Options {
    backends: Option<wgpu::Backends>,
    power_preference: wgpu::PowerPreference,
    features: wgpu::Features,
    limits: Option<wgpu::Limits>,
    present_mode: wgpu::PresentMode,
    gpu: Option<Gpu>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            backends: None,
            power_preference: wgpu::PowerPreference::default(),
            features: wgpu::Features::empty(),
            limits: None,
            present_mode: wgpu::PresentMode::AutoVsync,
            gpu: None,
        }
    }
}

impl Options {
    /// The default options: the platform's usual backend, the default power
    /// preference, no extra features, the adapter's default limits for the
    /// platform, and presenting in step with the display (`AutoVsync`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Limits the backends to try. Without it the view uses the backends that can
    /// show its surface: Metal on macOS and iOS, DirectX 12 on Windows, WebGPU or WebGL2 on
    /// the Web, and Vulkan or OpenGL on Linux. A backend that cannot show the
    /// surface finds no adapter.
    pub fn backends(mut self, backends: wgpu::Backends) -> Self {
        self.backends = Some(backends);
        self
    }

    /// Which GPU to prefer where there are several.
    pub fn power_preference(mut self, preference: wgpu::PowerPreference) -> Self {
        self.power_preference = preference;
        self
    }

    /// Features the device must have. Opening the device fails without them.
    pub fn features(mut self, features: wgpu::Features) -> Self {
        self.features = features;
        self
    }

    /// Limits the device must meet. Without it, wgpu's defaults for the backend
    /// (`Limits::downlevel_webgl2_defaults` on WebGL2), lowered to what the adapter
    /// supports where they are higher.
    pub fn limits(mut self, limits: wgpu::Limits) -> Self {
        self.limits = Some(limits);
        self
    }

    /// How frames are presented. `AutoVsync` by default. Ignored on Linux, where
    /// frames are handed to GTK, which shows them at the display's pace.
    pub fn present_mode(mut self, mode: wgpu::PresentMode) -> Self {
        self.present_mode = mode;
        self
    }

    /// Draws with the device of another view instead of opening a new one. The
    /// device must be able to show this view's surface; it is when both views are
    /// on the same platform with the default backends. On the Web with WebGL2 a
    /// device belongs to one canvas, so it cannot be shared.
    pub fn gpu(mut self, gpu: Gpu) -> Self {
        self.gpu = Some(gpu);
        self
    }
}

/// Why a view could not get a GPU or draw.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The surface could not be made from the native view.
    CreateSurface(wgpu::CreateSurfaceError),
    /// No adapter can show the surface (no GPU, or none for the chosen backends).
    NoAdapter(wgpu::RequestAdapterError),
    /// The device could not be opened (missing features or limits).
    RequestDevice(wgpu::RequestDeviceError),
    /// The surface cannot be used with the adapter or the device.
    Unsupported(&'static str),
    /// The surface was lost and could not be made again.
    SurfaceLost,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateSurface(e) => write!(f, "failed to create the surface: {e}"),
            Self::NoAdapter(e) => write!(f, "no GPU adapter can show the surface: {e}"),
            Self::RequestDevice(e) => write!(f, "failed to open the GPU device: {e}"),
            Self::Unsupported(what) => write!(f, "the surface is not supported: {what}"),
            Self::SurfaceLost => f.write_str("the surface was lost"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CreateSurface(e) => Some(e),
            Self::NoAdapter(e) => Some(e),
            Self::RequestDevice(e) => Some(e),
            Self::Unsupported(_) | Self::SurfaceLost => None,
        }
    }
}

/// One draw: the texture to draw into, and the GPU and size it was made for.
///
/// Encode commands that write to [`view`](Self::view) and submit them to
/// [`queue`](Self::queue) before the closure returns; the texture is shown right
/// after.
pub struct Frame<'a> {
    gpu: &'a Gpu,
    texture: &'a wgpu::Texture,
    view: &'a wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: HostSize,
}

impl Frame<'_> {
    /// The GPU the view draws with.
    pub fn gpu(&self) -> &Gpu {
        self.gpu
    }

    /// The device, the same as `gpu().device`.
    pub fn device(&self) -> &wgpu::Device {
        &self.gpu.device
    }

    /// The queue, the same as `gpu().queue`.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.gpu.queue
    }

    /// The texture shown when the draw ends. Its size is
    /// [`physical_size`](Self::physical_size).
    pub fn texture(&self) -> &wgpu::Texture {
        self.texture
    }

    /// A view of [`texture`](Self::texture) in [`format`](Self::format), to use as
    /// a render pass's color attachment.
    pub fn view(&self) -> &wgpu::TextureView {
        self.view
    }

    /// The format of [`view`](Self::view): the same as the view passed to
    /// [`GpuView::on_ready`], always an sRGB format.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// The size in logical pixels and the display scale.
    pub fn size(&self) -> HostSize {
        self.size
    }

    /// The size in physical pixels (width, height), the texture's size.
    pub fn physical_size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }
}

/// How long to wait before trying again when the surface gives no texture (the
/// window is hidden, or the surface is busy).
const RETRY: Duration = Duration::from_millis(100);

type ReadyCallback = dyn FnMut(&Gpu, wgpu::TextureFormat);
type RenderCallback = dyn FnMut(&Frame<'_>);
type ErrorCallback = dyn FnMut(&Error);
type ResizeCallback = dyn FnMut(HostSize);

/// Where the frames go.
enum Output {
    /// A wgpu surface on the native view (macOS, iOS, Windows, the Web).
    Surface {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
        /// Whether `config` has been applied with a size of some area.
        configured: bool,
        /// The display scale when it was applied (Windows shows the swap chain
        /// scaled by its inverse).
        scale: f64,
    },
    /// A texture handed to the platform after each draw (Linux).
    Offscreen {
        format: wgpu::TextureFormat,
        texture: Option<wgpu::Texture>,
    },
}

struct Ready {
    gpu: Gpu,
    output: Output,
    /// The format of the views handed to `on_render`.
    view_format: wgpu::TextureFormat,
}

enum State {
    /// The GPU is being opened.
    Starting,
    Ready(Box<Ready>),
    Failed,
}

struct Inner {
    host: NativeHost,
    tasks: Tasks,
    target: platform::Target,
    state: RefCell<State>,
    ready: RefCell<Option<Box<ReadyCallback>>>,
    render: RefCell<Option<Box<RenderCallback>>>,
    error: RefCell<Option<Box<ErrorCallback>>>,
    resize: RefCell<Option<Box<ResizeCallback>>>,
    /// An error that came before `on_error` was set.
    pending_error: RefCell<Option<Error>>,
    /// Whether a draw is scheduled for the next turn of the event loop.
    scheduled: Cell<bool>,
    /// Whether `on_ready` still has to be called for the current GPU.
    ready_pending: Cell<bool>,
    frames: Cell<u64>,
}

/// A widget that wgpu draws into.
///
/// Make it with [`GpuView::new`], put it into a container like any widget, and give
/// it a size with [`set_sizing`](AsWidget::set_sizing) (it has no size of its
/// own, like a [`naui::Canvas`]). The GPU is opened in the background; once it is
/// ready, [`on_ready`](Self::on_ready) is called with it and the view draws for the
/// first time ([`on_render`](Self::on_render)).
///
/// Cloning it makes another handle to the same view. The view draws as long as a
/// handle is kept: when the last one is dropped it stops drawing and lets go of
/// the GPU, and the native view stays in its container with the last frame. The
/// view holds its closures, so a closure that captures a handle to its own view
/// keeps the view alive for good.
#[derive(Clone)]
pub struct GpuView(Rc<Inner>);

impl AsWidget for GpuView {
    /// The [`NativeHost`] the native view is placed in.
    fn as_widget(&self) -> &dyn Widget {
        &self.0.host
    }
}

impl GpuView {
    /// Makes a view with the default [`Options`]. The GPU is opened in the
    /// background, so this returns before it is ready.
    ///
    /// Fails only when the native view cannot be made; a missing GPU is reported to
    /// [`on_error`](Self::on_error).
    pub fn new(ui: &Ui) -> naui::Result<Self> {
        Self::with_options(ui, Options::default())
    }

    /// Makes a view that opens its GPU with `options`.
    pub fn with_options(ui: &Ui, options: Options) -> naui::Result<Self> {
        let host = ui.native_host()?;
        // 自分の大きさを持たないので、置いた先の余りを受け取る (Canvas と同じ)。
        host.set_sizing(Sizing::fill());
        let target = platform::Target::new(&host)?;
        let inner = Rc::new(Inner {
            host,
            tasks: ui.tasks(),
            target,
            state: RefCell::new(State::Starting),
            ready: RefCell::new(None),
            render: RefCell::new(None),
            error: RefCell::new(None),
            resize: RefCell::new(None),
            pending_error: RefCell::new(None),
            scheduled: Cell::new(false),
            ready_pending: Cell::new(false),
            frames: Cell::new(0),
        });
        inner.host.on_resize({
            let weak = Rc::downgrade(&inner);
            move |size| {
                if let Some(inner) = weak.upgrade() {
                    inner.resized(size);
                }
            }
        });
        inner.host.on_attach({
            let weak = Rc::downgrade(&inner);
            move |attached| {
                if let Some(inner) = weak.upgrade() {
                    if attached {
                        inner.schedule();
                    }
                }
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.tasks.spawn(async move {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let result = start(&inner, options).await;
            match result {
                Ok(ready) => {
                    *inner.state.borrow_mut() = State::Ready(Box::new(ready));
                    inner.ready_pending.set(true);
                    inner.schedule();
                }
                Err(error) => {
                    *inner.state.borrow_mut() = State::Failed;
                    inner.report(error);
                }
            }
        });
        Ok(Self(inner))
    }

    /// The [`NativeHost`] the native view is placed in.
    ///
    /// The view uses the host's `on_resize` and `on_attach`, so do not set them
    /// (that would stop the view from following its size); use
    /// [`GpuView::on_resize`] instead.
    pub fn host(&self) -> &NativeHost {
        &self.0.host
    }

    /// Called with the size and scale whenever either changes, as
    /// [`NativeHost::on_resize`] reports them, before the view draws at the new
    /// size. Setting it again replaces the previous closure.
    pub fn on_resize(&self, f: impl FnMut(HostSize) + 'static) {
        *self.0.resize.borrow_mut() = Some(Box::new(f));
    }

    /// Called once the GPU is ready, with it and the format of the views
    /// [`on_render`](Self::on_render) draws into (an sRGB format). Make the
    /// pipelines here. It is called before the first draw.
    ///
    /// Setting it again replaces the previous closure. Set after the GPU is ready,
    /// it is called before the next draw.
    pub fn on_ready(&self, f: impl FnMut(&Gpu, wgpu::TextureFormat) + 'static) {
        *self.0.ready.borrow_mut() = Some(Box::new(f));
        if matches!(*self.0.state.borrow(), State::Ready(_)) {
            self.0.ready_pending.set(true);
            self.0.schedule();
        }
    }

    /// Called for each draw with the [`Frame`] to draw into. Setting it again
    /// replaces the previous closure.
    pub fn on_render(&self, f: impl FnMut(&Frame<'_>) + 'static) {
        *self.0.render.borrow_mut() = Some(Box::new(f));
        self.0.schedule();
    }

    /// Called when the GPU cannot be opened or the surface is lost for good. An
    /// error before the closure was set is passed to it when it is set. Without it,
    /// errors are written to standard error.
    pub fn on_error(&self, f: impl FnMut(&Error) + 'static) {
        let pending = self.0.pending_error.borrow_mut().take();
        let mut f: Box<ErrorCallback> = Box::new(f);
        if let Some(error) = pending {
            f(&error);
        }
        *self.0.error.borrow_mut() = Some(f);
    }

    /// Asks for a draw on a later turn of the event loop. Several requests before
    /// it make one draw. Nothing is drawn while the GPU is not ready, the view has
    /// no area, or it is not in a window.
    pub fn request_redraw(&self) {
        self.0.schedule();
    }

    /// The GPU, once it is ready.
    pub fn gpu(&self) -> Option<Gpu> {
        match &*self.0.state.borrow() {
            State::Ready(ready) => Some(ready.gpu.clone()),
            _ => None,
        }
    }

    /// The format of the views drawn into, once the GPU is ready.
    pub fn format(&self) -> Option<wgpu::TextureFormat> {
        match &*self.0.state.borrow() {
            State::Ready(ready) => Some(ready.view_format),
            _ => None,
        }
    }

    /// The size in logical pixels and the display scale, as the host last reported.
    pub fn size(&self) -> HostSize {
        let (width, height) = self.0.host.size();
        HostSize::new(width, height, self.0.host.scale_factor())
    }

    /// How many frames have been drawn and shown.
    pub fn frame_count(&self) -> u64 {
        self.0.frames.get()
    }

    /// The size in physical pixels of the texture the view draws into now, (0, 0)
    /// before the first draw. It follows [`HostSize::physical_size`] of the host.
    pub fn surface_size(&self) -> (u32, u32) {
        let state = self.0.state.borrow();
        let State::Ready(ready) = &*state else {
            return (0, 0);
        };
        match &ready.output {
            Output::Surface {
                config,
                configured: true,
                ..
            } => (config.width, config.height),
            Output::Offscreen {
                texture: Some(texture),
                ..
            } => (texture.width(), texture.height()),
            _ => (0, 0),
        }
    }
}

/// Opens the GPU for the view: the instance, the surface on its native view, an
/// adapter that can show it and a device.
async fn start(inner: &Rc<Inner>, options: Options) -> Result<Ready, Error> {
    let backends = options
        .backends
        .unwrap_or_else(platform::Target::default_backends);
    let instance = match &options.gpu {
        Some(gpu) => gpu.instance.clone(),
        None => {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
            descriptor.backends = backends;
            platform::Target::instance(descriptor).await
        }
    };
    let surface = inner.target.create_surface(&instance)?;
    let gpu = match options.gpu {
        Some(gpu) => gpu,
        None => {
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: options.power_preference,
                    force_fallback_adapter: false,
                    compatible_surface: surface.as_ref(),
                    ..Default::default()
                })
                .await
                .map_err(Error::NoAdapter)?;
            let limits = options.limits.clone().unwrap_or_else(|| {
                let defaults = if adapter.get_info().backend == wgpu::Backend::Gl {
                    wgpu::Limits::downlevel_webgl2_defaults()
                } else {
                    wgpu::Limits::default()
                };
                let supported = adapter.limits();
                let mut limits = defaults.using_resolution(supported.clone());
                // iOS シミュレータの Metal は既定の 16 に 1 つ足りない。
                limits.max_inter_stage_shader_variables = limits
                    .max_inter_stage_shader_variables
                    .min(supported.max_inter_stage_shader_variables);
                limits
            });
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("naui-wgpu"),
                    required_features: options.features,
                    required_limits: limits,
                    ..Default::default()
                })
                .await
                .map_err(Error::RequestDevice)?;
            Gpu {
                instance,
                adapter,
                device,
                queue,
            }
        }
    };
    let (output, view_format) = match surface {
        Some(surface) => {
            let caps = surface.get_capabilities(&gpu.adapter);
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|format| format.is_srgb())
                .or_else(|| caps.formats.first().copied())
                .ok_or(Error::Unsupported("the adapter cannot show the surface"))?;
            // 描く側の view はいつも sRGB にそろえる。面が sRGB を持たない
            // (WebGPU の canvas) ときは、view の形式として sRGB を足す。
            let view_format = format.add_srgb_suffix();
            let view_formats = if view_format == format {
                Vec::new()
            } else {
                vec![view_format]
            };
            let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
                wgpu::CompositeAlphaMode::Opaque
            } else {
                caps.alpha_modes
                    .first()
                    .copied()
                    .unwrap_or(wgpu::CompositeAlphaMode::Auto)
            };
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                width: 0,
                height: 0,
                present_mode: options.present_mode,
                desired_maximum_frame_latency: 2,
                alpha_mode,
                view_formats,
                color_space: wgpu::SurfaceColorSpace::Auto,
            };
            (
                Output::Surface {
                    surface,
                    config,
                    configured: false,
                    scale: 0.0,
                },
                view_format,
            )
        }
        None => {
            let format = wgpu::TextureFormat::Rgba8UnormSrgb;
            (
                Output::Offscreen {
                    format,
                    texture: None,
                },
                format,
            )
        }
    };
    Ok(Ready {
        gpu,
        output,
        view_format,
    })
}

impl Inner {
    fn resized(self: &Rc<Self>, size: HostSize) {
        self.target.resize(size);
        let callback = self.resize.borrow_mut().take();
        if let Some(mut f) = callback {
            f(size);
            let mut slot = self.resize.borrow_mut();
            if slot.is_none() {
                *slot = Some(f);
            }
        }
        self.schedule();
    }

    /// Schedules one draw on a later turn of the event loop, unless one already is.
    fn schedule(self: &Rc<Self>) {
        self.schedule_after(Duration::ZERO);
    }

    /// Schedules one draw after `delay`, unless one already is.
    fn schedule_after(self: &Rc<Self>, delay: Duration) {
        if self.scheduled.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.tasks.after(delay, move || {
            if let Some(inner) = weak.upgrade() {
                inner.scheduled.set(false);
                inner.draw();
            }
        });
    }

    fn report(&self, error: Error) {
        let callback = self.error.borrow_mut().take();
        match callback {
            Some(mut f) => {
                f(&error);
                let mut slot = self.error.borrow_mut();
                if slot.is_none() {
                    *slot = Some(f);
                }
            }
            None => {
                eprintln!("naui-wgpu: {error}");
                *self.pending_error.borrow_mut() = Some(error);
            }
        }
    }

    fn call_ready(&self) {
        if !self.ready_pending.get() {
            return;
        }
        let (gpu, format) = match &*self.state.borrow() {
            State::Ready(ready) => (ready.gpu.clone(), ready.view_format),
            _ => return,
        };
        let Some(mut f) = self.ready.borrow_mut().take() else {
            return;
        };
        self.ready_pending.set(false);
        f(&gpu, format);
        let mut slot = self.ready.borrow_mut();
        if slot.is_none() {
            *slot = Some(f);
        }
    }

    /// Draws one frame and shows it.
    fn draw(self: &Rc<Self>) {
        if !matches!(*self.state.borrow(), State::Ready(_)) {
            return;
        }
        self.call_ready();
        if !self.host.is_attached() {
            return;
        }
        #[cfg(target_os = "ios")]
        if !self.target.may_draw() {
            // 裏へ回っている間は描けない。戻ったときに描けるよう、少し待って試し直す。
            self.schedule_after(RETRY);
            return;
        }
        let (width, height) = self.host.size();
        let size = HostSize::new(width, height, self.host.scale_factor());
        let (pixels_wide, pixels_high) = size.physical_size();
        if pixels_wide == 0 || pixels_high == 0 {
            return;
        }
        let acquired = {
            let mut state = self.state.borrow_mut();
            let State::Ready(ready) = &mut *state else {
                return;
            };
            self.acquire(ready, (pixels_wide, pixels_high), size)
        };
        let (gpu, view_format, target) = match acquired {
            Ok(Some(acquired)) => acquired,
            Ok(None) => {
                // 窓が隠れている (macOS は隠れた窓に描かせない) か面が忙しい。見えるように
                // なったときに描けるよう、少し待って試し直す。
                self.schedule_after(RETRY);
                return;
            }
            Err(error) => {
                *self.state.borrow_mut() = State::Failed;
                self.report(error);
                return;
            }
        };
        let texture = match &target {
            Acquired::Surface(surface_texture) => surface_texture.texture.clone(),
            Acquired::Offscreen(texture) => texture.clone(),
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(view_format),
            ..Default::default()
        });
        let render = self.render.borrow_mut().take();
        if let Some(mut f) = render {
            let frame = Frame {
                gpu: &gpu,
                texture: &texture,
                view: &view,
                format: view_format,
                size,
            };
            f(&frame);
            let mut slot = self.render.borrow_mut();
            if slot.is_none() {
                *slot = Some(f);
            }
        } else {
            clear(&gpu, &view);
        }
        match target {
            Acquired::Surface(surface_texture) => gpu.queue.present(surface_texture),
            Acquired::Offscreen(texture) => self.target.present(&gpu, &texture, size),
        }
        self.frames.set(self.frames.get() + 1);
    }

    /// Makes the output ready for a draw of `pixels` and takes the texture to draw
    /// into. `None` when this frame is skipped (the surface is busy or hidden).
    fn acquire(
        &self,
        ready: &mut Ready,
        pixels: (u32, u32),
        size: HostSize,
    ) -> Result<Option<(Gpu, wgpu::TextureFormat, Acquired)>, Error> {
        let gpu = ready.gpu.clone();
        let view_format = ready.view_format;
        match &mut ready.output {
            Output::Surface {
                surface,
                config,
                configured,
                scale,
            } => {
                if !*configured || (config.width, config.height) != pixels {
                    config.width = pixels.0;
                    config.height = pixels.1;
                    surface.configure(&gpu.device, config);
                    *configured = true;
                    *scale = size.scale;
                    self.target.configured(surface, size);
                } else if *scale != size.scale {
                    // 物理画素の大きさが同じまま倍率だけ変わったとき。
                    *scale = size.scale;
                    self.target.configured(surface, size);
                }
                let mut reconfigured = false;
                loop {
                    match surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(texture)
                        | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                            return Ok(Some((gpu, view_format, Acquired::Surface(texture))));
                        }
                        wgpu::CurrentSurfaceTexture::Timeout
                        | wgpu::CurrentSurfaceTexture::Occluded => return Ok(None),
                        wgpu::CurrentSurfaceTexture::Outdated
                        | wgpu::CurrentSurfaceTexture::Lost
                            if !reconfigured =>
                        {
                            reconfigured = true;
                            surface.configure(&gpu.device, config);
                            self.target.configured(surface, size);
                        }
                        // 設定し直してもまだ古いときは、大きさが動いている途中のことが
                        // ある。このコマは飛ばして、少し後に試し直す。
                        wgpu::CurrentSurfaceTexture::Outdated => return Ok(None),
                        _ => return Err(Error::SurfaceLost),
                    }
                }
            }
            Output::Offscreen { format, texture } => {
                let current = texture
                    .as_ref()
                    .filter(|texture| (texture.width(), texture.height()) == pixels);
                let texture = match current {
                    Some(texture) => texture.clone(),
                    None => {
                        let made = gpu.device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("naui-wgpu frame"),
                            size: wgpu::Extent3d {
                                width: pixels.0,
                                height: pixels.1,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: *format,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::COPY_SRC
                                | wgpu::TextureUsages::TEXTURE_BINDING,
                            view_formats: &[],
                        });
                        *texture = Some(made.clone());
                        made
                    }
                };
                Ok(Some((gpu, view_format, Acquired::Offscreen(texture))))
            }
        }
    }
}

enum Acquired {
    Surface(wgpu::SurfaceTexture),
    Offscreen(wgpu::Texture),
}

/// Clears `view` to transparent black, for a draw with no `on_render`.
fn clear(gpu: &Gpu, view: &wgpu::TextureView) {
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("naui-wgpu clear"),
        });
    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("naui-wgpu clear"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    }));
    gpu.queue.submit([encoder.finish()]);
}
