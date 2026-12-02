//! naui-wgpu の例。wgpu で描く 2D の図形と 3D の立方体を、naui の窓に並べる。
//!
//! 2 つの面は `GpuView` で、naui の格子の中で普通のウィジェットと同じように
//! 置かれ、窓の大きさに合わせて伸び縮みする。描く絵の大きさ (物理画素) は
//! 面の大きさと画面の倍率から決まるので、倍率の違う画面へ窓を移すと
//! 描き直される。見出しの下に、いまの大きさと倍率と、使っている GPU の
//! バックエンドを出す。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use naui::{
    Grid, GridCell, HostSize, Orientation, Padding, Result, Settings, TextStyle, Track, Ui,
};
use naui_wgpu::{wgpu, Frame, GpuView};

mod scene2d;
mod scene3d;

/// アニメーションの 1 コマの間隔。
const TICK: Duration = Duration::from_millis(16);

/// 1 つの面に描くもの。
trait Scene: 'static {
    /// GPU が使えるようになったときに、`format` の絵へ描く支度をする。
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self;
    /// `time` 秒の時点の絵を描く。
    fn render(&mut self, frame: &Frame<'_>, time: f32);
}

fn build(ui: &Ui) -> Result<()> {
    let window = ui.window("naui wgpu", 960.0, 600.0)?;

    let controls = ui.stack(Orientation::Horizontal)?;
    controls.set_spacing(12.0);
    let animate = ui.checkbox("Animate")?;
    animate.set_checked(true);
    controls.append(&animate);

    // 操作の行の下に、見出し・大きさ・面を 2 列で並べる。面の行が余りを受け取る。
    let grid = ui.grid()?;
    grid.set_spacing(16.0, 6.0);
    grid.set_padding(Padding::all(16.0));
    grid.set_column_track(0, Track::FILL);
    grid.set_column_track(1, Track::FILL);
    grid.set_row_track(3, Track::FILL);
    grid.attach(&controls, GridCell::new(0, 0).span(2, 1));

    // アニメーションの時刻 (秒)。Web に Instant が無いので、コマごとに足す。
    let time = Rc::new(Cell::new(0.0f32));
    let flat = add_view::<scene2d::Pinwheel>(ui, &grid, 0, "2D", &time)?;
    let solid = add_view::<scene3d::Cube>(ui, &grid, 1, "3D", &time)?;

    // 決まった間隔で時刻を進め、両方の面に描き直しを頼む。止めている間は
    // 頼まないので、面は大きさが変わったときだけ描き直す。
    ui.tasks().every(TICK, move || {
        if animate.is_checked() {
            time.set(time.get() + TICK.as_secs_f32());
            flat.request_redraw();
            solid.request_redraw();
        }
    });

    window.set_child(&grid);
    window.show();
    Ok(())
}

/// `column` 列に見出しと大きさの表示と面を置き、面に `S` を描かせる。
fn add_view<S: Scene>(
    ui: &Ui,
    grid: &Grid,
    column: usize,
    title: &str,
    time: &Rc<Cell<f32>>,
) -> Result<GpuView> {
    let heading = ui.label(title)?;
    heading.set_style(TextStyle::Subtitle);
    let status = ui.label("Opening the GPU…")?;
    status.set_style(TextStyle::Caption);
    let view = GpuView::new(ui)?;

    let scene: Rc<RefCell<Option<S>>> = Rc::default();
    // 使っているバックエンド (GPU が開くまでは空) と、最後に知らされた大きさ。
    // view 自身をクロージャに捕まえると、view とクロージャが互いを持ち合って
    // 解放されなくなるので、表示に要る値だけを分けて持つ。
    let backend: Rc<RefCell<String>> = Rc::default();
    let size = Rc::new(Cell::new(view.size()));
    view.on_ready({
        let scene = scene.clone();
        let backend = backend.clone();
        let status = status.clone();
        let size = size.clone();
        move |gpu, format| {
            *scene.borrow_mut() = Some(S::new(&gpu.device, format));
            *backend.borrow_mut() = format!("{:?}", gpu.adapter.get_info().backend);
            status.set_text(&describe(size.get(), &backend.borrow()));
        }
    });
    view.on_render({
        let time = time.clone();
        move |frame| {
            if let Some(scene) = scene.borrow_mut().as_mut() {
                scene.render(frame, time.get());
            }
        }
    });
    view.on_resize({
        let status = status.clone();
        move |host| {
            size.set(host);
            status.set_text(&describe(host, &backend.borrow()));
        }
    });
    view.on_error({
        let status = status.clone();
        move |error| status.set_text(&error.to_string())
    });

    grid.attach(&heading, GridCell::new(column, 1));
    grid.attach(&status, GridCell::new(column, 2));
    grid.attach(&view, GridCell::new(column, 3));
    Ok(view)
}

/// 「320 × 240, scale 2 → 640 × 480 px (Metal)」のような説明。
fn describe(size: HostSize, backend: &str) -> String {
    let (width, height) = size.physical_size();
    let mut text = format!(
        "{:.0} × {:.0}, scale {} → {width} × {height} px",
        size.width, size.height, size.scale
    );
    if !backend.is_empty() {
        text.push_str(&format!(" ({backend})"));
    }
    text
}

/// `frame` を `clear` で塗ってから `draw` で描く描画パスを 1 つ送る。
fn render_pass(
    frame: &Frame<'_>,
    clear: wgpu::Color,
    depth: Option<&wgpu::TextureView>,
    draw: impl FnOnce(&mut wgpu::RenderPass<'_>),
) {
    let mut encoder = frame
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: frame.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        draw(&mut pass);
    }
    frame.queue().submit([encoder.finish()]);
}

naui::entry!(Settings::new("naui wgpu"), build);
