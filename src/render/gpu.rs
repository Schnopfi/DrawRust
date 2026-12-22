use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use egui_wgpu::{Renderer as EguiRenderer, RendererOptions, ScreenDescriptor};
use wgpu::util::DeviceExt;
use winit::dpi::PhysicalSize;
use winit::window::Window;

use crate::input::Camera;
use crate::model::{BackgroundStyle, BookViewMode, Document, PageLayout, Stroke, StrokeKind};
use crate::render::tessellator::{
    canvas_clear_color, tessellate_background, tessellate_stroke_offset_with_scratch, CanvasVertex,
    TessellatorScratch,
};

/// Safe per-chunk limits well below WebGPU's 128/256 MiB `max_buffer_size`.
const MAX_CHUNK_VERTS: usize = 524_288; // ~12.6 MiB at 24 B/vert
const MAX_CHUNK_INDICES: usize = 1_572_864; // ~6.3 MiB at 4 B/idx
use crate::storage::load_asset_rgba;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct ImageVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    alpha: f32,
}

impl ImageVertex {
    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<ImageVertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: wgpu::VertexFormat::Float32x2,
            },
            wgpu::VertexAttribute {
                offset: std::mem::size_of::<[f32; 2]>() as wgpu::BufferAddress,
                shader_location: 1,
                format: wgpu::VertexFormat::Float32x2,
            },
            wgpu::VertexAttribute {
                offset: (std::mem::size_of::<[f32; 2]>() * 2) as wgpu::BufferAddress,
                shader_location: 2,
                format: wgpu::VertexFormat::Float32,
            },
        ],
    };
}

struct GpuImageEntry {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct CameraUniform {
    offset: [f32; 2],
    zoom: f32,
    _pad0: f32,
    viewport: [f32; 2],
    _pad1: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct BgCacheKey {
    offset_bits: [u32; 2],
    zoom_bits: u32,
    viewport_bits: [u32; 2],
    layout: PageLayout,
    background: BackgroundStyle,
    active_spread: u32,
    bg_color_bits: [u32; 4],
    dark_mode: bool,
}

#[derive(Default)]
struct MeshChunk {
    vertex_buf: Option<wgpu::Buffer>,
    index_buf: Option<wgpu::Buffer>,
    vertex_capacity: usize,
    index_capacity: usize,
    index_count: u32,
}

impl MeshChunk {
    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        vertices: &[CanvasVertex],
        indices: &[u32],
    ) {
        if vertices.is_empty() || indices.is_empty() {
            self.index_count = 0;
            return;
        }

        let max_buf_bytes = device.limits().max_buffer_size;
        let max_verts = (max_buf_bytes / std::mem::size_of::<CanvasVertex>() as u64) as usize;
        let max_idxs = (max_buf_bytes / std::mem::size_of::<u32>() as u64) as usize;
        if vertices.len() > max_verts || indices.len() > max_idxs {
            eprintln!(
                "[drawrust] skipped oversized mesh chunk '{label}' ({} verts, {} idxs)",
                vertices.len(),
                indices.len()
            );
            self.index_count = 0;
            return;
        }

        if vertices.len() > self.vertex_capacity || self.vertex_buf.is_none() {
            let grown = vertices
                .len()
                .saturating_add(vertices.len() / 4)
                .clamp(256, max_verts);
            self.vertex_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (grown * std::mem::size_of::<CanvasVertex>()) as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.vertex_capacity = grown;
        }
        if let Some(vb) = &self.vertex_buf {
            queue.write_buffer(vb, 0, bytemuck::cast_slice(vertices));
        }

        if indices.len() > self.index_capacity || self.index_buf.is_none() {
            let grown = indices
                .len()
                .saturating_add(indices.len() / 4)
                .clamp(512, max_idxs);
            self.index_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (grown * std::mem::size_of::<u32>()) as wgpu::BufferAddress,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.index_capacity = grown;
        }
        if let Some(ib) = &self.index_buf {
            queue.write_buffer(ib, 0, bytemuck::cast_slice(indices));
        }

        self.index_count = indices.len() as u32;
    }

    fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        if self.index_count == 0 {
            return;
        }
        if let (Some(vb), Some(ib)) = (&self.vertex_buf, &self.index_buf) {
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.index_count, 0, 0..1);
        }
    }
}

#[derive(Default)]
struct MeshBuffers {
    chunks: Vec<MeshChunk>,
    active_chunks: usize,
}

impl MeshBuffers {
    fn clear(&mut self) {
        self.active_chunks = 0;
    }

    fn trim_unused(&mut self) {
        let keep = self.active_chunks + 4;
        if self.chunks.len() > keep {
            self.chunks.truncate(keep);
        }
    }

    fn push_chunk(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        vertices: &[CanvasVertex],
        indices: &[u32],
    ) {
        if vertices.is_empty() || indices.is_empty() {
            return;
        }
        if self.active_chunks == self.chunks.len() {
            self.chunks.push(MeshChunk::default());
        }
        self.chunks[self.active_chunks].upload(device, queue, label, vertices, indices);
        self.active_chunks += 1;
    }

    fn upload_single(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        vertices: &[CanvasVertex],
        indices: &[u32],
    ) {
        self.active_chunks = 0;
        if vertices.is_empty() || indices.is_empty() {
            return;
        }
        if self.chunks.is_empty() {
            self.chunks.push(MeshChunk::default());
        }
        self.chunks[0].upload(device, queue, label, vertices, indices);
        self.active_chunks = 1;
    }

    fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        for chunk in &self.chunks[..self.active_chunks] {
            chunk.draw(pass);
        }
    }
}

pub struct GpuState {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    size: PhysicalSize<u32>,
    msaa_samples: u32,
    msaa_view: Option<wgpu::TextureView>,

    canvas_pipeline: wgpu::RenderPipeline,
    camera_buf: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,

    image_pipeline: wgpu::RenderPipeline,
    image_bgl: wgpu::BindGroupLayout,
    image_sampler: wgpu::Sampler,
    image_textures: HashMap<String, GpuImageEntry>,
    failed_assets: HashSet<String>,
    image_vbuf: Option<wgpu::Buffer>,
    image_ibuf: Option<wgpu::Buffer>,
    image_vcap: usize,
    image_icap: usize,
    scratch_img_verts: Vec<ImageVertex>,
    scratch_img_idxs: Vec<u32>,

    grid_mesh: MeshBuffers,
    highlighter_mesh: MeshBuffers,
    active_highlighter_mesh: MeshBuffers,
    strokes_mesh: MeshBuffers,
    active_stroke_mesh: MeshBuffers,

    last_bg_key: Option<BgCacheKey>,
    scratch_pen_verts: Vec<CanvasVertex>,
    scratch_pen_idxs: Vec<u32>,
    scratch_hl_verts: Vec<CanvasVertex>,
    scratch_hl_idxs: Vec<u32>,
    scratch_bg_verts: Vec<CanvasVertex>,
    scratch_bg_idxs: Vec<u32>,
    tess_scratch: TessellatorScratch,

    egui_renderer: EguiRenderer,
}

impl GpuState {
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());

        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("wgpu surface error: {e}"))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("Kein kompatibler GPU-Adapter gefunden: {e}"))?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("DrawRust Device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::default(),
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("GPU-Device konnte nicht erstellt werden: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::AutoVsync) {
            wgpu::PresentMode::AutoVsync
        } else {
            caps.present_modes[0]
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width,
            height,
            present_mode,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);

        let format_features = adapter.get_texture_format_features(surface_format);
        let msaa_samples = if format_features
            .flags
            .contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
        {
            4
        } else {
            1
        };

        let msaa_view = create_msaa_view(&device, &config, msaa_samples);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Canvas Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let camera_uniform = CameraUniform {
            offset: [0.0, 0.0],
            zoom: 1.0,
            _pad0: 0.0,
            viewport: [width as f32, height as f32],
            _pad1: [0.0, 0.0],
        };
        let camera_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Camera Uniform Buffer"),
            contents: bytemuck::bytes_of(&camera_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Camera Bind Group Layout"),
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

        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Camera Bind Group"),
            layout: &camera_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buf.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Canvas Pipeline Layout"),
            bind_group_layouts: &[Some(&camera_bgl)],
            immediate_size: 0,
        });

        let canvas_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Canvas Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(CanvasVertex::LAYOUT)],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: msaa_samples,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        let image_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Image Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("image_shader.wgsl").into()),
        });

        let image_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Image Bind Group Layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let image_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Image Sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let image_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Image Pipeline Layout"),
                bind_group_layouts: &[Some(&camera_bgl), Some(&image_bgl)],
                immediate_size: 0,
            });

        let image_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Image Pipeline"),
            layout: Some(&image_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &image_shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(ImageVertex::LAYOUT)],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &image_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                polygon_mode: wgpu::PolygonMode::Fill,
                unclipped_depth: false,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: msaa_samples,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            multiview_mask: None,
            cache: None,
        });

        let egui_renderer = EguiRenderer::new(&device, surface_format, RendererOptions::default());

        Ok(Self {
            surface,
            device,
            queue,
            config,
            size: PhysicalSize::new(width, height),
            msaa_samples,
            msaa_view,
            canvas_pipeline,
            camera_buf,
            camera_bind_group,
            image_pipeline,
            image_bgl,
            image_sampler,
            image_textures: HashMap::new(),
            failed_assets: HashSet::new(),
            image_vbuf: None,
            image_ibuf: None,
            image_vcap: 0,
            image_icap: 0,
            scratch_img_verts: Vec::new(),
            scratch_img_idxs: Vec::new(),
            grid_mesh: MeshBuffers::default(),
            highlighter_mesh: MeshBuffers::default(),
            active_highlighter_mesh: MeshBuffers::default(),
            strokes_mesh: MeshBuffers::default(),
            active_stroke_mesh: MeshBuffers::default(),
            last_bg_key: None,
            scratch_pen_verts: Vec::new(),
            scratch_pen_idxs: Vec::new(),
            scratch_hl_verts: Vec::new(),
            scratch_hl_idxs: Vec::new(),
            scratch_bg_verts: Vec::new(),
            scratch_bg_idxs: Vec::new(),
            tess_scratch: TessellatorScratch::default(),
            egui_renderer,
        })
    }

    pub fn resize(&mut self, new_size: PhysicalSize<u32>) {
        if new_size.width == 0 || new_size.height == 0 {
            self.size = new_size;
            return;
        }
        self.size = new_size;
        self.config.width = new_size.width;
        self.config.height = new_size.height;
        self.surface.configure(&self.device, &self.config);
        self.msaa_view = create_msaa_view(&self.device, &self.config, self.msaa_samples);
    }

    /// Synchronizes GPU textures with the `asset_id`s referenced by `doc.images`.
    /// Evicts unused textures and loads newly added ones from `<workspace_root>/.assets/`.
    pub fn sync_images(&mut self, workspace_root: &Path, doc: &Document, clear_failed: bool) {
        if clear_failed {
            self.failed_assets.clear();
        }
        let needed: HashSet<&str> = doc.images.iter().map(|i| i.asset_id.as_str()).collect();
        self.image_textures
            .retain(|k, _| needed.contains(k.as_str()));
        self.failed_assets.retain(|k| needed.contains(k.as_str()));

        for asset_id in needed {
            if self.image_textures.contains_key(asset_id) || self.failed_assets.contains(asset_id) {
                continue;
            }
            match load_asset_rgba(workspace_root, asset_id) {
                Ok(decoded) => {
                    let max_dim = self.device.limits().max_texture_dimension_2d.max(1);
                    if decoded.width == 0 || decoded.height == 0 {
                        eprintln!("[drawrust] image skipped ({asset_id}): 0px dimension");
                        self.failed_assets.insert(asset_id.to_owned());
                        continue;
                    }
                    let (tex_w, tex_h, tex_rgba): (u32, u32, std::borrow::Cow<'_, [u8]>) =
                        if decoded.width > max_dim || decoded.height > max_dim {
                            if let Some(buf) = image::RgbaImage::from_raw(
                                decoded.width,
                                decoded.height,
                                decoded.rgba,
                            ) {
                                let resized = image::DynamicImage::ImageRgba8(buf)
                                    .resize(max_dim, max_dim, image::imageops::FilterType::Triangle)
                                    .to_rgba8();
                                let (w, h) = resized.dimensions();
                                (w, h, std::borrow::Cow::Owned(resized.into_raw()))
                            } else {
                                self.failed_assets.insert(asset_id.to_owned());
                                continue;
                            }
                        } else {
                            (
                                decoded.width,
                                decoded.height,
                                std::borrow::Cow::Owned(decoded.rgba),
                            )
                        };
                    let size = wgpu::Extent3d {
                        width: tex_w,
                        height: tex_h,
                        depth_or_array_layers: 1,
                    };
                    let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(asset_id),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    });
                    self.queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &tex,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &tex_rgba,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(4 * tex_w),
                            rows_per_image: Some(tex_h),
                        },
                        size,
                    );
                    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                    let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(asset_id),
                        layout: &self.image_bgl,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.image_sampler),
                            },
                        ],
                    });
                    self.image_textures.insert(
                        asset_id.to_owned(),
                        GpuImageEntry {
                            _texture: tex,
                            bind_group,
                        },
                    );
                }
                Err(err) => {
                    eprintln!("[drawrust] image load skipped ({asset_id}): {err}");
                    self.failed_assets.insert(asset_id.to_owned());
                }
            }
        }
    }

    pub fn rebuild_strokes(&mut self, doc: &Document, active_spread: u32) {
        self.scratch_pen_verts.clear();
        self.scratch_pen_idxs.clear();
        self.scratch_hl_verts.clear();
        self.scratch_hl_idxs.clear();
        self.highlighter_mesh.clear();
        self.strokes_mesh.clear();

        let pen_v = &mut self.scratch_pen_verts;
        let pen_i = &mut self.scratch_pen_idxs;
        let hl_v = &mut self.scratch_hl_verts;
        let hl_i = &mut self.scratch_hl_idxs;
        let scratch = &mut self.tess_scratch;

        let push_stroke = |stroke: &Stroke,
                           offset: [f32; 2],
                           device: &wgpu::Device,
                           queue: &wgpu::Queue,
                           hl_mesh: &mut MeshBuffers,
                           pen_mesh: &mut MeshBuffers,
                           hl_v: &mut Vec<CanvasVertex>,
                           hl_i: &mut Vec<u32>,
                           pen_v: &mut Vec<CanvasVertex>,
                           pen_i: &mut Vec<u32>,
                           scratch: &mut TessellatorScratch| {
            let est_v = stroke.points.len().saturating_mul(2).saturating_add(32);
            let est_i = stroke.points.len().saturating_mul(6).saturating_add(96);
            if stroke.kind == StrokeKind::Highlighter {
                if !hl_v.is_empty()
                    && (hl_v.len() + est_v > MAX_CHUNK_VERTS
                        || hl_i.len() + est_i > MAX_CHUNK_INDICES)
                {
                    hl_mesh.push_chunk(device, queue, "Committed Highlighters", hl_v, hl_i);
                    hl_v.clear();
                    hl_i.clear();
                }
                tessellate_stroke_offset_with_scratch(stroke, offset, scratch, hl_v, hl_i);
            } else {
                if !pen_v.is_empty()
                    && (pen_v.len() + est_v > MAX_CHUNK_VERTS
                        || pen_i.len() + est_i > MAX_CHUNK_INDICES)
                {
                    pen_mesh.push_chunk(device, queue, "Committed Strokes", pen_v, pen_i);
                    pen_v.clear();
                    pen_i.clear();
                }
                tessellate_stroke_offset_with_scratch(stroke, offset, scratch, pen_v, pen_i);
            }
        };

        match doc.layout {
            PageLayout::FixedA4 {
                page_count,
                view_mode: BookViewMode::Spread,
            } => {
                for stroke in &doc.strokes {
                    let page = PageLayout::stroke_a4_page_index(stroke, page_count);
                    if let Some(offset) =
                        PageLayout::a4_display_offset(page, BookViewMode::Spread, active_spread)
                    {
                        push_stroke(
                            stroke,
                            offset,
                            &self.device,
                            &self.queue,
                            &mut self.highlighter_mesh,
                            &mut self.strokes_mesh,
                            hl_v,
                            hl_i,
                            pen_v,
                            pen_i,
                            scratch,
                        );
                    }
                }
            }
            _ => {
                for stroke in &doc.strokes {
                    push_stroke(
                        stroke,
                        [0.0, 0.0],
                        &self.device,
                        &self.queue,
                        &mut self.highlighter_mesh,
                        &mut self.strokes_mesh,
                        hl_v,
                        hl_i,
                        pen_v,
                        pen_i,
                        scratch,
                    );
                }
            }
        }

        self.highlighter_mesh.push_chunk(
            &self.device,
            &self.queue,
            "Committed Highlighters",
            hl_v,
            hl_i,
        );
        self.strokes_mesh
            .push_chunk(&self.device, &self.queue, "Committed Strokes", pen_v, pen_i);
        self.highlighter_mesh.trim_unused();
        self.strokes_mesh.trim_unused();
    }

    pub fn rebuild_active_strokes(
        &mut self,
        doc: &Document,
        active_spread: u32,
        active: &[Stroke],
    ) {
        self.active_highlighter_mesh.clear();
        self.active_stroke_mesh.clear();
        if active.is_empty() {
            return;
        }
        self.scratch_pen_verts.clear();
        self.scratch_pen_idxs.clear();
        self.scratch_hl_verts.clear();
        self.scratch_hl_idxs.clear();

        let pen_v = &mut self.scratch_pen_verts;
        let pen_i = &mut self.scratch_pen_idxs;
        let hl_v = &mut self.scratch_hl_verts;
        let hl_i = &mut self.scratch_hl_idxs;
        let scratch = &mut self.tess_scratch;

        for stroke in active {
            let offset = match doc.layout {
                PageLayout::FixedA4 {
                    page_count,
                    view_mode: BookViewMode::Spread,
                } => {
                    let page = PageLayout::stroke_a4_page_index(stroke, page_count);
                    let Some(off) =
                        PageLayout::a4_display_offset(page, BookViewMode::Spread, active_spread)
                    else {
                        continue;
                    };
                    off
                }
                _ => [0.0, 0.0],
            };

            let est_v = stroke.points.len().saturating_mul(2).saturating_add(32);
            let est_i = stroke.points.len().saturating_mul(6).saturating_add(96);
            if stroke.kind == StrokeKind::Highlighter {
                if !hl_v.is_empty()
                    && (hl_v.len() + est_v > MAX_CHUNK_VERTS
                        || hl_i.len() + est_i > MAX_CHUNK_INDICES)
                {
                    self.active_highlighter_mesh.push_chunk(
                        &self.device,
                        &self.queue,
                        "Active Highlighters",
                        hl_v,
                        hl_i,
                    );
                    hl_v.clear();
                    hl_i.clear();
                }
                tessellate_stroke_offset_with_scratch(stroke, offset, scratch, hl_v, hl_i);
            } else {
                if !pen_v.is_empty()
                    && (pen_v.len() + est_v > MAX_CHUNK_VERTS
                        || pen_i.len() + est_i > MAX_CHUNK_INDICES)
                {
                    self.active_stroke_mesh.push_chunk(
                        &self.device,
                        &self.queue,
                        "Active Strokes",
                        pen_v,
                        pen_i,
                    );
                    pen_v.clear();
                    pen_i.clear();
                }
                tessellate_stroke_offset_with_scratch(stroke, offset, scratch, pen_v, pen_i);
            }
        }

        self.active_highlighter_mesh.push_chunk(
            &self.device,
            &self.queue,
            "Active Highlighters",
            hl_v,
            hl_i,
        );
        self.active_stroke_mesh.push_chunk(
            &self.device,
            &self.queue,
            "Active Strokes",
            pen_v,
            pen_i,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        doc: &Document,
        active_spread: u32,
        camera: &Camera,
        logical_viewport: [f32; 2],
        pixels_per_point: f32,
        dark_mode: bool,
        egui_ctx: &egui::Context,
        mut egui_output: egui::FullOutput,
    ) -> Result<(), String> {
        let mut textures_delta = std::mem::take(&mut egui_output.textures_delta);
        for (id, image_deltas) in &textures_delta.set {
            for image_delta in image_deltas {
                self.egui_renderer
                    .update_texture(&self.device, &self.queue, *id, image_delta);
            }
        }
        textures_delta.set.clear();

        if self.size.width == 0 || self.size.height == 0 {
            for id in &textures_delta.free {
                self.egui_renderer.free_texture(id);
            }
            textures_delta.clear();
            return Ok(());
        }

        let camera_uniform = CameraUniform {
            offset: camera.offset,
            zoom: camera.zoom,
            _pad0: 0.0,
            viewport: logical_viewport,
            _pad1: [0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.camera_buf, 0, bytemuck::bytes_of(&camera_uniform));

        // Update background pattern / A4 sheets only when camera, viewport, layout, or theme changed
        let bg_key = BgCacheKey {
            offset_bits: [camera.offset[0].to_bits(), camera.offset[1].to_bits()],
            zoom_bits: camera.zoom.to_bits(),
            viewport_bits: [logical_viewport[0].to_bits(), logical_viewport[1].to_bits()],
            layout: doc.layout,
            background: doc.background,
            active_spread,
            bg_color_bits: [
                doc.background_color[0].to_bits(),
                doc.background_color[1].to_bits(),
                doc.background_color[2].to_bits(),
                doc.background_color[3].to_bits(),
            ],
            dark_mode,
        };
        if self.last_bg_key != Some(bg_key) {
            self.scratch_bg_verts.clear();
            self.scratch_bg_idxs.clear();
            tessellate_background(
                camera,
                logical_viewport,
                doc,
                active_spread,
                dark_mode,
                &mut self.scratch_bg_verts,
                &mut self.scratch_bg_idxs,
            );
            self.grid_mesh.upload_single(
                &self.device,
                &self.queue,
                "Background Grid",
                &self.scratch_bg_verts,
                &self.scratch_bg_idxs,
            );
            self.last_bg_key = Some(bg_key);
        }

        let output_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => tex,
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                for id in &textures_delta.free {
                    self.egui_renderer.free_texture(id);
                }
                textures_delta.clear();
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                self.msaa_view = create_msaa_view(&self.device, &self.config, self.msaa_samples);
                for id in &textures_delta.free {
                    self.egui_renderer.free_texture(id);
                }
                textures_delta.clear();
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                for id in &textures_delta.free {
                    self.egui_renderer.free_texture(id);
                }
                textures_delta.clear();
                return Err("Surface validation error".to_string());
            }
        };

        let surface_view = output_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("DrawRust Frame Encoder"),
            });

        // Prepare visible image quads for this frame before starting the render pass.
        self.scratch_img_verts.clear();
        self.scratch_img_idxs.clear();
        let mut draw_items: Vec<(String, u32)> = Vec::new();
        if !doc.images.is_empty() && !self.image_textures.is_empty() {
            let min_w = camera.screen_to_world([0.0, 0.0], logical_viewport);
            let max_w = camera.screen_to_world(logical_viewport, logical_viewport);
            for img in &doc.images {
                if !self.image_textures.contains_key(&img.asset_id) {
                    continue;
                }
                let offset = match doc.layout {
                    PageLayout::FixedA4 {
                        page_count,
                        view_mode: BookViewMode::Spread,
                    } => {
                        let page = PageLayout::image_a4_page_index(img, page_count);
                        let Some(off) = PageLayout::a4_display_offset(
                            page,
                            BookViewMode::Spread,
                            active_spread,
                        ) else {
                            continue;
                        };
                        off
                    }
                    _ => [0.0, 0.0],
                };
                let x0 = img.pos[0] + offset[0];
                let y0 = img.pos[1] + offset[1];
                let x1 = x0 + img.size[0];
                let y1 = y0 + img.size[1];
                if x1 < min_w[0] || x0 > max_w[0] || y1 < min_w[1] || y0 > max_w[1] {
                    continue;
                }
                let base_v = self.scratch_img_verts.len() as u32;
                let idx_start = self.scratch_img_idxs.len() as u32;
                let alpha = img.opacity.clamp(0.0, 1.0);
                self.scratch_img_verts.extend_from_slice(&[
                    ImageVertex {
                        pos: [x0, y0],
                        uv: [0.0, 0.0],
                        alpha,
                    },
                    ImageVertex {
                        pos: [x1, y0],
                        uv: [1.0, 0.0],
                        alpha,
                    },
                    ImageVertex {
                        pos: [x1, y1],
                        uv: [1.0, 1.0],
                        alpha,
                    },
                    ImageVertex {
                        pos: [x0, y1],
                        uv: [0.0, 1.0],
                        alpha,
                    },
                ]);
                self.scratch_img_idxs.extend_from_slice(&[
                    base_v,
                    base_v + 1,
                    base_v + 2,
                    base_v,
                    base_v + 2,
                    base_v + 3,
                ]);
                draw_items.push((img.asset_id.clone(), idx_start));
            }
            if !self.scratch_img_verts.is_empty() {
                if self.scratch_img_verts.len() > self.image_vcap || self.image_vbuf.is_none() {
                    let cap = self.scratch_img_verts.len().next_power_of_two().max(64);
                    self.image_vbuf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("Image Quads Vertex Buffer"),
                        size: (cap * std::mem::size_of::<ImageVertex>()) as wgpu::BufferAddress,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }));
                    self.image_vcap = cap;
                }
                if let Some(vb) = &self.image_vbuf {
                    self.queue
                        .write_buffer(vb, 0, bytemuck::cast_slice(&self.scratch_img_verts));
                }
                if self.scratch_img_idxs.len() > self.image_icap || self.image_ibuf.is_none() {
                    let cap = self.scratch_img_idxs.len().next_power_of_two().max(96);
                    self.image_ibuf = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("Image Quads Index Buffer"),
                        size: (cap * std::mem::size_of::<u32>()) as wgpu::BufferAddress,
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }));
                    self.image_icap = cap;
                }
                if let Some(ib) = &self.image_ibuf {
                    self.queue
                        .write_buffer(ib, 0, bytemuck::cast_slice(&self.scratch_img_idxs));
                }
            }
        }

        // Pass 1: Canvas (background + images + highlighters + strokes)
        let bg = canvas_clear_color(doc, dark_mode);
        let clear_color = wgpu::Color {
            r: bg[0] as f64,
            g: bg[1] as f64,
            b: bg[2] as f64,
            a: 1.0,
        };

        {
            let color_attachment = if let Some(msaa_view) = &self.msaa_view {
                wgpu::RenderPassColorAttachment {
                    view: msaa_view,
                    resolve_target: Some(&surface_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
                        store: wgpu::StoreOp::Discard,
                    },
                    depth_slice: None,
                }
            } else {
                wgpu::RenderPassColorAttachment {
                    view: &surface_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                }
            };

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Canvas Render Pass"),
                color_attachments: &[Some(color_attachment)],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            pass.set_pipeline(&self.canvas_pipeline);
            pass.set_bind_group(0, &self.camera_bind_group, &[]);
            self.grid_mesh.draw(&mut pass);

            if !draw_items.is_empty() {
                if let (Some(vb), Some(ib)) = (&self.image_vbuf, &self.image_ibuf) {
                    pass.set_pipeline(&self.image_pipeline);
                    pass.set_bind_group(0, &self.camera_bind_group, &[]);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                    for (asset_id, idx_start) in &draw_items {
                        if let Some(entry) = self.image_textures.get(asset_id) {
                            pass.set_bind_group(1, &entry.bind_group, &[]);
                            pass.draw_indexed(*idx_start..(*idx_start + 6), 0, 0..1);
                        }
                    }
                    pass.set_pipeline(&self.canvas_pipeline);
                    pass.set_bind_group(0, &self.camera_bind_group, &[]);
                }
            }

            self.highlighter_mesh.draw(&mut pass);
            self.active_highlighter_mesh.draw(&mut pass);
            self.strokes_mesh.draw(&mut pass);
            self.active_stroke_mesh.draw(&mut pass);
        }

        // Pass 2: egui overlay
        let screen_descriptor = ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point,
        };

        let tris = egui_ctx.tessellate(egui_output.shapes, egui_output.pixels_per_point);
        let user_cmd_buffers = self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &tris,
            &screen_descriptor,
        );

        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Egui Render Pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &surface_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();

            self.egui_renderer
                .render(&mut pass, &tris, &screen_descriptor);
        }

        for id in &textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        textures_delta.clear();

        self.queue.submit(
            user_cmd_buffers
                .into_iter()
                .chain(std::iter::once(encoder.finish())),
        );
        self.queue.present(output_texture);

        Ok(())
    }
}

fn create_msaa_view(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    samples: u32,
) -> Option<wgpu::TextureView> {
    if samples <= 1 {
        return None;
    }
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Canvas MSAA Texture"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format: config.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    Some(tex.create_view(&wgpu::TextureViewDescriptor::default()))
}
