//! `GpuView` on each platform's real window: the GPU is opened, the texture drawn
//! into follows the physical size of the host before and after a resize, requests
//! are merged into one draw, and two views can share a device. On Linux the frame
//! GTK shows is read back and its pixels checked.
//!
//! Where there is no GPU adapter (a CI runner without a software renderer, a
//! headless browser without WebGPU or WebGL2), the cases print SKIP and pass.
//!
//! On macOS wgpu draws nothing into a window that is not visible
//! (`occlusionState`), for example one covered by another app's window. The sizes
//! are still checked there (the surface is configured before it is asked for a
//! texture), and the parts that need a drawn frame print SKIP.
//!
//! ```sh
//! cargo test -p naui-wgpu --test ui                                  # macOS, Linux, Windows
//! cargo test -p naui-wgpu --test ui --target aarch64-apple-ios-sim   # iOS, in the simulator
//! cargo test -p naui-wgpu --test ui --target wasm32-unknown-unknown  # the Web, in a browser
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use naui::{testing, AsWidget, Result, Sizing, Ui, Window};
use naui_wgpu::{wgpu, GpuView, Options};

naui::test_cases!(
    draws_at_the_physical_size,
    requests_make_one_draw,
    two_views_share_a_device,
    the_shown_frame_has_the_drawn_color,
    draws_with_opengl
);

/// Waits until the view's GPU is ready. `false` (after printing SKIP) when it
/// reported an error instead, such as no adapter.
async fn ready(ui: &Ui, view: &GpuView, case: &str) -> Result<bool> {
    let failed: Rc<RefCell<Option<String>>> = Rc::default();
    view.on_error({
        let failed = failed.clone();
        move |error| *failed.borrow_mut() = Some(error.to_string())
    });
    testing::wait_until(ui, || view.gpu().is_some() || failed.borrow().is_some()).await?;
    if let Some(error) = failed.borrow().as_ref() {
        println!("SKIP {case}: {error}");
        return Ok(false);
    }
    Ok(true)
}

/// Shows `window`, and on macOS starts delivering AppKit's events (see
/// [`macos::deliver_events`]).
fn show(ui: &Ui, window: &Window) {
    let _ = ui;
    window.show();
    #[cfg(target_os = "macos")]
    macos::deliver_events(ui);
}

/// Waits until `view` has drawn a frame. `false` (after printing SKIP) on macOS
/// when the window is not visible, where wgpu does not draw.
async fn drawn(ui: &Ui, view: &GpuView, title: &str, case: &str) -> Result<bool> {
    let waited = testing::wait_until(ui, || view.frame_count() > 0).await;
    #[cfg(target_os = "macos")]
    if waited.is_err() && !macos::is_visible(title) {
        println!("SKIP {case} (drawing): the window is not visible");
        return Ok(false);
    }
    let _ = (title, case);
    waited.map(|()| true)
}

/// Waits until the texture drawn into has the host's size in physical pixels,
/// and checks the same on the platform's side where it can be read: the
/// `CAMetalLayer`'s `drawableSize` and `contentsScale` on macOS and iOS, the canvas's
/// drawing buffer on the Web.
async fn sized_to_the_host(ui: &Ui, view: &GpuView) -> Result<()> {
    let waited = testing::wait_until(ui, || {
        let expected = view.size().physical_size();
        expected.0 > 0 && view.surface_size() == expected
    })
    .await;
    waited.map_err(|e| {
        naui::Error::new(
            "check the surface size",
            format!(
                "{e}: the surface is {:?}, the host {:?}",
                view.surface_size(),
                view.size()
            ),
        )
    })?;
    let size = view.size();
    #[cfg(target_os = "macos")]
    {
        let (drawable, scale) = macos::layer_size(view).expect("a CAMetalLayer");
        assert_eq!(drawable, size.physical_size(), "{size:?}");
        assert_eq!(scale, size.scale, "{size:?}");
    }
    #[cfg(target_os = "ios")]
    {
        use objc2_quartz_core::CAMetalLayer;
        let hosted = view.host().backend().hosted_view().expect("a view");
        let layer = hosted.layer().downcast::<CAMetalLayer>();
        let layer = layer.expect("a CAMetalLayer");
        let drawable = layer.drawableSize();
        assert_eq!(
            (
                drawable.width.round() as u32,
                drawable.height.round() as u32
            ),
            size.physical_size(),
            "{size:?}"
        );
        assert_eq!(layer.contentsScale(), size.scale, "{size:?}");
    }
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        let canvas: web_sys::HtmlCanvasElement = view
            .host()
            .backend()
            .hosted_element()
            .expect("a canvas")
            .unchecked_into();
        assert_eq!(
            (canvas.width(), canvas.height()),
            size.physical_size(),
            "{size:?}"
        );
    }
    let _ = size;
    Ok(())
}

/// Clears to `color` on each draw.
fn clear_to(view: &GpuView, color: wgpu::Color) {
    view.on_render(move |frame| {
        let mut encoder = frame
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: frame.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        frame.queue().submit([encoder.finish()]);
    });
}

/// The texture drawn into has the host's size in physical pixels, before and after
/// the window is resized, and `on_ready` comes once, before the first draw, with
/// the format of the views drawn into.
async fn draws_at_the_physical_size(ui: Ui) -> Result<()> {
    const TITLE: &str = "gpu view";
    let window = ui.window(TITLE, 400.0, 300.0)?;
    let view = GpuView::new(&ui)?;
    window.set_child(&view);
    show(&ui, &window);
    let events: Rc<RefCell<Vec<String>>> = Rc::default();
    view.on_ready({
        let events = events.clone();
        move |_gpu, format| {
            assert!(format.is_srgb(), "{format:?}");
            events.borrow_mut().push("ready".into());
        }
    });
    view.on_render({
        let events = events.clone();
        move |frame| {
            let size = frame.size();
            assert_eq!(frame.physical_size(), size.physical_size(), "{size:?}");
            assert_eq!(frame.format(), frame.texture().format().add_srgb_suffix());
            events.borrow_mut().push("render".into());
        }
    });
    if !ready(&ui, &view, "draws_at_the_physical_size").await? {
        window.close();
        return Ok(());
    }
    // どの GPU で走ったかを残す (Linux では DMA-BUF を取り込めるかも)。
    let gpu = view.gpu().unwrap();
    let info = gpu.adapter.get_info();
    println!(
        "adapter: {} ({:?}, {:?}), VULKAN_EXTERNAL_MEMORY_DMA_BUF: {}",
        info.name,
        info.backend,
        info.device_type,
        gpu.adapter
            .features()
            .contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF)
    );
    sized_to_the_host(&ui, &view).await?;
    if drawn(&ui, &view, TITLE, "draws_at_the_physical_size").await? {
        assert_eq!(events.borrow().first().map(String::as_str), Some("ready"));
    }

    // 広げる向きに変える。libadwaita の窓は幅 360 より狭くならない (Wayland)。
    testing::resize(&ui, &window, 480.0, 360.0).await?;
    testing::wait_until(&ui, || view.size().width >= 479.0).await?;
    sized_to_the_host(&ui, &view).await?;
    assert_eq!(
        events.borrow().iter().filter(|e| *e == "ready").count(),
        1,
        "on_ready is called once"
    );
    window.close();
    Ok(())
}

/// Several `request_redraw` calls before the next turn of the event loop make one
/// draw.
async fn requests_make_one_draw(ui: Ui) -> Result<()> {
    const TITLE: &str = "gpu redraw";
    let window = ui.window(TITLE, 300.0, 200.0)?;
    let view = GpuView::new(&ui)?;
    view.set_sizing(Sizing::fixed(200.0, 120.0));
    window.set_child(&view);
    show(&ui, &window);
    clear_to(&view, wgpu::Color::GREEN);
    if !ready(&ui, &view, "requests_make_one_draw").await? {
        window.close();
        return Ok(());
    }
    if !drawn(&ui, &view, TITLE, "requests_make_one_draw").await? {
        window.close();
        return Ok(());
    }
    testing::settle(&ui).await;
    let before = view.frame_count();
    view.request_redraw();
    view.request_redraw();
    view.request_redraw();
    testing::wait_until(&ui, || view.frame_count() > before).await?;
    testing::settle(&ui).await;
    assert_eq!(view.frame_count(), before + 1);
    window.close();
    Ok(())
}

/// A view made with another view's `Gpu` opens no device of its own.
async fn two_views_share_a_device(ui: Ui) -> Result<()> {
    let window = ui.window("gpu shared", 400.0, 200.0)?;
    // 2 つの面が余りを半分ずつ受け取る格子。
    let grid = ui.grid()?;
    grid.set_column_track(0, naui::Track::FILL);
    grid.set_column_track(1, naui::Track::FILL);
    grid.set_row_track(0, naui::Track::FILL);
    let first = GpuView::new(&ui)?;
    grid.attach(&first, naui::GridCell::new(0, 0));
    window.set_child(&grid);
    show(&ui, &window);
    if !ready(&ui, &first, "two_views_share_a_device").await? {
        window.close();
        return Ok(());
    }
    let gpu = first.gpu().unwrap();
    // WebGL2 の装置は 1 つの canvas のものなので、ほかの canvas とは共有できない
    // (README の「Limits」)。WebGPU の無いブラウザ (CI の Chrome) がこれになる。
    if cfg!(target_arch = "wasm32") && gpu.adapter.get_info().backend == wgpu::Backend::Gl {
        println!("SKIP two_views_share_a_device: a WebGL2 device belongs to one canvas");
        window.close();
        return Ok(());
    }
    let second = GpuView::with_options(&ui, Options::new().gpu(gpu.clone()))?;
    grid.attach(&second, naui::GridCell::new(1, 0));
    assert!(ready(&ui, &second, "two_views_share_a_device").await?);
    assert!(
        second.gpu().unwrap().device == gpu.device,
        "the device is shared"
    );
    sized_to_the_host(&ui, &second).await?;
    window.close();
    Ok(())
}

/// The frame shown has the color drawn, encoded as sRGB: a clear to linear 0.5
/// reads about 188. Only checked where the shown frame can be read: Linux, where
/// it is a GTK texture.
async fn the_shown_frame_has_the_drawn_color(ui: Ui) -> Result<()> {
    const TITLE: &str = "gpu color";
    let window = ui.window(TITLE, 300.0, 200.0)?;
    let view = GpuView::new(&ui)?;
    view.set_sizing(Sizing::fixed(120.0, 80.0));
    window.set_child(&view);
    show(&ui, &window);
    clear_to(
        &view,
        wgpu::Color {
            r: 1.0,
            g: 0.5,
            b: 0.0,
            a: 1.0,
        },
    );
    if !ready(&ui, &view, "the_shown_frame_has_the_drawn_color").await? {
        window.close();
        return Ok(());
    }
    if !drawn(&ui, &view, TITLE, "the_shown_frame_has_the_drawn_color").await? {
        window.close();
        return Ok(());
    }
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    {
        let (width, height, pixel) = linux::shown_frame(&view).expect("a frame is shown");
        assert_eq!((width, height), view.size().physical_size());
        assert_eq!(pixel[0], 255, "{pixel:?}");
        assert!((186..=190).contains(&pixel[1]), "{pixel:?}");
        assert_eq!(pixel[2], 0, "{pixel:?}");
        assert_eq!(pixel[3], 255, "{pixel:?}");
    }
    window.close();
    Ok(())
}

/// With only the GL backend (WebGL2 on the Web, OpenGL ES through EGL on Linux)
/// the view draws at the host's size too. Where GL cannot show the view's surface
/// (macOS, Windows), there is no adapter and it is a SKIP.
async fn draws_with_opengl(ui: Ui) -> Result<()> {
    const TITLE: &str = "gpu gl";
    let window = ui.window(TITLE, 300.0, 200.0)?;
    let view = GpuView::with_options(&ui, Options::new().backends(wgpu::Backends::GL))?;
    window.set_child(&view);
    show(&ui, &window);
    clear_to(&view, wgpu::Color::BLUE);
    if !ready(&ui, &view, "draws_with_opengl").await? {
        window.close();
        return Ok(());
    }
    let backend = view.gpu().unwrap().adapter.get_info().backend;
    assert_eq!(backend, wgpu::Backend::Gl);
    sized_to_the_host(&ui, &view).await?;
    drawn(&ui, &view, TITLE, "draws_with_opengl").await?;
    window.close();
    Ok(())
}

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod linux {
    use gtk::prelude::*;
    use gtk::{gdk, gsk};
    use naui_wgpu::GpuView;

    /// The size and the first pixel (RGBA) of the texture the view's GTK widget
    /// shows, taken from the widget's snapshot.
    pub(super) fn shown_frame(view: &GpuView) -> Option<(u32, u32, [u8; 4])> {
        let widget = view.host().backend().hosted_widget()?;
        let parent = widget.parent()?;
        let snapshot = gtk::Snapshot::new();
        parent.snapshot_child(&widget, &snapshot);
        let node = snapshot.to_node()?;
        let texture = find_texture(&node)?;
        let (width, height) = (texture.width() as u32, texture.height() as u32);
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, _stride) = downloader.download_bytes();
        let pixel = [bytes[0], bytes[1], bytes[2], bytes[3]];
        Some((width, height, pixel))
    }

    fn find_texture(node: &gsk::RenderNode) -> Option<gdk::Texture> {
        if let Some(node) = node.downcast_ref::<gsk::TextureNode>() {
            return Some(node.texture());
        }
        if let Some(node) = node.downcast_ref::<gsk::ContainerNode>() {
            return (0..node.n_children()).find_map(|i| find_texture(&node.child(i)));
        }
        if let Some(node) = node.downcast_ref::<gsk::TransformNode>() {
            return find_texture(&node.child());
        }
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::Cell;

    use naui_wgpu::GpuView;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEventMask, NSWindowOcclusionState};
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSString};
    use objc2_quartz_core::CAMetalLayer;

    /// The `drawableSize` (rounded) and `contentsScale` of the view's
    /// `CAMetalLayer`.
    pub(super) fn layer_size(view: &GpuView) -> Option<((u32, u32), f64)> {
        let ns_view = view.host().backend().hosted_view()?;
        let layer = ns_view.layer()?.downcast::<CAMetalLayer>().ok()?;
        let size = layer.drawableSize();
        Some((
            (size.width.round() as u32, size.height.round() as u32),
            layer.contentsScale(),
        ))
    }

    thread_local! {
        static DELIVERING: Cell<bool> = const { Cell::new(false) };
    }

    /// Delivers AppKit's events while the cases run. `naui::testing` turns only the
    /// run loop, which does not take events from the window server, so a window
    /// does not learn that it has become visible (`occlusionState`), and wgpu skips
    /// drawing into a window that is not.
    pub(super) fn deliver_events(ui: &naui::Ui) {
        if DELIVERING.with(|delivering| delivering.replace(true)) {
            return;
        }
        let mtm = MainThreadMarker::new().expect("the main thread");
        let app = NSApplication::sharedApplication(mtm);
        app.finishLaunching();
        ui.tasks()
            .every(std::time::Duration::from_millis(10), move || {
                while let Some(event) = unsafe {
                    app.nextEventMatchingMask_untilDate_inMode_dequeue(
                        NSEventMask::Any,
                        Some(&NSDate::distantPast()),
                        NSDefaultRunLoopMode,
                        true,
                    )
                } {
                    app.sendEvent(&event);
                }
            });
    }

    /// Whether the window titled `title` is visible on screen (not covered).
    pub(super) fn is_visible(title: &str) -> bool {
        let mtm = MainThreadMarker::new().expect("the main thread");
        let title = NSString::from_str(title);
        NSApplication::sharedApplication(mtm)
            .windows()
            .iter()
            .filter(|window| window.title() == title)
            .any(|window| {
                window
                    .occlusionState()
                    .contains(NSWindowOcclusionState::Visible)
            })
    }
}
