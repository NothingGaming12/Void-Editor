//! GPU RGB → NV12 (BT.709, limited range) conversion with readback, for export.

pub struct Nv12Converter {
    layout: wgpu::BindGroupLayout,
    y: wgpu::RenderPipeline,
    uv: wgpu::RenderPipeline,
    targets: Option<Targets>,
}

struct Targets {
    width: u32,
    height: u32,
    y: wgpu::Texture,
    uv: wgpu::Texture,
    y_buf: wgpu::Buffer,
    uv_buf: wgpu::Buffer,
    y_stride: u32,
    uv_stride: u32,
}

impl Nv12Converter {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("rgb2nv12.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rgb2nv12"),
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
            label: Some("rgb2nv12"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, format: wgpu::TextureFormat| {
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
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            y: pipeline("fs_y", wgpu::TextureFormat::R8Unorm),
            uv: pipeline("fs_uv", wgpu::TextureFormat::Rg8Unorm),
            layout,
            targets: None,
        }
    }

    /// Convert `rgb` (the renderer's output texture) and read it back into `out`
    /// as tightly packed NV12: Y plane, then interleaved CbCr. The chroma
    /// plane is `ceil(w/2) x ceil(h/2)`, as FFmpeg's rawvideo NV12 expects, so
    /// an odd size still has the right layout (export rounds sizes to even
    /// before it gets here, see `void_engine::export::even_dim`).
    pub fn convert(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, rgb: &wgpu::Texture, out: &mut Vec<u8>) {
        let (w, h) = (rgb.width(), rgb.height());
        if self.targets.as_ref().is_none_or(|t| t.width != w || t.height != h) {
            self.targets = Some(Targets::new(device, w, h));
        }
        let t = self.targets.as_ref().unwrap();
        let view = rgb.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rgb2nv12"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rgb2nv12") });
        for (pipeline, target) in [(&self.y, &t.y), (&self.uv, &t.uv)] {
            let tv = target.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rgb2nv12"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &tv,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        for (tex, buf, stride, (tw, th)) in
            [(&t.y, &t.y_buf, t.y_stride, (w, h)), (&t.uv, &t.uv_buf, t.uv_stride, (w.div_ceil(2), h.div_ceil(2)))]
        {
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: Some(th),
                    },
                },
                wgpu::Extent3d { width: tw, height: th, depth_or_array_layers: 1 },
            );
        }
        queue.submit([enc.finish()]);
        let (ys, uvs) = (t.y_buf.slice(..), t.uv_buf.slice(..));
        ys.map_async(wgpu::MapMode::Read, |_| {});
        uvs.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        out.clear();
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        out.reserve((w * h + 2 * cw * ch) as usize);
        for (slice, stride, row_bytes, rows) in [(&ys, t.y_stride, w, h), (&uvs, t.uv_stride, 2 * cw, ch)] {
            let data = slice.get_mapped_range().expect("mapped");
            for r in 0..rows as usize {
                out.extend_from_slice(&data[r * stride as usize..][..row_bytes as usize]);
            }
        }
        t.y_buf.unmap();
        t.uv_buf.unmap();
    }
}

impl Targets {
    fn new(device: &wgpu::Device, w: u32, h: u32) -> Self {
        let tex = |label, w, h, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let align =
            |bytes: u32| bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let (y_stride, uv_stride) = (align(w), align(2 * cw));
        let buf = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        };
        Self {
            width: w,
            height: h,
            y: tex("nv12 y", w, h, wgpu::TextureFormat::R8Unorm),
            uv: tex("nv12 uv", cw, ch, wgpu::TextureFormat::Rg8Unorm),
            y_buf: buf("nv12 y readback", (y_stride * h) as u64),
            uv_buf: buf("nv12 uv readback", (uv_stride * ch) as u64),
            y_stride,
            uv_stride,
        }
    }
}
