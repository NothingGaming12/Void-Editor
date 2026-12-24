//! The Frutiger Aero look's material: a computed sky behind the interface and
//! shiny rounded surfaces over it (`gloss.wgsl`). The interface's paint pass
//! calls [`GlossRenderer::paint`] once per surface, in its own order.
//!
//! The sky depends on the window's size alone. It is drawn once per size into
//! a texture, so a still window costs one copy per frame.

use wgpu::util::DeviceExt;

/// One surface: straight (not premultiplied) 0 to 1 colours, lengths in
/// physical pixels. The layout matches `Surface` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Gloss {
    /// Left, top, right, bottom, window pixels.
    pub rect: [f32; 4],
    pub radius: f32,
    pub border_width: f32,
    pub opacity: f32,
    /// [`Gloss::SOLID`] or [`Gloss::LIGHT`].
    pub kind: f32,
    /// Colours at the top and bottom edge; alpha = how much of the sky they cover.
    pub top: [f32; 4],
    pub bottom: [f32; 4],
    pub border: [f32; 4],
    /// The highlight: strength, and the share of the height it covers.
    pub gloss: f32,
    pub gloss_to: f32,
    /// The bright line inside the border.
    pub rim: f32,
    /// Light pooled at the bottom.
    pub pool: f32,
    pub shadow: [f32; 4],
    pub shadow_soft: f32,
    pub shadow_y: f32,
    /// How far shade falls into a well (0 = not a well).
    pub well: f32,
    pub _pad: f32,
    /// Light following the pointer: x, y, strength, radius.
    pub pointer: [f32; 4],
}

impl Gloss {
    /// Covers what is under it; its alpha lets the (hazy) sky through.
    pub const SOLID: f32 = 0.0;
    /// Only light and colour on top of something already painted.
    pub const LIGHT: f32 = 1.0;
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    size: [f32; 2],
    ppp: f32,
    haze: f32,
}

/// Uniform offsets are aligned to at most this on every backend.
const STRIDE: u64 = 256;
/// The haze behind the panels is drawn this much smaller; scaled up it is soft.
const HAZE_SHARE: u32 = 24;

struct Sky {
    size: [u32; 2],
    sharp: wgpu::BindGroup,
    haze: wgpu::BindGroup,
}

/// Draws the sky and the surfaces.
pub struct GlossRenderer {
    format: wgpu::TextureFormat,
    globals: [wgpu::Buffer; 2],
    globals_groups: [wgpu::BindGroup; 2],
    texture_layout: wgpu::BindGroupLayout,
    surface_layout: wgpu::BindGroupLayout,
    surfaces: wgpu::Buffer,
    surfaces_group: wgpu::BindGroup,
    capacity: u64,
    staging: Vec<u8>,
    scene: wgpu::RenderPipeline,
    copy: wgpu::RenderPipeline,
    surface: wgpu::RenderPipeline,
    sky: Option<Sky>,
}

impl GlossRenderer {
    /// `format` is the window's. `Err` = the driver refused the shaders.
    pub fn try_new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self, String> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let made = Self::new(device, format);
        match pollster::block_on(scope.pop()) {
            Some(e) => Err(e.to_string()),
            None => Ok(made),
        }
    }

    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("gloss.wgsl"));
        let uniform = |dynamic, size: usize| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(size as u64),
            },
            count: None,
        };
        let bind_layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("gloss"), entries })
        };
        let globals_layout = bind_layout(&[
            uniform(false, size_of::<Globals>()),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ]);
        let texture_layout = bind_layout(&[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }]);
        let surface_layout = bind_layout(&[uniform(true, size_of::<Gloss>())]);
        let pipeline = |vs: &str, fs: &str, groups: &[Option<&wgpu::BindGroupLayout>], blend| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gloss"),
                bind_group_layouts: groups,
                immediate_size: 0,
            });
            let strip = vs == "vs_surface";
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: if strip {
                        wgpu::PrimitiveTopology::TriangleStrip
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let (g, t, s) = (Some(&globals_layout), Some(&texture_layout), Some(&surface_layout));
        let scene = pipeline("vs_full", "fs_scene", &[g], None);
        let copy = pipeline("vs_full", "fs_copy", &[g, t], None);
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let surface = pipeline("vs_surface", "fs_surface", &[g, t, s], over);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gloss"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let globals = [0, 1].map(|_| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("gloss globals"),
                contents: &[0; size_of::<Globals>()],
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        });
        let globals_groups = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gloss globals"),
                layout: &globals_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: globals[i].as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                ],
            })
        });
        let (surfaces, surfaces_group) = Self::surface_buffer(device, &surface_layout, 64);
        Self {
            format,
            globals,
            globals_groups,
            texture_layout,
            surface_layout,
            surfaces,
            surfaces_group,
            capacity: 64,
            staging: vec![],
            scene,
            copy,
            surface,
            sky: None,
        }
    }

    fn surface_buffer(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        capacity: u64,
    ) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gloss surfaces"),
            size: capacity * STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let binding =
            wgpu::BufferBinding { buffer: &buffer, offset: 0, size: wgpu::BufferSize::new(size_of::<Gloss>() as u64) };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gloss surfaces"),
            layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(binding) }],
        });
        (buffer, group)
    }

    /// Draw the sky for a window of `size` physical pixels if it changed.
    pub fn prepare_sky(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: [u32; 2], ppp: f32) {
        let size = size.map(|s| s.max(1));
        if self.sky.as_ref().is_some_and(|s| s.size == size) {
            return;
        }
        for (i, haze) in [0.0, 1.0].into_iter().enumerate() {
            let g = Globals { size: size.map(|s| s as f32), ppp, haze };
            queue.write_buffer(&self.globals[i], 0, bytemuck::bytes_of(&g));
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut draw = |i: usize, size: [u32; 2]| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("gloss sky"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            {
                let mut p = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("gloss sky"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                p.set_pipeline(&self.scene);
                p.set_bind_group(0, &self.globals_groups[i], &[]);
                p.draw(0..3, 0..1);
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gloss sky"),
                layout: &self.texture_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
            })
        };
        let sharp = draw(0, size);
        let haze = draw(1, size.map(|s| s.div_ceil(HAZE_SHARE)));
        queue.submit([encoder.finish()]);
        self.sky = Some(Sky { size, sharp, haze });
    }

    /// Hand over this frame's surfaces; [`Self::paint`] draws them by index.
    pub fn set_surfaces(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, surfaces: &[Gloss]) {
        if surfaces.is_empty() {
            return;
        }
        if surfaces.len() as u64 > self.capacity {
            self.capacity = (surfaces.len() as u64).next_power_of_two();
            (self.surfaces, self.surfaces_group) = Self::surface_buffer(device, &self.surface_layout, self.capacity);
        }
        self.staging.clear();
        self.staging.resize(surfaces.len() * STRIDE as usize, 0);
        for (slot, g) in self.staging.as_chunks_mut::<{ STRIDE as usize }>().0.iter_mut().zip(surfaces) {
            slot[..size_of::<Gloss>()].copy_from_slice(bytemuck::bytes_of(g));
        }
        queue.write_buffer(&self.surfaces, 0, &self.staging);
    }

    /// Draw the sky over the whole target. The viewport must be the window.
    pub fn paint_sky(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(sky) = &self.sky else { return };
        pass.set_pipeline(&self.copy);
        pass.set_bind_group(0, &self.globals_groups[0], &[]);
        pass.set_bind_group(1, &sky.sharp, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Draw surface `index`. The viewport must be the whole window.
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>, index: u32) {
        let Some(sky) = self.sky.as_ref().filter(|_| (index as u64) < self.capacity) else { return };
        pass.set_pipeline(&self.surface);
        pass.set_bind_group(0, &self.globals_groups[0], &[]);
        pass.set_bind_group(1, &sky.haze, &[]);
        pass.set_bind_group(2, &self.surfaces_group, &[index * STRIDE as u32]);
        pass.draw(0..4, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The driver takes the shaders (skipped without a GPU).
    #[test]
    fn shaders_compile() {
        let Some((device, _)) = crate::headless_device() else { return };
        GlossRenderer::try_new(&device, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    }

    /// The shader reads `Gloss` as nine `vec4f`; it must fit one uniform slot.
    #[test]
    fn surface_layout_matches_the_shader() {
        assert_eq!(size_of::<Gloss>(), 9 * 16);
        assert!(size_of::<Gloss>() as u64 <= STRIDE);
    }
}
