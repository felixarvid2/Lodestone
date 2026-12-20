//! Uploading tiles and compositing them.

use crate::scene::{RasteredTile, Scene, TILE_SIZE, TileKey, Viewport};
use crate::{GpuContext, GpuError, LayerKind};
use lode_paint::Image;
use std::collections::HashMap;
use std::sync::Arc;

/// How many tiles a compositor keeps by default (256 KiB each, 64 MiB in all). Tiles of the
/// frame being shown are never evicted, whatever the budget.
pub const DEFAULT_TILE_BUDGET: usize = 256;

/// Bytes per instance: the tile's target rectangle (4 × f32) and the target size (2 × f32).
const INSTANCE_BYTES: u64 = 24;

/// Counters, for tests and the embedder's statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositorStats {
    /// Frames composited.
    pub frames: u64,
    /// Tiles uploaded.
    pub tiles_uploaded: u64,
    /// Tiles dropped to stay within the budget.
    pub tiles_evicted: u64,
    /// Tiles a frame needed but did not have (shown as the background).
    pub tiles_missing: u64,
}

/// A composited frame.
#[derive(Debug)]
pub struct Composited {
    /// The frame: straight (and opaque) RGBA, the viewport's size.
    pub frame: Image,
    /// The tiles the frame needed but did not have, bottom layer first. Rasterize them with
    /// [`Scene::raster`], upload them and composite again.
    pub missing: Vec<TileKey>,
    /// The scene is painted on the main thread for another scroll offset than the viewport's:
    /// the frame shows that offset, and the embedder should build a new scene.
    pub stale: bool,
}

struct GpuTile {
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    /// For a viewport layer, the viewport size it was painted for.
    viewport: Option<(u32, u32)>,
    last_used: u64,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    readback: wgpu::Buffer,
    padded_row: u32,
}

/// Composites the tiles of a [`Scene`] for a [`Viewport`]. `Send`: it can live on a compositor
/// thread while the main thread rasterizes tiles.
pub struct Compositor {
    gpu: Arc<GpuContext>,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    scene: Option<Arc<Scene>>,
    tiles: HashMap<TileKey, GpuTile>,
    target: Option<Target>,
    instances: Option<(wgpu::Buffer, u64)>,
    frame: u64,
    budget: usize,
    stats: CompositorStats,
}

impl std::fmt::Debug for Compositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Compositor")
            .field("tiles", &self.tiles.len())
            .field("budget", &self.budget)
            .field("stats", &self.stats)
            .finish()
    }
}

/// Rounds `n` up to a multiple of `to` (a power of two).
fn align(n: u32, to: u32) -> u32 {
    n.div_ceil(to) * to
}

impl Compositor {
    /// A compositor on `gpu` with no scene (it shows white).
    pub fn new(gpu: Arc<GpuContext>) -> Result<Compositor, GpuError> {
        gpu.check_lost()?;
        let device = &gpu.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lode-gpu composite"),
            source: wgpu::ShaderSource::Wgsl(include_str!("composite.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lode-gpu tile"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lode-gpu composite"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 16,
                shader_location: 1,
            },
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lode-gpu composite"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: INSTANCE_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                // Premultiplied source-over, as tiny-skia composites.
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(GpuError::Validation(e.to_string()));
        }
        Ok(Compositor {
            gpu,
            pipeline,
            layout,
            scene: None,
            tiles: HashMap::new(),
            target: None,
            instances: None,
            frame: 0,
            budget: DEFAULT_TILE_BUDGET,
            stats: CompositorStats::default(),
        })
    }

    /// The device this compositor draws with.
    pub fn gpu(&self) -> &Arc<GpuContext> {
        &self.gpu
    }

    /// The most tiles kept (at least those of the frame shown).
    pub fn set_tile_budget(&mut self, tiles: usize) {
        self.budget = tiles;
    }

    /// The counters.
    pub fn stats(&self) -> CompositorStats {
        self.stats
    }

    /// The tiles held now.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// The scene shown.
    pub fn scene(&self) -> Option<&Arc<Scene>> {
        self.scene.as_ref()
    }

    /// Shows `scene`. The tiles of the previous scene are dropped (a new display list can
    /// change any pixel; keeping tiles across lists needs damage tracking, a later step).
    pub fn set_scene(&mut self, scene: Arc<Scene>) {
        if self
            .scene
            .as_ref()
            .is_some_and(|s| s.generation() == scene.generation())
        {
            return;
        }
        self.tiles.clear();
        self.scene = Some(scene);
    }

    fn clamp(&self, viewport: Viewport) -> Viewport {
        let vp = viewport.clamped();
        Viewport {
            width: vp.width.min(self.gpu.max_texture),
            height: vp.height.min(self.gpu.max_texture),
            ..vp
        }
    }

    fn usable(&self, key: &TileKey, vp: &Viewport) -> bool {
        self.tiles
            .get(key)
            .is_some_and(|t| t.viewport.is_none_or(|s| s == (vp.width, vp.height)))
    }

    /// The tiles the viewport, grown by `margin` device pixels for document layers, needs and
    /// the compositor does not have, bottom layer first.
    pub fn needed_tiles(&self, viewport: Viewport, margin: u32) -> Vec<TileKey> {
        let vp = self.clamp(viewport);
        let Some(scene) = &self.scene else {
            return Vec::new();
        };
        scene
            .tiles_for(vp, margin)
            .into_iter()
            .filter(|k| !self.usable(k, &vp))
            .collect()
    }

    /// Uploads rasterized tiles. Tiles of another scene than the one shown are dropped.
    pub fn upload(&mut self, tiles: Vec<RasteredTile>) -> Result<(), GpuError> {
        self.gpu.check_lost()?;
        let Some(generation) = self.scene.as_ref().map(|s| s.generation()) else {
            return Ok(());
        };
        let device = &self.gpu.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        for tile in tiles {
            let (w, h) = (tile.image.width, tile.image.height);
            if tile.generation != generation
                || w == 0
                || h == 0
                || w > TILE_SIZE
                || h > TILE_SIZE
                || tile.image.rgba.len() != (w * h * 4) as usize
            {
                continue;
            }
            let size = wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lode-gpu tile"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            self.gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &tile.image.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * w),
                    rows_per_image: Some(h),
                },
                size,
            );
            let view = texture.create_view(&Default::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lode-gpu tile"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                }],
            });
            self.tiles.insert(
                tile.key,
                GpuTile {
                    bind_group,
                    width: w,
                    height: h,
                    viewport: tile.viewport,
                    last_used: self.frame,
                },
            );
            self.stats.tiles_uploaded += 1;
        }
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(GpuError::Validation(e.to_string()));
        }
        Ok(())
    }

    fn target(&mut self, width: u32, height: u32) -> &Target {
        if self
            .target
            .as_ref()
            .is_none_or(|t| t.width != width || t.height != height)
        {
            let device = &self.gpu.device;
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lode-gpu frame"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&Default::default());
            let padded_row = align(width * 4, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lode-gpu readback"),
                size: padded_row as u64 * height as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.target = Some(Target {
                texture,
                view,
                width,
                height,
                readback,
                padded_row,
            });
        }
        self.target.as_ref().expect("target was just made")
    }

    /// Composites the viewport from the tiles held, without rasterizing anything: what a
    /// compositor thread does on a scroll. Tiles it lacks show the page background and are
    /// listed in [`Composited::missing`].
    pub fn composite(&mut self, viewport: Viewport) -> Result<Composited, GpuError> {
        self.gpu.check_lost()?;
        let vp = self.clamp(viewport);
        self.frame += 1;
        let frame = self.frame;
        let (clear, keys, stale, layers) = match &self.scene {
            Some(scene) => (
                scene.checkerboard(),
                scene.tiles_for(vp, 0),
                !scene.threaded() && scene.painted_scroll() != (vp.scroll_x, vp.scroll_y),
                scene
                    .plan()
                    .layers
                    .iter()
                    .map(|l| l.kind)
                    .collect::<Vec<_>>(),
            ),
            None => ([255; 4], Vec::new(), false, Vec::new()),
        };
        // Place the tiles held; note the missing ones.
        let mut missing = Vec::new();
        let mut draws: Vec<(TileKey, [f32; 6])> = Vec::with_capacity(keys.len());
        let t = TILE_SIZE as i64;
        for key in keys {
            if !self.usable(&key, &vp) {
                missing.push(key);
                continue;
            }
            let tile = self.tiles.get_mut(&key).expect("usable tiles are held");
            tile.last_used = frame;
            let (mut x, mut y) = (key.col as i64 * t, key.row as i64 * t);
            if layers.get(key.layer as usize) == Some(&LayerKind::Document) {
                x -= vp.scroll_x as i64;
                y -= vp.scroll_y as i64;
            }
            // `tiles_for` only lists tiles that overlap the viewport, so this fits in f32.
            draws.push((
                key,
                [
                    x as f32,
                    y as f32,
                    tile.width as f32,
                    tile.height as f32,
                    vp.width as f32,
                    vp.height as f32,
                ],
            ));
        }
        self.stats.tiles_missing += missing.len() as u64;

        let scope = self
            .gpu
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        // The instance buffer grows to the largest frame and is reused.
        let need = (draws.len() as u64).max(1) * INSTANCE_BYTES;
        if self.instances.as_ref().is_none_or(|(_, cap)| *cap < need) {
            let size = need.next_power_of_two().max(64 * INSTANCE_BYTES);
            let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lode-gpu instances"),
                size,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.instances = Some((buffer, size));
        }
        let mut bytes = Vec::with_capacity(draws.len() * INSTANCE_BYTES as usize);
        for (_, inst) in &draws {
            for v in inst {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        if !bytes.is_empty() {
            let (buffer, _) = self.instances.as_ref().expect("made above");
            self.gpu.queue.write_buffer(buffer, 0, &bytes);
        }
        self.target(vp.width, vp.height);
        let target = self.target.as_ref().expect("made above");
        let (buffer, _) = self.instances.as_ref().expect("made above");
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lode-gpu frame"),
            });
        {
            let c = |v: u8| v as f64 / 255.0;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lode-gpu composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: c(clear[0]),
                            g: c(clear[1]),
                            b: c(clear[2]),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, buffer.slice(..));
            for (i, (key, _)) in draws.iter().enumerate() {
                let tile = &self.tiles[key];
                pass.set_bind_group(0, &tile.bind_group, &[]);
                let i = i as u32;
                pass.draw(0..6, i..i + 1);
            }
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &target.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(target.padded_row),
                    rows_per_image: Some(target.height),
                },
            },
            wgpu::Extent3d {
                width: target.width,
                height: target.height,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit([encoder.finish()]);
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(GpuError::Validation(e.to_string()));
        }
        let image = self.read_back()?;
        self.evict(frame);
        self.stats.frames += 1;
        Ok(Composited {
            frame: image,
            missing,
            stale,
        })
    }

    fn read_back(&self) -> Result<Image, GpuError> {
        let target = self.target.as_ref().expect("composite made the target");
        let slice = target.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.gpu
            .device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        match rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(GpuError::Readback(e.to_string())),
            Err(_) => return Err(GpuError::Readback("the map callback never ran".into())),
        }
        let (w, h) = (target.width as usize, target.height as usize);
        let mut rgba = Vec::with_capacity(w * h * 4);
        {
            let data = slice
                .get_mapped_range()
                .map_err(|e| GpuError::Readback(e.to_string()))?;
            for row in data.chunks(target.padded_row as usize).take(h) {
                rgba.extend_from_slice(&row[..w * 4]);
            }
        }
        target.readback.unmap();
        self.gpu.check_lost()?;
        Ok(Image {
            width: target.width,
            height: target.height,
            rgba,
        })
    }

    /// Drops the least recently used tiles above the budget, never those of frame `keep`.
    fn evict(&mut self, keep: u64) {
        if self.tiles.len() <= self.budget {
            return;
        }
        let mut old: Vec<(u64, TileKey)> = self
            .tiles
            .iter()
            .filter(|(_, t)| t.last_used < keep)
            .map(|(k, t)| (t.last_used, *k))
            .collect();
        old.sort_unstable();
        let over = self.tiles.len() - self.budget;
        for (_, key) in old.into_iter().take(over) {
            self.tiles.remove(&key);
            self.stats.tiles_evicted += 1;
        }
    }

    /// Rasterizes the tiles the viewport (grown by `margin` device pixels) lacks, uploads them
    /// and composites: the whole pipeline on one thread, for embedders without a compositor
    /// thread and for tests.
    pub fn render(
        &mut self,
        fonts: &lode_text::FontContext,
        viewport: Viewport,
        margin: u32,
    ) -> Result<Composited, GpuError> {
        let vp = self.clamp(viewport);
        if let Some(scene) = self.scene.clone() {
            let keys = self.needed_tiles(vp, margin);
            if !keys.is_empty() {
                let tiles = scene.raster(fonts, &keys, vp);
                self.upload(tiles)?;
            }
        }
        self.composite(vp)
    }
}
