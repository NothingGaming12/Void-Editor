//! Upload a YUV frame and convert it to an RGB output texture.

use crate::{ColorSpace, OUTPUT_FORMAT};
use wgpu::util::DeviceExt;

/// Memory layout of a 4:2:0 frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PixelLayout {
    /// Y plane + interleaved UV plane (what VAAPI hands us).
    Nv12,
    /// Separate Y, U, V planes (software decoders).
    Yuv420p,
}

/// A borrowed 8-bit 4:2:0 image in CPU memory.
pub struct YuvImage<'a> {
    pub width: u32,
    pub height: u32,
    pub layout: PixelLayout,
    /// `(data, stride)` per plane: 2 planes for NV12, 3 for YUV420P.
    pub planes: [(&'a [u8], usize); 3],
    pub color: ColorSpace,
}

struct Planes {
    width: u32,
    height: u32,
    layout: PixelLayout,
    y: wgpu::Texture,
    u: wgpu::Texture,
    v: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

/// Converts uploaded YUV frames into an sRGB output texture at the frame's size.
pub struct VideoRenderer {
    layout: wgpu::BindGroupLayout,
    nv12: wgpu::RenderPipeline,
    planar: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    color: Option<ColorSpace>,
    planes: Option<Planes>,
    output: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl VideoRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("yuv.wgsl"));
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("yuv"),
            entries: &[
                tex_entry(0),
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(OUTPUT_FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("yuv"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("yuv params"),
            contents: bytemuck::cast_slice(&ColorSpace::default().yuv_to_rgb_rows()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Self {
            nv12: pipeline("fs_nv12"),
            planar: pipeline("fs_planar"),
            layout,
            sampler,
            params,
            color: None,
            planes: None,
            output: None,
        }
    }

    /// The RGB output texture view, once a frame has been rendered.
    pub fn output_view(&self) -> Option<&wgpu::TextureView> {
        self.output.as_ref().map(|(_, v)| v)
    }

    pub fn output_size(&self) -> Option<[u32; 2]> {
        self.output.as_ref().map(|(t, _)| [t.width(), t.height()])
    }

    /// Upload `img` and convert it into the output texture. Returns `true` if the
    /// output texture was (re)created and must be re-registered with the UI.
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, img: &YuvImage) -> bool {
        if self.color != Some(img.color) {
            queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&img.color.yuv_to_rgb_rows()));
            self.color = Some(img.color);
        }
        let planes = match &self.planes {
            Some(p) if p.width == img.width && p.height == img.height && p.layout == img.layout => p,
            _ => {
                self.planes = Some(self.create_planes(device, img));
                self.planes.as_ref().unwrap()
            }
        };

        let (cw, ch) = (img.width.div_ceil(2), img.height.div_ceil(2));
        upload(queue, &planes.y, img.planes[0], img.width, img.height, 1);
        match img.layout {
            PixelLayout::Nv12 => upload(queue, &planes.u, img.planes[1], cw, ch, 2),
            PixelLayout::Yuv420p => {
                upload(queue, &planes.u, img.planes[1], cw, ch, 1);
                upload(queue, &planes.v, img.planes[2], cw, ch, 1);
            }
        }

        let recreated = self.output_size() != Some([img.width, img.height]);
        if recreated {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("video output"),
                size: wgpu::Extent3d { width: img.width, height: img.height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: OUTPUT_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            self.output = Some((tex, view));
        }

        let planes = self.planes.as_ref().unwrap();
        let (_, view) = self.output.as_ref().unwrap();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("yuv") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("yuv"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(match img.layout {
                PixelLayout::Nv12 => &self.nv12,
                PixelLayout::Yuv420p => &self.planar,
            });
            pass.set_bind_group(0, &planes.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
        recreated
    }

    fn create_planes(&self, device: &wgpu::Device, img: &YuvImage) -> Planes {
        let (cw, ch) = (img.width.div_ceil(2), img.height.div_ceil(2));
        let tex = |label, w, h, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let y = tex("y", img.width, img.height, wgpu::TextureFormat::R8Unorm);
        let (u, v) = match img.layout {
            PixelLayout::Nv12 => (tex("uv", cw, ch, wgpu::TextureFormat::Rg8Unorm), tex("unused", 1, 1, wgpu::TextureFormat::R8Unorm)),
            PixelLayout::Yuv420p => (tex("u", cw, ch, wgpu::TextureFormat::R8Unorm), tex("v", cw, ch, wgpu::TextureFormat::R8Unorm)),
        };
        let views = [&y, &u, &v].map(|t| t.create_view(&Default::default()));
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[2]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: self.params.as_entire_binding() },
            ],
        });
        Planes { width: img.width, height: img.height, layout: img.layout, y, u, v, bind_group }
    }
}

fn upload(queue: &wgpu::Queue, tex: &wgpu::Texture, (data, stride): (&[u8], usize), w: u32, h: u32, bpp: u32) {
    let needed = stride * (h as usize - 1) + (w * bpp) as usize;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &data[..needed],
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride as u32), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}
