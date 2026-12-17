# naui-wgpu

A [wgpu](https://wgpu.rs) drawing surface for [naui](https://crates.io/crates/naui).
`GpuView` is a widget that wgpu draws into, placed among naui's native widgets
through `NativeHost` on macOS, iOS, Linux, Windows and the Web. naui itself has
no GPU dependency; this crate adds it.

```rust,no_run
use naui::{AsWidget, Settings, Sizing};
use naui_wgpu::{wgpu, GpuView};

fn main() -> naui::Result<()> {
    naui::run(Settings::new("gpu"), |ui| {
        let window = ui.window("GPU", 640.0, 400.0)?;
        let view = GpuView::new(ui)?;
        view.set_sizing(Sizing::fill());
        view.on_ready(|gpu, format| {
            // Make shaders and pipelines for `format` with `gpu.device` here.
            let _ = (gpu, format);
        });
        view.on_render(|frame| {
            let mut encoder = frame.device().create_command_encoder(&Default::default());
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLUE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            frame.queue().submit([encoder.finish()]);
        });
        window.set_child(&view);
        window.show();
        Ok(())
    })
}
```

- **A widget like the others.** `GpuView` implements naui's `AsWidget`, so it
  goes into a container as it is and takes `set_sizing`, `set_visible` and the
  other common methods. Like a `Canvas` it has no size of its own and takes the
  space its parent gives (`Sizing::fill()` by default).
- **The GPU is yours.** `on_ready` hands over the wgpu `Instance`, `Adapter`,
  `Device` and `Queue` (`Gpu`) and the format to draw in; `on_render` hands over
  each `Frame` (the texture, a view of it, the size). Everything in between is
  plain wgpu, re-exported as `naui_wgpu::wgpu`.
- **Sizes in physical pixels.** The texture drawn into always has the view's size
  times the display scale (`HostSize::physical_size`), and follows it when the
  view is resized or moves to a display with another scale. `on_resize` reports
  both.
- **Draws on demand.** A draw happens once the GPU is ready, after each change of
  size or scale, and after `request_redraw`. Several requests before the next turn
  of the event loop make one draw. To animate, request a redraw from a timer
  (`naui::Tasks::every`).
- **sRGB everywhere.** The view you draw into has an sRGB format on every
  platform (on the Web, where the canvas has none, an sRGB view of it), so the
  same colors come out everywhere.
- **Sharing a device.** `Options::gpu` makes a view draw with another view's
  device, so that the two can share buffers, textures and pipelines.

## How it is put on screen

| Platform | Native view | wgpu backend | How a frame is shown |
| --- | --- | --- | --- |
| macOS | An `NSView` backed by a `CAMetalLayer` | Metal | Presented on the layer |
| iOS | A `UIView` whose layer is a `CAMetalLayer` | Metal | Presented on the layer |
| Windows | A XAML `SwapChainPanel` | DirectX 12 | Presented on the panel's swap chain |
| Web | A `<canvas>` | WebGPU, or WebGL2 where the browser has no WebGPU | Presented on the canvas |
| Linux | A GTK widget that shows a `GdkTexture` | Vulkan, or OpenGL ES | Drawn offscreen, copied back and handed to GTK |

### Linux: offscreen frames instead of `GtkGLArea`

GTK 4 has no native child windows, so a wgpu surface cannot sit among GTK widgets.
The two ways left were a `GtkGLArea` with wgpu's GL backend, or drawing offscreen
and showing the frames in a widget as textures. naui-wgpu takes the second:

- **wgpu's GL backend cannot share GTK's GL context safely.** wgpu-hal's
  `gles::Adapter::new_external` requires the external context to be current
  whenever any wgpu object is used or dropped. GTK makes its own contexts current
  for its renderer, so every call into wgpu from the app (making a buffer, writing
  to the queue) would have to happen inside the area's `render` signal, and the
  `Device` could not outlive the area's realization. That cannot be offered as
  "the GPU is yours".
- **It would tie Linux to OpenGL ES.** Offscreen frames work with any backend:
  Vulkan by default (also Mesa's software Vulkan, lavapipe, used in CI), and
  OpenGL ES through EGL where there is no Vulkan.
- **It keeps one shape for every platform.** The app gets the same `Gpu` and
  `Frame` as on the other platforms, and the texture shown is checked pixel for
  pixel in the tests.

The cost is a copy of each frame from the GPU into memory
(`GdkMemoryTexture`), which waits for the GPU to finish the frame. For a full-HD
view that is 8 MB a frame, so drawing is slower on Linux than elsewhere. A
zero-copy path, exporting the frame as a DMA-BUF and showing it as a
`GdkDmabufTexture` (GTK 4.14), is left for later: wgpu 30 can import a DMA-BUF
(`texture_from_dmabuf_fd`) but not export one, so it needs Vulkan's external
memory set up by hand, and it cannot be checked on CI: Mesa's software Vulkan
there does not offer DMA-BUF import either (`VULKAN_EXTERNAL_MEMORY_DMA_BUF`).

## Limits

- **No input on the view yet.** Pointer, wheel and keyboard events over a
  `GpuView` are not reported (`NativeHost` passes none on). An interactive
  view, such as a 3D camera dragged with the pointer, has to wait for that.
- **Drawing stops while a macOS window is hidden.** wgpu asks Metal for nothing
  while the window is covered (`occlusionState`); the view tries again every
  100 ms and draws once the window shows.
- **Fractional scales on Linux.** GTK reports a whole-number scale (125% reads
  2), so the frame is drawn at that scale and GTK shrinks it to the screen.
- **One device per canvas with WebGL2.** A WebGL2 device belongs to one canvas,
  so `Options::gpu` cannot share it (it can with WebGPU).
- **Presentation mode on Linux.** `Options::present_mode` does not apply: GTK
  shows the frames at the display's pace.

## What has been checked

| Platform | Checked |
| --- | --- |
| macOS | The example on a Retina display (Metal). The tests (`tests/ui.rs`) on CI: sizes in physical pixels before and after a resize, drawing and presenting, merged redraw requests and a shared device |
| Web | The example in a Chromium-based browser (WebGPU). The tests there with WebGPU and with WebGL2 only. On CI the tests pass in headless Chrome, which has no WebGPU and draws with WebGL2, and in headless Firefox (its log does not tell whether it drew or found no adapter) |
| Linux | The tests on CI (Xvfb, Mesa's lavapipe for Vulkan and llvmpipe for OpenGL ES), including the pixels of the texture GTK shows |
| Windows | The tests on CI (DirectX 12 on WARP, at scale 1): the `SwapChainPanel` is made through its activation factory, the swap chain is connected, and frames are drawn and presented at the host's size. Not yet checked on a real machine: how it looks, and the scale transform at scales other than 1 (`IDXGISwapChain2::SetMatrixTransform`) |

```sh
cargo test -p naui-wgpu --test ui                                  # macOS, Linux, Windows
cargo test -p naui-wgpu --test ui --target wasm32-unknown-unknown  # the Web, in a browser
```

See [`examples/wgpu`](https://github.com/mokuichi147/naui/tree/main/examples/wgpu)
for a window with a 2D and a 3D view side by side.
