//! Uploading tiles and compositing them.

use crate::rects::{PreparedTile, Raster, Source};
use crate::scene::{BoxScroll, DeviceRect};
use crate::scene::{RasteredTile, Scene, TILE_SIZE, TileKey, Viewport};
use crate::{GpuContext, GpuError, LayerKind};
use lode_paint::Image;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// How many tiles a compositor keeps by default (256 KiB each, 64 MiB in all). Tiles of the
/// frame being shown are never evicted, whatever the budget.
pub const DEFAULT_TILE_BUDGET: usize = 256;

/// Bytes per instance: the tile's target rectangle (4 × f32), the target size (2 × f32), a motion
/// layer's placement (a 2 × 2 matrix, a shift and an opacity: 7 × f32) and the mask's origin
/// and presence (3 × f32), plus two independent filter stages (6 × vec4).
const INSTANCE_BYTES: u64 = 160;

/// Counters, for tests and the embedder's statistics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompositorStats {
    /// Frames composited.
    pub frames: u64,
    /// Tiles uploaded.
    pub tiles_uploaded: u64,
    /// Of the resident tile writes, how many were drawn directly on the device.
    pub tiles_rasterized_on_gpu: u64,
    /// Tiles dropped to stay within the budget.
    pub tiles_evicted: u64,
    /// Tiles a new scene took over from the one before, its display list not having changed
    /// them ([`Scene::damage_from`]).
    pub tiles_kept: u64,
    /// Tiles a frame needed but did not have (shown as the background).
    pub tiles_missing: u64,
    /// Tiles rasterized for an earlier scene that the scenes since have not changed, uploaded
    /// for the one shown.
    pub tiles_carried: u64,
    /// Times a frame drew a tile a new display list changed in place of the new one, which it
    /// did not have yet.
    pub tiles_stale: u64,
}

/// A reusable texture allocation, always overwritten in full before it is drawn.
struct TileTexture {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

impl TileTexture {
    fn new(
        gpu: &GpuContext,
        layout: &wgpu::BindGroupLayout,
        width: u32,
        height: u32,
        label: &str,
    ) -> Self {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self {
            texture,
            bind_group,
        }
    }

    fn write(&self, gpu: &GpuContext, rgba: &[u8], stride: u32) {
        gpu.queue.write_texture(
            self.texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
            self.texture.size(),
        );
    }
}

fn texture_bind_group(
    gpu: &GpuContext,
    layout: &wgpu::BindGroupLayout,
    image: &Image,
    label: &str,
) -> wgpu::BindGroup {
    let texture = TileTexture::new(gpu, layout, image.width, image.height, label);
    texture.write(gpu, &image.rgba, image.width * 4);
    texture.bind_group
}

/// How many scenes back a tile rasterized for an earlier scene may come from.
const HISTORY: usize = 8;

/// What a scene's display list changed of the scene before it, by layer
/// ([`Scene::damage_from`]).
type Damage = Vec<Option<Vec<DeviceRect>>>;

/// Whether `damage` leaves tile `key` as it was.
fn keeps(damage: &Damage, key: &TileKey) -> bool {
    let t = TILE_SIZE as i64;
    damage
        .get(key.layer as usize)
        .and_then(Option::as_ref)
        .is_some_and(|rects| {
            let (left, right) = (key.col as i64 * t, (key.col as i64 + 1) * t);
            let (top, bottom) = (key.row as i64 * t, (key.row as i64 + 1) * t);
            !rects
                .iter()
                .any(|&(x0, y0, x1, y1)| x0 < right && x1 > left && y0 < bottom && y1 > top)
        })
}

/// A composited frame.
#[derive(Debug)]
pub struct Composited {
    /// The frame: straight (and opaque) RGBA, the viewport's size.
    pub frame: Image,
    /// The tiles the frame needed but did not have, bottom layer first. Rasterize them with
    /// [`Scene::raster`], upload them and composite again.
    pub missing: Vec<TileKey>,
    /// Missing tiles left empty, without a substitute from an earlier frame.
    pub holes: usize,
    /// The scene is painted on the main thread for another scroll offset than the viewport's:
    /// the frame shows that offset, and the embedder should build a new scene.
    pub stale: bool,
}

/// What a frame drawn into a target ([`Compositor::draw_to`], a window surface) lacked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// The tiles the frame needed but did not have, bottom layer first.
    pub missing: Vec<TileKey>,
    /// How many of them it left empty: no tile of an earlier display list stood in.
    pub holes: usize,
    /// As [`Composited::stale`].
    pub stale: bool,
}

/// Whether the compositor can draw into a target of `format`: the 8-bit RGBA and BGRA formats,
/// plain or sRGB (what window surfaces offer).
pub fn supports_format(format: wgpu::TextureFormat) -> bool {
    use wgpu::TextureFormat as F;
    matches!(
        format,
        F::Rgba8Unorm | F::Bgra8Unorm | F::Rgba8UnormSrgb | F::Bgra8UnormSrgb
    )
}

/// Whether the target encodes what is written to it as sRGB.
pub(crate) fn is_srgb(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::Rgba8UnormSrgb | wgpu::TextureFormat::Bgra8UnormSrgb
    )
}

/// An sRGB-encoded channel in linear light (for clearing an sRGB target).
fn linear(c: u8) -> f64 {
    let c = c as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// One frame's work, before it is encoded.
struct Frame {
    clear: [u8; 4],
    /// The tiles drawn, in order.
    draws: Vec<Draw>,
    /// The viewport size, for the scissor of the other draws.
    size: (u32, u32),
    missing: Vec<TileKey>,
    /// The missing tiles no stale tile stood in for.
    holes: usize,
    stale: bool,
}

/// A tile a frame draws.
struct Draw {
    /// The tile drawn (for a live layer, maybe one of another offset).
    key: TileKey,
    /// The viewport rectangle `(x, y, width, height)` it is cut to (a scroll layer's clip).
    clip: Option<[u32; 4]>,
    /// It is a stale tile (of [`Compositor::stale`]) standing in for the scene's own.
    stale: bool,
    /// The layer whose mask it is drawn through.
    mask: Option<usize>,
}

struct GpuTile {
    allocation: TileTexture,
    width: u32,
    height: u32,
    /// For a viewport layer, the viewport size it was painted for.
    viewport: Option<(u32, u32)>,
    last_used: u64,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    readback: wgpu::Buffer,
    padded_row: u32,
}

/// Composites the tiles of a [`Scene`] for a [`Viewport`]. `Send`: it can live on a compositor
/// thread while the main thread rasterizes tiles.
pub struct Compositor {
    gpu: Arc<GpuContext>,
    raster: Raster,
    module: wgpu::ShaderModule,
    pipeline_layout: wgpu::PipelineLayout,
    /// A pipeline per target format, made when first drawn into.
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    layout: wgpu::BindGroupLayout,
    scene: Option<Arc<Scene>>,
    tiles: HashMap<TileKey, GpuTile>,
    target: Option<Target>,
    instances: Option<(wgpu::Buffer, u64)>,
    frame: u64,
    budget: usize,
    stats: CompositorStats,
    /// Where scroll layers are scrolled to instead of their painted offsets.
    boxes: BoxScroll,
    /// The scenes shown before this one, oldest first, each with what the scene after it
    /// changed: a tile still being rasterized for one of them when the next came is good for
    /// the current scene if none of the changes since touched it.
    history: VecDeque<(u64, Damage)>,
    /// Tiles of earlier scenes that a change made out of date, drawn where the scene shown
    /// does not have its own tile yet (an old frame of a small change, such as a moved bar,
    /// rather than a hole), until it has.
    stale: HashMap<TileKey, GpuTile>,
    /// Where the thumb of the stale tiles of the thumb layer was painted (device px of scroll):
    /// they are drawn moved from there, as that scene would have drawn them.
    stale_thumb: Option<i32>,
    /// The mask of a tile drawn without one: an opaque texel.
    white: wgpu::BindGroup,
    /// The masks of the scene's scroll layers inside clip paths, by layer, for the scene of
    /// generation `masks.0` ([`prepare_masks`](Self::prepare_masks)), each with its device
    /// rectangle and what it was painted from (to reuse it for the next scene).
    masks: (u64, Vec<Option<Mask>>),
}

/// A scroll layer's mask on the GPU.
#[derive(Clone)]
struct Mask {
    bind_group: Arc<wgpu::BindGroup>,
    rect: DeviceRect,
    key: Vec<lode_paint::DisplayItem>,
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

// Include resident keys before deduplicating and capping speculative work.
fn scroll_keys(
    scene: &Scene,
    vp: Viewport,
    boxes: &BoxScroll,
    margin: u32,
    offsets: [i32; 2],
    budget: usize,
) -> Vec<TileKey> {
    let mut keys = scene.tiles_for_boxes(vp, margin, boxes);
    let mut seen: HashSet<_> = keys.iter().copied().collect();
    let mut previous = vp.scroll_y;
    for (index, scroll_y) in offsets.into_iter().enumerate() {
        if scroll_y == previous {
            break;
        }
        previous = scroll_y;
        // Keep the extension inside the existing working set budget
        // and at most 16 more tiles (4 MiB at 256 x 256 RGBA).
        let cap = if index == 0 {
            usize::MAX
        } else {
            budget.saturating_sub(seen.len()).min(16)
        };
        if cap == 0 {
            break;
        }
        let ahead = Viewport { scroll_y, ..vp };
        keys.extend(
            scene
                .tiles_for_boxes(ahead, 0, boxes)
                .into_iter()
                .filter(|k| !scene.plan().layers[k.layer as usize].live && seen.insert(*k))
                .take(cap),
        );
    }
    keys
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
        let raster = Raster::new(device);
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
            bind_group_layouts: &[Some(&layout), Some(&layout)],
            immediate_size: 0,
        });
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(GpuError::Validation(e.to_string()));
        }
        let white = texture_bind_group(
            &gpu,
            &layout,
            &Image {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
            },
            "lode-gpu mask",
        );
        let mut compositor = Compositor {
            raster,
            gpu,
            module,
            pipeline_layout,
            pipelines: Vec::new(),
            layout,
            scene: None,
            tiles: HashMap::new(),
            target: None,
            instances: None,
            frame: 0,
            budget: DEFAULT_TILE_BUDGET,
            stats: CompositorStats::default(),
            boxes: BoxScroll::default(),
            history: VecDeque::new(),
            stale: HashMap::new(),
            stale_thumb: None,
            white,
            masks: (u64::MAX, Vec::new()),
        };
        compositor.pipeline(wgpu::TextureFormat::Rgba8Unorm)?;
        Ok(compositor)
    }

    /// The pipeline drawing into `format`, made on first use.
    fn pipeline(&mut self, format: wgpu::TextureFormat) -> Result<usize, GpuError> {
        if let Some(i) = self.pipelines.iter().position(|(f, _)| *f == format) {
            return Ok(i);
        }
        if !supports_format(format) {
            return Err(GpuError::Surface(format!(
                "the compositor cannot draw into {format:?}"
            )));
        }
        let device = &self.gpu.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let filter_row = |i: u32| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 64 + 16 * u64::from(i),
            shader_location: 5 + i,
        };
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
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 24,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 40,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 52,
                shader_location: 4,
            },
            filter_row(0),
            filter_row(1),
            filter_row(2),
            filter_row(3),
            filter_row(4),
            filter_row(5),
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lode-gpu composite"),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.module,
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
                module: &self.module,
                entry_point: Some(if is_srgb(format) { "fs_srgb" } else { "fs" }),
                compilation_options: Default::default(),
                // Premultiplied source-over, as tiny-skia composites.
                targets: &[Some(wgpu::ColorTargetState {
                    format,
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
        self.pipelines.push((format, pipeline));
        Ok(self.pipelines.len() - 1)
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

    /// Shows nothing (white) and drops every tile: for a view with no page to show.
    pub fn clear_scene(&mut self) {
        self.tiles.clear();
        self.history.clear();
        self.stale.clear();
        self.stale_thumb = None;
        self.scene = None;
    }

    /// Shows `scene`. Tiles of the previous scene that the new display list does not change
    /// are kept ([`Scene::damage_from`]); the others are dropped.
    pub fn set_scene(&mut self, scene: Arc<Scene>) {
        let Some(old) = self.scene.take() else {
            self.tiles.clear();
            self.history.clear();
            self.stale.clear();
            self.scene = Some(scene);
            return;
        };
        if old.generation() == scene.generation() {
            self.scene = Some(old);
            return;
        }
        let damage = scene.damage_from(&old);
        // The thumb layer of a scene painted at another offset (or with a changed bar) is
        // painted again; while it is, the old thumb stands in, drawn where the old scene would
        // draw it, if it moves as far for each pixel of scroll (the same thumb size).
        let thumb = scene
            .plan()
            .layers
            .iter()
            .position(|l| l.kind == LayerKind::Thumb)
            .filter(|&i| {
                matches!(damage.get(i), Some(None))
                    && old.plan().layers.get(i).map(|l| l.kind) == Some(LayerKind::Thumb)
                    && old.plan().layers.len() == scene.plan().layers.len()
                    && scene.scale() == old.scale()
                    && scene.thumb_ratio().is_some()
                    && scene.thumb_ratio() == old.thumb_ratio()
            });
        let of_thumb = |key: &TileKey| thumb == Some(key.layer as usize);
        // A changed tile of a layer that is still there stays as a stand-in; the tiles of a
        // layer that is not are dropped.
        let fits = |key: &TileKey| matches!(damage.get(key.layer as usize), Some(Some(_)));
        if self.tiles.keys().any(of_thumb) {
            // The old scene's own thumb tiles replace older stand-ins.
            self.stale.retain(|key, _| fits(key));
            self.stale_thumb = Some(old.painted_scroll().1);
        } else {
            self.stale.retain(|key, _| fits(key) || of_thumb(key));
        }
        for (key, tile) in std::mem::take(&mut self.tiles) {
            if keeps(&damage, &key) {
                self.tiles.insert(key, tile);
            } else if fits(&key) || of_thumb(&key) {
                self.stale.insert(key, tile);
            }
        }
        self.stats.tiles_kept += self.tiles.len() as u64;
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back((old.generation(), damage));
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

    /// Draws scroll layers at `boxes` (device px, by container) instead of the offsets the
    /// scene was painted with; containers it does not have keep theirs.
    pub fn set_box_scroll(&mut self, boxes: BoxScroll) {
        self.boxes = boxes;
    }

    /// What [`set_box_scroll`](Self::set_box_scroll) gave.
    pub fn box_scroll(&self) -> &BoxScroll {
        &self.boxes
    }

    /// For a tile of a live layer ([`Layer::live`](crate::Layer::live)) the compositor does
    /// not have, the newest one it has of the same place for another offset: whether it is
    /// among the current tiles (else the stale ones), and its key.
    fn live_stand_in(&self, key: &TileKey, vp: &Viewport) -> Option<(bool, TileKey)> {
        let scene = self.scene.as_ref()?;
        if !scene.plan().layers.get(key.layer as usize)?.live {
            return None;
        }
        let near = |k: &&TileKey, t: &GpuTile| {
            k.layer == key.layer
                && k.col == key.col
                && k.row == key.row
                && t.viewport.is_none_or(|s| s == (vp.width, vp.height))
        };
        let pick = |m: &HashMap<TileKey, GpuTile>| {
            m.iter()
                .filter(|(k, t)| near(k, t))
                .max_by_key(|(_, t)| t.last_used)
                .map(|(k, _)| *k)
        };
        pick(&self.tiles)
            .map(|k| (true, k))
            .or_else(|| pick(&self.stale).map(|k| (false, k)))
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
            .tiles_for_boxes(vp, margin, &self.boxes)
            .into_iter()
            .filter(|k| !self.usable(k, &vp))
            .collect()
    }

    /// Queue the normal margin and first viewport before any extra work.
    /// Count resident keys too, so another redraw cannot grow the extra set.
    pub(crate) fn needed_for_scroll(
        &self,
        viewport: Viewport,
        margin: u32,
        offsets: [i32; 2],
    ) -> Vec<TileKey> {
        let Some(scene) = &self.scene else {
            return Vec::new();
        };
        let vp = self.clamp(viewport);
        let mut keys = scroll_keys(scene, vp, &self.boxes, margin, offsets, self.budget);
        keys.retain(|key| !self.usable(key, &vp));
        keys
    }

    /// Paints and uploads the masks of the scene's scroll layers inside clip paths (rounded
    /// boxes), once per scene; a mask the scene before had for the same clips at the same place
    /// is taken over. Until then those layers are not drawn. [`render`](Self::render) does
    /// this; the compositor thread does it for each commit.
    pub fn prepare_masks(&mut self, fonts: &lode_text::FontContext) {
        let Some(scene) = self.scene.clone() else {
            return;
        };
        if self.masks.0 == scene.generation() {
            return;
        }
        let old = std::mem::take(&mut self.masks.1);
        let gpu = Arc::clone(&self.gpu);
        let masks = (0..scene.plan().layers.len())
            .map(|i| {
                if !scene.needs_mask(i) {
                    return None;
                }
                let rect = scene.mask_rect(i)?;
                let key = scene.mask_key(i).0;
                if let Some(m) = old
                    .iter()
                    .flatten()
                    .find(|m| m.rect == rect && m.key == key)
                {
                    return Some(m.clone());
                }
                let image = scene.scroll_mask(i, fonts)?;
                Some(Mask {
                    bind_group: Arc::new(texture_bind_group(
                        &gpu,
                        &self.layout,
                        &image,
                        "lode-gpu mask",
                    )),
                    rect,
                    key,
                })
            })
            .collect();
        self.masks = (scene.generation(), masks);
    }

    /// Whether `tile` shows what scene `generation` (the one shown) paints there: it was
    /// rasterized for it, or for a recent scene whose successors have not changed it.
    fn current(&mut self, tile: &PreparedTile, generation: u64) -> bool {
        if tile.generation == generation {
            return true;
        }
        let Some(from) = self.history.iter().position(|(g, _)| *g == tile.generation) else {
            return false;
        };
        let kept = self
            .history
            .range(from..)
            .all(|(_, damage)| keeps(damage, &tile.key));
        self.stats.tiles_carried += u64::from(kept);
        kept
    }

    /// Uploads rasterized tiles. Tiles of a scene shown before are kept when the scenes since
    /// have not changed them ([`Scene::damage_from`]); other tiles of another scene are dropped.
    pub fn upload(&mut self, tiles: Vec<RasteredTile>) -> Result<(), GpuError> {
        self.upload_prepared(tiles.into_iter().map(PreparedTile::from).collect())
    }

    pub(crate) fn upload_prepared(&mut self, tiles: Vec<PreparedTile>) -> Result<(), GpuError> {
        self.gpu.check_lost()?;
        let Some(generation) = self.scene.as_ref().map(|s| s.generation()) else {
            return Ok(());
        };
        let tiles: Vec<PreparedTile> = tiles
            .into_iter()
            .filter(|t| self.current(t, generation))
            .collect();
        let gpu = Arc::clone(&self.gpu);
        let device = &gpu.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = None;
        for tile in tiles {
            let (w, h) = match &tile.source {
                Source::Rects(_) => (TILE_SIZE, TILE_SIZE),
                Source::Pixels(image) => {
                    let (w, h) = (image.width, image.height);
                    if w == 0
                        || h == 0
                        || w > TILE_SIZE
                        || h > TILE_SIZE
                        || image.rgba.len() != (w * h * 4) as usize
                    {
                        continue;
                    }
                    (w, h)
                }
            };
            // A live layer keeps one tile per place: the newest offset's.
            if self
                .scene
                .as_ref()
                .and_then(|s| s.plan().layers.get(tile.key.layer as usize))
                .is_some_and(|l| l.live)
            {
                let k = tile.key;
                let other = |o: &TileKey| {
                    o.layer == k.layer && o.col == k.col && o.row == k.row && o.at != k.at
                };
                self.tiles.retain(|o, _| !other(o));
                self.stale.retain(|o, _| !other(o));
            }
            let allocation = TileTexture::new(&gpu, &self.layout, w, h, "lode-gpu tile");
            match tile.source {
                Source::Pixels(image) => allocation.write(&gpu, &image.rgba, w * 4),
                Source::Rects(batch) => {
                    let commands = encoder
                        .get_or_insert_with(|| device.create_command_encoder(&Default::default()));
                    self.raster.draw(&gpu, &allocation.texture, batch, commands);
                    self.stats.tiles_rasterized_on_gpu += 1;
                }
            }
            self.tiles.insert(
                tile.key,
                GpuTile {
                    allocation,
                    width: w,
                    height: h,
                    viewport: tile.viewport,
                    last_used: self.frame,
                },
            );
            self.stale.remove(&tile.key);
            self.stats.tiles_uploaded += 1;
        }
        if let Some(encoder) = encoder {
            gpu.queue.submit([encoder.finish()]);
        }
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(GpuError::Validation(e.to_string()));
        }
        Ok(())
    }

    /// Reuse allocations only, never scene damage or the previous pixels. Queue
    /// order places each overwrite after the preceding frame's draw commands.
    pub(crate) fn replace_bitmap(
        &mut self,
        scene: Arc<Scene>,
        vp: Viewport,
        rgba: &[u8],
    ) -> Result<(), GpuError> {
        self.gpu.check_lost()?;
        let mut previous = std::mem::take(&mut self.tiles);
        self.clear_scene();
        self.scene = Some(scene.clone());
        let scope = self
            .gpu
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        let mut scratch = Vec::new();
        for key in scene.tiles_for(vp, 0) {
            let (x, y) = (key.col as u32 * TILE_SIZE, key.row as u32 * TILE_SIZE);
            let (w, h) = (TILE_SIZE.min(vp.width - x), TILE_SIZE.min(vp.height - y));
            let allocation = previous
                .remove(&key)
                .filter(|t| t.width == w && t.height == h)
                .map(|t| t.allocation)
                .unwrap_or_else(|| {
                    TileTexture::new(&self.gpu, &self.layout, w, h, "lode-gpu bitmap")
                });
            let start = ((y * vp.width + x) * 4) as usize;
            let (bytes, stride) =
                crate::bitmap::premultiplied(&rgba[start..], vp.width, w, h, &mut scratch);
            allocation.write(&self.gpu, bytes, stride);
            self.tiles.insert(
                key,
                GpuTile {
                    allocation,
                    width: w,
                    height: h,
                    viewport: Some((vp.width, vp.height)),
                    last_used: self.frame,
                },
            );
            self.stats.tiles_uploaded += 1;
        }
        if let Some(e) = pollster::block_on(scope.pop()) {
            self.clear_scene();
            return Err(GpuError::Validation(e.to_string()));
        }
        Ok(())
    }

    fn target(&mut self, width: u32, height: u32, format: wgpu::TextureFormat) -> &Target {
        if self
            .target
            .as_ref()
            .is_none_or(|t| t.width != width || t.height != height || t.format != format)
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
                format,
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
                format,
                width,
                height,
                readback,
                padded_row,
            });
        }
        self.target.as_ref().expect("target was just made")
    }

    /// Lists the tiles of the viewport, marks those held as used and writes their instances.
    fn prepare(&mut self, vp: Viewport, at: std::time::Instant) -> Frame {
        self.frame += 1;
        let frame = self.frame;
        let (clear, keys, stale, layers) = match &self.scene {
            Some(scene) => (
                scene.checkerboard(),
                scene.tiles_for_boxes(vp, 0, &self.boxes),
                !scene.threaded() && scene.painted_scroll() != (vp.scroll_x, vp.scroll_y),
                scene
                    .plan()
                    .layers
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        let clip = scene
                            .scroll_clip_at(i, &self.boxes)
                            .map(|(x0, y0, x1, y1)| {
                                // In the viewport, within the target.
                                let (sx, sy) = (vp.scroll_x as i64, vp.scroll_y as i64);
                                let x0 = (x0 - sx).clamp(0, vp.width as i64);
                                let y0 = (y0 - sy).clamp(0, vp.height as i64);
                                let x1 = (x1 - sx).clamp(x0, vp.width as i64);
                                let y1 = (y1 - sy).clamp(y0, vp.height as i64);
                                [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32]
                            });
                        // A layer inside a rounded box is drawn through its mask, placed in
                        // the viewport; not at all until the mask is made.
                        let mask = scene.needs_mask(i).then(|| {
                            let m = match self.masks.0 == scene.generation() {
                                true => self.masks.1.get(i).and_then(Option::as_ref),
                                false => None,
                            };
                            // Moved with the boxes its clip paths are inside.
                            let (dx, dy) = scene.mask_shift(i, &self.boxes);
                            m.map(|m| {
                                [
                                    (m.rect.0 - dx as i64 - vp.scroll_x as i64) as f32,
                                    (m.rect.1 - dy as i64 - vp.scroll_y as i64) as f32,
                                ]
                            })
                        });
                        (
                            // A live layer's tiles are painted in the viewport.
                            if l.live { LayerKind::Viewport } else { l.kind },
                            scene.layer_offset(i, vp.scroll_y, &self.boxes),
                            clip,
                            mask,
                            scene.placement(i, at, vp),
                        )
                    })
                    .collect::<Vec<_>>(),
            ),
            None => ([255; 4], Vec::new(), false, Vec::new()),
        };
        // Where a stale thumb tile is drawn: moved from where its scene painted it.
        let stale_thumb_dy = self
            .stale_thumb
            .zip(self.scene.as_ref())
            .map(|(painted, scene)| scene.thumb_shift_from(vp.scroll_y, painted));
        // Place the tiles held; note the missing ones.
        let mut missing = Vec::new();
        let mut holes = 0;
        let mut draws = Vec::with_capacity(keys.len());
        let mut bytes = Vec::with_capacity(keys.len() * INSTANCE_BYTES as usize);
        let t = TILE_SIZE as i64;
        for key in keys {
            let fresh = self.usable(&key, &vp);
            if !fresh {
                missing.push(key);
            }
            // A live layer's tile for another offset stands in for this one.
            let other = (!fresh).then(|| self.live_stand_in(&key, &vp)).flatten();
            // The tile drawn, and whether it is among the stale ones.
            let (drawn, from_stale) = match (fresh, other) {
                (true, _) => (key, false),
                (false, Some(found)) => {
                    self.stats.tiles_stale += 1;
                    (found.1, !found.0)
                }
                (false, None) => match self.stale.get(&key) {
                    Some(t) if t.viewport.is_none_or(|s| s == (vp.width, vp.height)) => {
                        self.stats.tiles_stale += 1;
                        (key, true)
                    }
                    _ => {
                        holes += 1;
                        continue;
                    }
                },
            };
            let tile = match from_stale {
                true => self.stale.get_mut(&drawn).expect("found above"),
                false => self.tiles.get_mut(&drawn).expect("found above"),
            };
            tile.last_used = frame;
            let (mut x, mut y) = (key.col as i64 * t, key.row as i64 * t);
            let mut clip = None;
            let mut mask = ([0.0, 0.0], None);
            match layers.get(key.layer as usize) {
                Some((
                    LayerKind::Document | LayerKind::Sticky | LayerKind::Scroll,
                    (dx, dy),
                    c,
                    m,
                    _,
                )) => {
                    x -= vp.scroll_x as i64 - *dx as i64;
                    y -= vp.scroll_y as i64 - *dy as i64;
                    clip = *c;
                    match m {
                        None => {}
                        Some(Some(at)) => mask = (*at, Some(key.layer as usize)),
                        Some(None) => {
                            holes += 1;
                            continue;
                        }
                    }
                }
                Some((LayerKind::Thumb, (_, dy), _, _, _)) => {
                    y += match (fresh, stale_thumb_dy) {
                        (false, Some(dy)) => dy,
                        _ => *dy,
                    } as i64
                }
                _ => {}
            }
            if clip.is_some_and(|[_, _, w, h]| w == 0 || h == 0) {
                continue;
            }
            // Ordinary tiles intersect the viewport. Motion surfaces have their own bounded extent.
            let instance = [
                x as f32,
                y as f32,
                tile.width as f32,
                tile.height as f32,
                vp.width as f32,
                vp.height as f32,
            ];
            let (placement, rows) = layers[key.layer as usize].4;
            let [mx, my] = mask.0;
            let clip_mask = [mx, my, f32::from(mask.1.is_some())];
            for v in instance
                .into_iter()
                .chain(placement)
                .chain(clip_mask)
                .chain(rows.into_iter().flatten())
            {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            draws.push(Draw {
                key: drawn,
                clip,
                stale: from_stale,
                mask: mask.1,
            });
        }
        self.stats.tiles_missing += missing.len() as u64;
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
        if !bytes.is_empty() {
            let (buffer, _) = self.instances.as_ref().expect("made above");
            self.gpu.queue.write_buffer(buffer, 0, &bytes);
        }
        Frame {
            clear,
            draws,
            size: (vp.width, vp.height),
            missing,
            holes,
            stale,
        }
    }

    /// Records the frame's render pass into `view`, drawn with pipeline `pipeline`.
    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        pipeline: usize,
        frame: &Frame,
    ) {
        let (format, pipeline) = &self.pipelines[pipeline];
        let c = |v: u8| {
            if is_srgb(*format) {
                linear(v)
            } else {
                v as f64 / 255.0
            }
        };
        let clear = frame.clear;
        let (buffer, _) = self.instances.as_ref().expect("prepare made the buffer");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lode-gpu composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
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
        pass.set_pipeline(pipeline);
        pass.set_vertex_buffer(0, buffer.slice(..));
        let mut cut = None;
        pass.set_bind_group(1, &self.white, &[]);
        let mut masked = None;
        for (
            i,
            Draw {
                key,
                clip,
                stale,
                mask,
            },
        ) in frame.draws.iter().enumerate()
        {
            if *mask != masked {
                let group = mask
                    .and_then(|l| self.masks.1.get(l))
                    .and_then(Option::as_ref)
                    .map_or(&self.white, |m| &*m.bind_group);
                pass.set_bind_group(1, group, &[]);
                masked = *mask;
            }
            if *clip != cut {
                let [x, y, w, h] = clip.unwrap_or([0, 0, frame.size.0, frame.size.1]);
                pass.set_scissor_rect(x, y, w, h);
                cut = *clip;
            }
            let tile = match stale {
                true => &self.stale[key],
                false => &self.tiles[key],
            };
            pass.set_bind_group(0, &tile.allocation.bind_group, &[]);
            let i = i as u32;
            pass.draw(0..6, i..i + 1);
        }
    }

    /// Draws the viewport from the tiles held into `view`, a texture of `format` and of the
    /// viewport's size (a window surface's texture), and submits the work. Nothing is read
    /// back: the caller presents the texture.
    pub fn draw_to(
        &mut self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        viewport: Viewport,
    ) -> Result<Drawn, GpuError> {
        self.gpu.check_lost()?;
        let vp = self.clamp(viewport);
        let pipeline = self.pipeline(format)?;
        let scope = self
            .gpu
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        let frame = self.prepare(vp, std::time::Instant::now());
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lode-gpu frame"),
            });
        self.encode(&mut encoder, view, pipeline, &frame);
        self.gpu.queue.submit([encoder.finish()]);
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(GpuError::Validation(e.to_string()));
        }
        self.evict(self.frame);
        self.stats.frames += 1;
        Ok(Drawn {
            missing: frame.missing,
            holes: frame.holes,
            stale: frame.stale,
        })
    }

    /// Composites the viewport from the tiles held, without rasterizing anything: what a
    /// compositor thread does on a scroll. Tiles it lacks show the page background and are
    /// listed in [`Composited::missing`].
    pub fn composite(&mut self, viewport: Viewport) -> Result<Composited, GpuError> {
        self.composite_in(viewport, wgpu::TextureFormat::Rgba8Unorm)
    }

    /// [`composite`](Self::composite) into a target of `format` (see [`supports_format`]),
    /// read back as RGBA: what a window surface of that format shows.
    pub fn composite_in(
        &mut self,
        viewport: Viewport,
        format: wgpu::TextureFormat,
    ) -> Result<Composited, GpuError> {
        self.composite_at(viewport, format, std::time::Instant::now())
    }
    /// Composite an explicit document sample without rasterizing new tiles.
    pub fn composite_at(
        &mut self,
        viewport: Viewport,
        format: wgpu::TextureFormat,
        at: std::time::Instant,
    ) -> Result<Composited, GpuError> {
        self.gpu.check_lost()?;
        let vp = self.clamp(viewport);
        let pipeline = self.pipeline(format)?;
        let scope = self
            .gpu
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        let frame = self.prepare(vp, at);
        self.target(vp.width, vp.height, format);
        let target = self.target.as_ref().expect("made above");
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("lode-gpu frame"),
            });
        self.encode(&mut encoder, &target.view, pipeline, &frame);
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
        self.evict(self.frame);
        self.stats.frames += 1;
        Ok(Composited {
            frame: image,
            missing: frame.missing,
            holes: frame.holes,
            stale: frame.stale,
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
        if matches!(
            target.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
        }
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
        self.prepare_masks(fonts);
        if let Some(scene) = self.scene.clone() {
            let keys = self.needed_tiles(vp, margin);
            if !keys.is_empty() {
                let tiles = scene.prepare_tiles(fonts, &keys, vp);
                self.upload_prepared(tiles)?;
            }
        }
        self.composite(vp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_spare_capacity_can_extend_the_normal_lookahead() {
        let scene = Scene::new(
            Arc::new(lode_paint::DisplayList {
                background: lode_css::Color::WHITE,
                items: Vec::new(),
            }),
            1.0,
            false,
            (0, 0),
        );
        let vp = Viewport {
            width: 4 * TILE_SIZE,
            height: 6 * TILE_SIZE,
            scroll_x: 0,
            scroll_y: 0,
        };
        let h = vp.height as i32;
        let keys =
            |offsets, budget| scroll_keys(&scene, vp, &BoxScroll::default(), 0, offsets, budget);
        let normal = keys([h, h], 256);
        assert_eq!(normal.len(), 48);
        assert_eq!(keys([h, 2 * h], 0), normal);
        let tight = keys([h, 2 * h], 50);
        assert!(tight.starts_with(&normal));
        assert_eq!(tight.len(), 50);
        let ample = keys([h, 2 * h], 256);
        assert!(ample.starts_with(&tight));
        assert_eq!(ample.len(), 48 + 16);
        // The second viewport overlaps the first by five rows.
        assert_eq!(keys([h, h + TILE_SIZE as i32], 256).len(), 48 + 4);
    }
}
