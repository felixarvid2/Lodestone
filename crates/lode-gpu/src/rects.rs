//! Device-aligned solid tiles. Eligibility is all-or-nothing for a tile.
//! Reject complex display lists early, preserving the indexed CPU path.
use crate::{GpuContext, LayerKind, Scene, TILE_SIZE, TileKey, Viewport};
use lode_css::Color;
use lode_layout::Rect;
use lode_paint::{DisplayItem, Image};

const MAX_ITEMS: usize = 1024;
const MAX_RECTS: usize = 128;
const MAX_CLIPS: usize = 32;
const STRIDE: u64 = 32;

pub(crate) struct PreparedTile {
    pub generation: u64,
    pub key: TileKey,
    pub viewport: Option<(u32, u32)>,
    pub source: Source,
}
pub(crate) enum Source {
    Pixels(Image),
    Rects(Batch),
}
impl From<crate::RasteredTile> for PreparedTile {
    fn from(t: crate::RasteredTile) -> Self {
        Self {
            generation: t.generation,
            key: t.key,
            viewport: t.viewport,
            source: Source::Pixels(t.image),
        }
    }
}

pub(crate) struct Batch {
    canvas: bool,
    instances: Vec<u8>,
}
type Bounds = [f32; 4];
fn intersect(a: Bounds, b: Bounds) -> Bounds {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}
impl Batch {
    fn push(&mut self, bounds: Bounds, c: Color) -> Option<()> {
        if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] || c.a == 0 {
            return Some(());
        }
        if self.instances.len() >= STRIDE as usize * MAX_RECTS {
            return None;
        }
        let a = f32::from(c.a) / 255.;
        let rgba = [
            f32::from(c.r) * a / 255.,
            f32::from(c.g) * a / 255.,
            f32::from(c.b) * a / 255.,
            a,
        ];
        let x = |v: f32| v * 2. / TILE_SIZE as f32 - 1.;
        let pos = [x(bounds[0]), -x(bounds[1]), x(bounds[2]), -x(bounds[3])];
        for v in pos.into_iter().chain(rgba) {
            self.instances.extend_from_slice(&v.to_le_bytes());
        }
        Some(())
    }
    fn for_tile(scene: &Scene, key: TileKey) -> Option<Self> {
        let l = scene.plan().layers.get(usize::from(key.layer))?;
        if l.kind != LayerKind::Document
            || l.live
            || !l.opens.is_empty()
            || !l.backdrop.is_empty()
            || l.items.len() > MAX_ITEMS
            || key.at != 0
        {
            return None;
        }
        let size = TILE_SIZE as f32;
        let origin = [key.col as f32 * size, key.row as f32 * size];
        if origin.iter().any(|v| v.abs() > 4_194_304.) {
            return None;
        }
        let bounds = |r: Rect| {
            let p = [r.x, r.y, r.x + r.width, r.y + r.height].map(|n| n * scene.scale());
            if !p.iter().all(|n| n.abs() <= 4_194_304. && n.fract() == 0.) {
                return None;
            }
            Some([
                p[0] - origin[0],
                p[1] - origin[1],
                p[2] - origin[0],
                p[3] - origin[1],
            ])
        };
        let mut batch = Self {
            canvas: l.background,
            instances: Vec::new(),
        };
        let mut clip = [0., 0., size, size];
        if l.background {
            batch.push(clip, scene.list().background)?;
        }
        let mut stack = Vec::new();
        for item in scene.list().items.get(l.items.clone())? {
            match item {
                DisplayItem::SolidRect { rect, color } => {
                    batch.push(intersect(clip, bounds(*rect)?), *color)?
                }
                DisplayItem::PushClip { rect } if stack.len() < MAX_CLIPS => {
                    stack.push(clip);
                    clip = intersect(clip, bounds(*rect)?);
                }
                DisplayItem::PopClip => clip = stack.pop()?,
                _ => return None,
            }
        }
        stack.is_empty().then_some(batch)
    }
}

impl Scene {
    pub(crate) fn prepare_tiles(
        &self,
        fonts: &lode_text::FontContext,
        keys: &[TileKey],
        vp: Viewport,
    ) -> Vec<PreparedTile> {
        let mut out = Vec::with_capacity(keys.len());
        let mut cpu = Vec::new();
        for &key in keys {
            if let Some(batch) = Batch::for_tile(self, key) {
                out.push(PreparedTile {
                    generation: self.generation(),
                    key,
                    viewport: None,
                    source: Source::Rects(batch),
                });
            } else {
                cpu.push(key);
            }
        }
        if !cpu.is_empty() {
            out.extend(
                self.raster(fonts, &cpu, vp)
                    .into_iter()
                    .map(PreparedTile::from),
            );
        }
        out
    }
}

pub(crate) struct Raster {
    pipeline: wgpu::RenderPipeline,
}
impl Raster {
    pub fn new(device: &wgpu::Device) -> Self {
        let label = Some("lode-gpu solid rectangles");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label,
            source: wgpu::ShaderSource::Wgsl(include_str!("rects.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: STRIDE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x4],
                })],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline }
    }

    pub fn draw(
        &self,
        gpu: &GpuContext,
        texture: &wgpu::Texture,
        batch: Batch,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let view = texture.create_view(&Default::default());
        let clear = if batch.canvas {
            wgpu::Color::WHITE
        } else {
            wgpu::Color::TRANSPARENT
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lode-gpu raster tile"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if !batch.instances.is_empty() {
            use wgpu::util::DeviceExt;
            let buffer = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("lode-gpu tile rectangles"),
                    contents: &batch.instances,
                    usage: wgpu::BufferUsages::VERTEX,
                });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..6, 0..(batch.instances.len() as u64 / STRIDE) as u32);
        }
    }
}
