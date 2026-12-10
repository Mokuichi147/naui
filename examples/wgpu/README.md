# wgpu

2D and 3D drawing with [wgpu](https://wgpu.rs) in a naui window, through
[naui-wgpu](../../crates/naui-wgpu).

```sh
cargo run -p wgpu-demo
```

The window has two `GpuView`s side by side in a grid, among ordinary naui widgets:

- **2D**: a pinwheel of colored triangles turning. The rotation and the
  correction for the view's aspect ratio come from a uniform, so it stays round
  whatever shape the view has.
- **3D**: a cube with a color on each face, turning, drawn with a perspective
  projection and a depth buffer that is made again whenever the view's size in
  physical pixels changes.

Under each heading is the view's size in logical pixels, the display scale and
the size in physical pixels the frame is drawn at, and the wgpu backend in use.
Resizing the window resizes both views; moving it to a display with another scale
(or zooming the page on the Web) changes the scale and the frame size. "Animate"
stops and starts the timer that asks both views to draw again; while it is off
they draw only when their size or scale changes.

To run it on the Web, build it with `web/build.sh` (it needs the same
`wasm-bindgen-cli` as the Gallery) and serve `web/` over HTTP. It uses WebGPU
where the browser has it and WebGL2 otherwise.

```sh
cd examples/wgpu/web
./build.sh
python3 -m http.server 8080
```
