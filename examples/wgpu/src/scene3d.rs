//! 3D: 面ごとに色の違う立方体が回る。透視投影の行列は面の縦横比から毎回作り、
//! 深度バッファは面の物理画素の大きさが変わるたびに作り直す。

use naui_wgpu::{wgpu, Frame};

use crate::{render_pass, Scene};

const SHADER: &str = r#"
@group(0) @binding(0) var<uniform> transform: mat4x4<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec3<f32>) -> Out {
    var out: Out;
    out.position = transform * vec4<f32>(position, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
"#;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;

/// 列優先の 4×4 行列 (WGSL の `mat4x4<f32>` と同じ並び)。
type Matrix = [[f32; 4]; 4];

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [[0.0; 4]; 4];
    for (column, out_column) in out.iter_mut().enumerate() {
        for (row, value) in out_column.iter_mut().enumerate() {
            *value = (0..4).map(|k| a[k][row] * b[column][k]).sum();
        }
    }
    out
}

/// 縦の画角 `fov` (ラジアン) の透視投影。wgpu のクリップ空間 (z は 0..1) に合わせる。
fn perspective(fov: f32, aspect: f32, near: f32, far: f32) -> Matrix {
    let f = 1.0 / (fov / 2.0).tan();
    let range = far / (near - far);
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, range, -1.0],
        [0.0, 0.0, range * near, 0.0],
    ]
}

fn rotation_y(angle: f32) -> Matrix {
    let (s, c) = angle.sin_cos();
    [
        [c, 0.0, -s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn rotation_x(angle: f32) -> Matrix {
    let (s, c) = angle.sin_cos();
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, s, 0.0],
        [0.0, -s, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn translation(x: f32, y: f32, z: f32) -> Matrix {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, z, 1.0],
    ]
}

/// 立方体の 6 面 × 2 枚の三角形。頂点は x, y, z, r, g, b。
fn cube_vertices() -> Vec<f32> {
    // 各面: 法線の向きの軸、その符号、面の色。
    let faces: [(usize, f32, [f32; 3]); 6] = [
        (0, 1.0, [0.90, 0.25, 0.20]),
        (0, -1.0, [0.20, 0.70, 0.30]),
        (1, 1.0, [0.25, 0.45, 0.95]),
        (1, -1.0, [0.95, 0.80, 0.20]),
        (2, 1.0, [0.70, 0.30, 0.85]),
        (2, -1.0, [0.20, 0.80, 0.85]),
    ];
    let mut vertices = Vec::with_capacity(36 * 6);
    for (axis, sign, color) in faces {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let corner = |a: f32, b: f32| {
            let mut p = [0.0f32; 3];
            p[axis] = sign * 0.5;
            p[u] = a * 0.5;
            p[v] = b * 0.5;
            p
        };
        // 外から見て反時計回りになるよう、符号で向きをそろえる。
        let quad = if sign > 0.0 {
            [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        } else {
            [(-1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)]
        };
        for index in [0, 1, 2, 0, 2, 3] {
            let (a, b) = quad[index];
            vertices.extend_from_slice(&corner(a, b));
            vertices.extend_from_slice(&color);
        }
    }
    vertices
}

fn bytes(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub(crate) struct Cube {
    pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// 深度バッファと、その物理画素の大きさ。
    depth: Option<(wgpu::TextureView, (u32, u32))>,
}

impl Scene for Cube {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cube"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let vertices = cube_vertices();
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cube vertices"),
            size: (vertices.len() * 4) as u64,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: true,
        });
        vertex_buffer
            .slice(..)
            .get_mapped_range_mut()
            .expect("the buffer is mapped at creation")
            .copy_from_slice(&bytes(&vertices));
        vertex_buffer.unmap();
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cube transform"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cube"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 6 * 4,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            vertices: vertex_buffer,
            uniforms,
            bind_group,
            depth: None,
        }
    }

    fn render(&mut self, frame: &Frame<'_>, time: f32) {
        let size = frame.physical_size();
        if self.depth.as_ref().is_none_or(|(_, depth)| *depth != size) {
            let texture = frame.device().create_texture(&wgpu::TextureDescriptor {
                label: Some("cube depth"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            self.depth = Some((texture.create_view(&Default::default()), size));
        }
        let aspect = size.0 as f32 / size.1 as f32;
        let model = multiply(&rotation_y(time * 0.9), &rotation_x(time * 0.5 + 0.5));
        let view = multiply(&translation(0.0, 0.0, -2.6), &model);
        let transform = multiply(&perspective(0.9, aspect, 0.1, 10.0), &view);
        let flat: Vec<f32> = transform.iter().flatten().copied().collect();
        frame.queue().write_buffer(&self.uniforms, 0, &bytes(&flat));
        let background = wgpu::Color {
            r: 0.05,
            g: 0.05,
            b: 0.07,
            a: 1.0,
        };
        let depth = self.depth.as_ref().map(|(view, _)| view);
        render_pass(frame, background, depth, |pass| {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..36, 0..1);
        });
    }
}
