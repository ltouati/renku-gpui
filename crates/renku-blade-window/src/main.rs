// Copyright 2026, RenkuOS Contributors.
// SPDX-License-Identifier: MIT

use blade_graphics as gpu;
use bytemuck::{Pod, Zeroable};
use renku_window::{App, Event, Window, WindowFlags};
use std::time::{Duration, Instant};

const SHADER_WGSL: &str = r#"
struct Params {
    resolution: vec2<f32>,
    time: f32,
    _pad: f32,
}

var<uniform> params: Params;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var out: VsOut;
    let x = f32(i32(vi & 1u) * 4 - 1);
    let y = f32(i32((vi >> 1u) & 1u) * 4 - 1);
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.uv * params.resolution;
    let center = params.resolution * 0.5;

    // Authentic RenkuOS steel-blue desktop backdrop (#336698)
    var col = vec3<f32>(0.20, 0.40, 0.596);

    // Centered light-gray RenkuOS beveled card (360x200)
    let half_card = vec2<f32>(180.0, 100.0);
    let d_card = abs(p - center) - half_card;
    if (d_card.x <= 0.0 && d_card.y <= 0.0) {
        col = vec3<f32>(0.886, 0.886, 0.886);
        if (abs(d_card.x) < 2.0 || abs(d_card.y) < 2.0) {
            col = vec3<f32>(0.55, 0.55, 0.55);
        }
    }

    // Animated RenkuOS 3-dot emblem inside the card
    let bob = sin(params.time * 2.5) * 4.0;
    let d1 = length(p - (center + vec2<f32>(-46.0, 12.0 + bob)));
    let d2 = length(p - (center + vec2<f32>(-6.0, 2.0 - bob * 0.7)));
    let d3 = length(p - (center + vec2<f32>(44.0, -8.0 + bob * 0.5)));

    if (d1 < 12.0) {
        col = vec3<f32>(0.12, 0.12, 0.14);
    } else if (d2 < 18.0) {
        col = vec3<f32>(0.14, 0.14, 0.16);
    } else if (d3 < 26.0) {
        col = vec3<f32>(0.95, 0.42, 0.08);
    }

    return vec4<f32>(col, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    resolution: [f32; 2],
    time: f32,
    _pad: f32,
}

struct SceneData {
    params: Params,
}

impl gpu::ShaderData for SceneData {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![(
                "params",
                gpu::ShaderBinding::Plain {
                    size: std::mem::size_of::<Params>() as u32,
                },
            )],
        }
    }

    fn fill(&self, mut context: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.params.bind_to(&mut context, 0);
    }
}

fn align_up(value: u32, align: u32) -> u32 {
    (value + align - 1) & !(align - 1)
}

struct BladeRenderer {
    context: gpu::Context,
    pipeline: gpu::RenderPipeline,
    encoder: gpu::CommandEncoder,
    target: gpu::Texture,
    target_view: gpu::TextureView,
    readback: gpu::Buffer,
    width: u32,
    height: u32,
    bytes_per_row: u32,
}

impl BladeRenderer {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        let context = unsafe {
            gpu::Context::init(gpu::ContextDesc {
                presentation: false,
                validation: false,
                timing: false,
                capture: false,
                overlay: false,
                device_id: 0,
            })
        }
        .map_err(|e| format!("blade Context::init failed: {e:?}"))?;

        let info = context.device_information();
        println!(
            "  [GPU] {} ({})",
            info.device_name, info.driver_name
        );

        let shader = context.create_shader(gpu::ShaderDesc {
            source: SHADER_WGSL,
        });
        let layout = <SceneData as gpu::ShaderData>::layout();
        let pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "renku-blade-quad",
            data_layouts: &[&layout],
            vertex: shader.at("vs_main"),
            vertex_fetches: &[],
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            fragment: Some(shader.at("fs_main")),
            color_targets: &[gpu::ColorTargetState {
                format: gpu::TextureFormat::Bgra8Unorm,
                blend: None,
                write_mask: gpu::ColorWrites::ALL,
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        let encoder = context.create_command_encoder(gpu::CommandEncoderDesc {
            name: "renku-blade-main",
            buffer_count: 1,
        });

        let (target, target_view, readback, bytes_per_row) =
            Self::alloc_targets(&context, width, height);

        Ok(Self {
            context,
            pipeline,
            encoder,
            target,
            target_view,
            readback,
            width,
            height,
            bytes_per_row,
        })
    }

    fn alloc_targets(
        context: &gpu::Context,
        width: u32,
        height: u32,
    ) -> (gpu::Texture, gpu::TextureView, gpu::Buffer, u32) {
        let bytes_per_row = align_up(width * 4, 256);
        let target = context.create_texture(gpu::TextureDesc {
            name: "renku-color-target",
            format: gpu::TextureFormat::Bgra8Unorm,
            size: gpu::Extent {
                width,
                height,
                depth: 1,
            },
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage: gpu::TextureUsage::TARGET | gpu::TextureUsage::COPY,
            external: None,
        });
        let target_view = context.create_texture_view(
            target,
            gpu::TextureViewDesc {
                name: "renku-color-view",
                format: gpu::TextureFormat::Bgra8Unorm,
                dimension: gpu::ViewDimension::D2,
                subresources: &gpu::TextureSubresources::default(),
            },
        );
        let readback = context.create_buffer(gpu::BufferDesc {
            name: "renku-readback",
            size: (bytes_per_row as u64) * (height as u64),
            memory: gpu::Memory::Shared,
        });
        (target, target_view, readback, bytes_per_row)
    }

    fn resize(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return;
        }
        self.context.destroy_texture_view(self.target_view);
        self.context.destroy_texture(self.target);
        self.context.destroy_buffer(self.readback);
        let (target, target_view, readback, bytes_per_row) =
            Self::alloc_targets(&self.context, w, h);
        self.target = target;
        self.target_view = target_view;
        self.readback = readback;
        self.width = w;
        self.height = h;
        self.bytes_per_row = bytes_per_row;
    }

    fn render_frame(&mut self, time_sec: f32) -> &[u8] {
        self.encoder.start();
        self.encoder.init_texture(self.target);
        {
            let mut pass = self.encoder.render(
                "renku-scene",
                gpu::RenderTargetSet {
                    colors: &[gpu::RenderTarget {
                        view: self.target_view,
                        init_op: gpu::InitOp::Clear(gpu::TextureColor::OpaqueBlack),
                        finish_op: gpu::FinishOp::Store,
                    }],
                    depth_stencil: None,
                },
            );
            let mut rc = pass.with(&self.pipeline);
            rc.bind(
                0,
                &SceneData {
                    params: Params {
                        resolution: [self.width as f32, self.height as f32],
                        time: time_sec,
                        _pad: 0.0,
                    },
                },
            );
            rc.draw(0, 3, 0, 1);
        }
        {
            let mut transfer = self.encoder.transfer("renku-readback-copy");
            transfer.copy_texture_to_buffer(
                gpu::TexturePiece {
                    texture: self.target,
                    mip_level: 0,
                    array_layer: 0,
                    origin: [0, 0, 0],
                },
                gpu::BufferPiece {
                    buffer: self.readback,
                    offset: 0,
                },
                self.bytes_per_row,
                gpu::Extent {
                    width: self.width,
                    height: self.height,
                    depth: 1,
                },
            );
        }
        let sp = self.context.submit(&mut self.encoder);
        let ok = self.context.wait_for(&sp, 5000);
        assert!(ok, "GPU frame wait timed out");

        let total = (self.bytes_per_row as usize) * (self.height as usize);
        unsafe { std::slice::from_raw_parts(self.readback.data(), total) }
    }
}

impl Drop for BladeRenderer {
    fn drop(&mut self) {
        self.context.destroy_texture_view(self.target_view);
        self.context.destroy_texture(self.target);
        self.context.destroy_buffer(self.readback);
        self.context.destroy_command_encoder(&mut self.encoder);
        self.context.destroy_render_pipeline(&mut self.pipeline);
    }
}

fn parse_headless_frames() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--headless-frames" {
            if let Some(val) = args.next() {
                if let Ok(n) = val.parse::<u32>() {
                    return Some(n.max(1));
                }
            }
            return Some(10);
        }
    }
    None
}

fn main() {
    println!("RenkuOS Phase 0B.2 Blade WGSL GPU Render Demo");
    let width = 640u32;
    let height = 400u32;
    let mut renderer = BladeRenderer::new(width, height).expect("renderer init failed");

    if let Some(frames) = parse_headless_frames() {
        let start = Instant::now();
        let mut last_corner = [0u8; 4];
        let mut last_center = [0u8; 4];
        for i in 0..frames {
            let t = i as f32 / 60.0;
            let stride = renderer.bytes_per_row as usize;
            let pixels = renderer.render_frame(t);
            last_corner.copy_from_slice(&pixels[0..4]);
            let mid = (height as usize / 2) * stride + (width as usize / 2) * 4;
            last_center.copy_from_slice(&pixels[mid..mid + 4]);
        }
        let elapsed = start.elapsed();
        let ms_per_frame = (elapsed.as_secs_f64() * 1000.0) / (frames as f64);
        println!(
            "  [PASS] Rendered {frames} WGSL GPU frames ({width}x{height}) in {:.2} ms ({:.2} ms/frame)",
            elapsed.as_secs_f64() * 1000.0,
            ms_per_frame
        );
        println!(
            "  [PASS] Pixel check (BGRA): corner={:?} (expected steel blue ~[152,102,51,255]), center={:?}",
            last_corner, last_center
        );
        assert!(last_corner[0] > 120 && last_corner[3] == 255, "corner pixel mismatch");
        return;
    }

    let app = App::init("application/x-vnd.RenkuOS-BladeWindow").expect("BApplication init failed");
    let mut win = Window::create(
        &app,
        "RenkuOS Blade/GPUI Demo",
        width,
        height,
        WindowFlags::TITLED,
    )
    .expect("BWindow create failed");

    let start = Instant::now();
    loop {
        while let Some(ev) = win.poll_event() {
            match ev {
                Event::Quit => return,
                Event::KeyDown { utf8, .. } if utf8 == "\x1b" => return,
                Event::Resized { width, height } => renderer.resize(width, height),
                _ => {}
            }
        }
        let t = start.elapsed().as_secs_f32();
        let w = renderer.width;
        let h = renderer.height;
        let stride = renderer.bytes_per_row;
        let pixels = renderer.render_frame(t);
        if let Err(e) = win.present_bgra(pixels, w, h, stride) {
            eprintln!("present_bgra failed: {e}");
            break;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn align_up_rounds_to_256_byte_row_pitch() {
        assert_eq!(align_up(640 * 4, 256), 2560);
        assert_eq!(align_up(641 * 4, 256), 2816);
    }
}
