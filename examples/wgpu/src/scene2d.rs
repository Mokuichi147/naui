//! 2D: 色違いの羽が回る風車。頂点に色を持たせた三角形を、回転と縦横比の補正を
//! 入れた uniform で動かす。面の縦横比が変わっても円のまま描かれる。

use naui_wgpu::{wgpu, Frame};

use crate::{render_pass, Scene};

const SHADER: &str = r#"
struct Uniforms {
    // (cos, sin) の回転と、(x, y) の縦横比の補正。
    rotation: vec2<f32>,
    scale: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
};

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) color: vec3<f32>) -> Out {
    let c = u.rotation.x;
    let s = u.rotation.y;
    let turned = vec2<f32>(c * position.x - s * position.y, s * position.x + c * position.y);
    var out: Out;
    out.position = vec4<f32>(turned * u.scale, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
"#;

/// 羽の数。
const BLADES: usize = 12;

pub(crate) struct Pinwheel {
    pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    vertex_count: u32,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// 色相 `hue` (0..1) の鮮やかな色 (線形の RGB)。
fn hue_color(hue: f32) -> [f32; 3] {
    let h = hue * 6.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    [r, g, b]
}

/// 羽ごとに 1 枚の三角形 (中心・外側の先・内側の付け根)。頂点は x, y, r, g, b。
fn blade_vertices() -> Vec<f32> {
    let mut vertices = Vec::with_capacity(BLADES * 3 * 5);
    let step = std::f32::consts::TAU / BLADES as f32;
    for i in 0..BLADES {
        let angle = i as f32 * step;
        let [r, g, b] = hue_color(i as f32 / BLADES as f32);
        let tip = (angle.cos() * 0.9, angle.sin() * 0.9);
        let side = angle + step * 0.75;
        let base = (side.cos() * 0.45, side.sin() * 0.45);
        for (x, y, shade) in [(0.0, 0.0, 0.35), (tip.0, tip.1, 1.0), (base.0, base.1, 0.7)] {
            vertices.extend_from_slice(&[x, y, r * shade, g * shade, b * shade]);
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

impl Scene for Pinwheel {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pinwheel"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let vertices = blade_vertices();
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pinwheel vertices"),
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
            label: Some("pinwheel uniforms"),
            size: 16,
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
            label: Some("pinwheel"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 5 * 4,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            vertices: vertex_buffer,
            vertex_count: (BLADES * 3) as u32,
            uniforms,
            bind_group,
        }
    }

    fn render(&mut self, frame: &Frame<'_>, time: f32) {
        let (width, height) = frame.physical_size();
        let (width, height) = (width as f32, height as f32);
        // 短い辺に合わせて円が収まるよう、長い辺の向きを縮める。
        let scale = if width > height {
            [height / width, 1.0]
        } else {
            [1.0, width / height]
        };
        let angle = time * 0.8;
        frame.queue().write_buffer(
            &self.uniforms,
            0,
            &bytes(&[angle.cos(), angle.sin(), scale[0], scale[1]]),
        );
        let background = wgpu::Color {
            r: 0.02,
            g: 0.03,
            b: 0.06,
            a: 1.0,
        };
        render_pass(frame, background, None, |pass| {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..self.vertex_count, 0..1);
        });
    }
}
