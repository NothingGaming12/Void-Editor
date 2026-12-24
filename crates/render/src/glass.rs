//! Live glass for the interface (the "Liquid Glass" look). Nothing here is
//! used by the video picture or by export.
//!
//! Three things, all computed on the GPU while the window is open:
//!
//! 1. **Mood**: the preview picture shrunk to 32 x 18 colours and eased over
//!    time in two stages, so a cut or a scrub slides instead of jumping.
//! 2. **Field**: those colours spread over soft folds behind the whole
//!    window, with a mip pyramid as its blur. Redone only when
//!    [`GlassRenderer::update_field`] is called; everything else reuses it.
//! 3. **Surfaces**: each [`Glass`] is one quad that bends, blurs, tones and
//!    lights what is behind it: the field, or for menus and dialogs the
//!    interface itself ([`Behind::Interface`]).
//!
//! The lens part of the shader is adapted from rust-glass (MIT); see `glass.wgsl`.

use wgpu::util::DeviceExt;

/// Size of the mood textures.
const MOOD: [u32; 2] = [32, 18];
const HALF_FLOAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Levels of a blur pyramid (level 6 of a 1440p field is 20 x 11).
const LEVELS: u32 = 7;
/// Bytes between two surfaces' parameters (the largest alignment any backend asks for).
const STRIDE: u64 = 256;

/// One glass surface. Lengths and positions are physical pixels; colours are
/// display-referred RGB, 0 to 1. The layout is the shader's `Glass`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Glass {
    /// Left, top, right, bottom.
    pub rect: [f32; 4],
    pub radius: f32,
    /// Corner exponent: 2 = a circle, higher = a squarer, softer corner.
    pub power: f32,
    pub kind: f32,
    pub opacity: f32,
    /// How far the edge bends light inwards, and over what depth.
    pub bend: f32,
    pub bend_depth: f32,
    /// The thin opposite ring at the very rim.
    pub outer: f32,
    pub outer_depth: f32,
    pub dispersion: f32,
    pub blur: f32,
    pub saturation: f32,
    pub spill: f32,
    /// Luma range of the body: the ceiling keeps text on it readable.
    pub lo: f32,
    pub hi: f32,
    pub turn: f32,
    pub brighten: f32,
    /// Colour and amount.
    pub tint: [f32; 4],
    pub rim: f32,
    pub rim_width: f32,
    pub inner_shadow: f32,
    pub inner_glow: f32,
    pub shadow: f32,
    pub shadow_soft: f32,
    pub shadow_y: f32,
    pub shadow_spread: f32,
    pub shadow_rgb: [f32; 4],
    /// Light following the pointer: x, y, strength, radius.
    pub pointer: [f32; 4],
    /// A solid colour mixed into the body, and its amount (dense content).
    pub base: [f32; 4],
}

impl Glass {
    /// Bends and blurs what is behind it.
    pub const LENS: f32 = 0.0;
    /// Only light on top of something already painted.
    pub const OVERLAY: f32 = 1.0;
    /// Pressed into the surface under it.
    pub const WELL: f32 = 2.0;
}

impl Default for Glass {
    fn default() -> Self {
        let mut g: Self = bytemuck::Zeroable::zeroed();
        g.power = 2.0;
        g.opacity = 1.0;
        g.saturation = 1.0;
        g.hi = 1.0;
        g.rim_width = 1.0;
        g
    }
}

/// What a surface sees behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    /// The colour field.
    Field,
    /// The main window's interface, drawn into [`GlassRenderer::interface_target`].
    Interface,
}

/// Why this GPU can't draw the look (`Ok` = it can).
///
/// A software adapter could, but far too slowly for a smooth interface.
pub fn support(
    device_type: wgpu::DeviceType,
    half_float: wgpu::TextureFormatFeatures,
    target: wgpu::TextureFormat,
) -> Result<(), String> {
    use wgpu::{TextureFormatFeatureFlags as F, TextureUsages as U};
    if device_type == wgpu::DeviceType::Cpu {
        return Err("no graphics card is in use (software rendering)".into());
    }
    let usable = half_float.allowed_usages.contains(U::RENDER_ATTACHMENT | U::TEXTURE_BINDING)
        && half_float.flags.contains(F::FILTERABLE);
    if !usable {
        return Err("the graphics card or its driver can't draw to half-float textures".into());
    }
    if target.is_srgb() {
        return Err(format!("the window uses an unsupported colour format ({target:?})"));
    }
    Ok(())
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    size: [f32; 2],
    ppp: f32,
    phase: f32,
    k: f32,
    has_picture: f32,
    aspect: f32,
    _pad: f32,
}

/// A texture with its blur levels, and a bind group reading each level.
struct Pyramid {
    size: [u32; 2],
    levels: Vec<wgpu::TextureView>,
    read: Vec<wgpu::BindGroup>,
    all: wgpu::BindGroup,
}

pub struct GlassRenderer {
    target: wgpu::TextureFormat,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    textures: wgpu::BindGroupLayout,
    surface_layout: wgpu::BindGroupLayout,
    surfaces: wgpu::Buffer,
    surfaces_group: wgpu::BindGroup,
    capacity: u64,
    staging: Vec<u8>,
    mood_pipeline: wgpu::RenderPipeline,
    field_pipeline: wgpu::RenderPipeline,
    down_half: wgpu::RenderPipeline,
    down_target: wgpu::RenderPipeline,
    backdrop_pipeline: wgpu::RenderPipeline,
    glass_pipeline: wgpu::RenderPipeline,
    /// `[ping-pong][stage]`.
    mood: [[wgpu::TextureView; 2]; 2],
    mood_read: [wgpu::BindGroup; 2],
    mood_at: usize,
    mood_started: bool,
    blank: wgpu::TextureView,
    field: Option<Pyramid>,
    interface: Option<Pyramid>,
}

fn texture(
    device: &wgpu::Device,
    size: [u32; 2],
    levels: u32,
    format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn bind_textures(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    views: [&wgpu::TextureView; 3],
) -> wgpu::BindGroup {
    let entries: Vec<_> = views
        .iter()
        .enumerate()
        .map(|(i, v)| wgpu::BindGroupEntry { binding: i as u32, resource: wgpu::BindingResource::TextureView(v) })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("glass textures"), layout, entries: &entries })
}

fn pass<'a>(encoder: &'a mut wgpu::CommandEncoder, targets: &[&wgpu::TextureView]) -> wgpu::RenderPass<'a> {
    let attachments: Vec<_> = targets
        .iter()
        .map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })
        })
        .collect();
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("glass"),
        color_attachments: &attachments,
        ..Default::default()
    })
}

impl Pyramid {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        size: [u32; 2],
        format: wgpu::TextureFormat,
        label: &str,
    ) -> Self {
        let count = LEVELS.min(size[0].min(size[1]).max(1).ilog2() + 1);
        let tex = texture(device, size, count, format, label);
        let level = |i| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: i,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let levels: Vec<_> = (0..count).map(level).collect();
        let read = levels.iter().map(|v| bind_textures(device, layout, [v, v, v])).collect();
        let whole = tex.create_view(&Default::default());
        let all = bind_textures(device, layout, [&whole, &whole, &whole]);
        Self { size, levels, read, all }
    }

    /// Fill levels 1.. from level 0.
    fn blur(&self, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::RenderPipeline, globals: &wgpu::BindGroup) {
        for i in 1..self.levels.len() {
            let mut p = pass(encoder, &[&self.levels[i]]);
            p.set_pipeline(pipeline);
            p.set_bind_group(0, globals, &[]);
            p.set_bind_group(1, &self.read[i - 1], &[]);
            p.draw(0..3, 0..1);
        }
    }
}

impl GlassRenderer {
    /// [`Self::new`], or the driver's message if it refuses the shaders.
    pub fn try_new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Result<Self, String> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let made = Self::new(device, target);
        match pollster::block_on(scope.pop()) {
            Some(e) => Err(e.to_string()),
            None => Ok(made),
        }
    }

    /// `target` is the window's format (check [`support`] first).
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let uniform = |dynamic: bool, size: u64| wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass globals"),
            entries: &[
                uniform(false, size_of::<Globals>() as u64),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass textures"),
            entries: &[texture_entry(0), texture_entry(1), texture_entry(2)],
        });
        let surface_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glass surface"),
            entries: &[uniform(true, size_of::<Glass>() as u64)],
        });
        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("glass"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let full = layout(&[Some(&globals_layout), Some(&textures)]);
        let with_surface = layout(&[Some(&globals_layout), Some(&textures), Some(&surface_layout)]);
        let pipeline = |vs: &str, fs: &str, formats: &[wgpu::TextureFormat], blend, strip: bool| {
            let targets: Vec<_> = formats
                .iter()
                .map(|f| Some(wgpu::ColorTargetState { format: *f, blend, write_mask: wgpu::ColorWrites::ALL }))
                .collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(if strip { &with_surface } else { &full }),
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
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let premultiplied = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let globals = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("glass globals"),
            contents: &[0; size_of::<Globals>()],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glass"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass globals"),
            layout: &globals_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let view = |label| texture(device, MOOD, 1, HALF_FLOAT, label).create_view(&Default::default());
        let mood = [[view("mood a1"), view("mood a2")], [view("mood b1"), view("mood b2")]];
        // The field reads the second, smoother stage.
        let mood_read = [0, 1].map(|i| bind_textures(device, &textures, [&mood[i][1]; 3]));
        let blank = texture(device, [1, 1], 1, wgpu::TextureFormat::Rgba8Unorm, "glass blank");
        let (surfaces, surfaces_group) = Self::surface_buffer(device, &surface_layout, 64);
        Self {
            target,
            mood_pipeline: pipeline("vs_full", "fs_mood", &[HALF_FLOAT; 2], None, false),
            field_pipeline: pipeline("vs_full", "fs_field", &[HALF_FLOAT], None, false),
            down_half: pipeline("vs_full", "fs_down", &[HALF_FLOAT], None, false),
            down_target: pipeline("vs_full", "fs_down", &[target], None, false),
            backdrop_pipeline: pipeline("vs_full", "fs_backdrop", &[target], None, false),
            glass_pipeline: pipeline("vs_glass", "fs_glass", &[target], premultiplied, true),
            globals,
            globals_group,
            textures,
            surface_layout,
            surfaces,
            surfaces_group,
            capacity: 64,
            staging: vec![],
            mood,
            mood_read,
            mood_at: 0,
            mood_started: false,
            blank: blank.create_view(&Default::default()),
            field: None,
            interface: None,
        }
    }

    fn surface_buffer(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        capacity: u64,
    ) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass surfaces"),
            size: capacity * STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass surfaces"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<Glass>() as u64),
                }),
            }],
        });
        (buffer, group)
    }

    /// The size the field was last drawn for, in window pixels (`None` before the first).
    pub fn field_is_for(&self, size: [u32; 2]) -> bool {
        self.field.as_ref().is_some_and(|f| f.size == half(size))
    }

    /// Ease the mood towards `picture` (`None` = the built-in colours) by the
    /// share `k` per stage (1 = at once; the first call always is) and draw
    /// the field and its blur for a window of `size` physical pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn update_field(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        picture: Option<&wgpu::TextureView>,
        size: [u32; 2],
        ppp: f32,
        k: f32,
        phase: f32,
    ) {
        let k = if self.mood_started { k.clamp(0.0, 1.0) } else { 1.0 };
        self.mood_started = true;
        self.write_globals(queue, size, ppp, k, phase, picture.is_some());
        if !self.field_is_for(size) {
            self.field = Some(Pyramid::new(device, &self.textures, half(size), HALF_FLOAT, "glass field"));
        }
        let (from, to) = (self.mood_at, 1 - self.mood_at);
        let source = bind_textures(
            device,
            &self.textures,
            [picture.unwrap_or(&self.blank), &self.mood[from][0], &self.mood[from][1]],
        );
        {
            let mut p = pass(encoder, &[&self.mood[to][0], &self.mood[to][1]]);
            p.set_pipeline(&self.mood_pipeline);
            p.set_bind_group(0, &self.globals_group, &[]);
            p.set_bind_group(1, &source, &[]);
            p.draw(0..3, 0..1);
        }
        self.mood_at = to;
        let Some(field) = &self.field else { return };
        {
            let mut p = pass(encoder, &[&field.levels[0]]);
            p.set_pipeline(&self.field_pipeline);
            p.set_bind_group(0, &self.globals_group, &[]);
            p.set_bind_group(1, &self.mood_read[to], &[]);
            p.draw(0..3, 0..1);
        }
        field.blur(encoder, &self.down_half, &self.globals_group);
    }

    fn write_globals(&self, queue: &wgpu::Queue, size: [u32; 2], ppp: f32, k: f32, phase: f32, has_picture: bool) {
        let g = Globals {
            size: [size[0].max(1) as f32, size[1].max(1) as f32],
            ppp,
            phase,
            k,
            has_picture: has_picture as u8 as f32,
            aspect: size[0].max(1) as f32 / size[1].max(1) as f32,
            _pad: 0.0,
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
    }

    /// Hand over this frame's surfaces; [`Self::paint`] draws them by index.
    pub fn set_surfaces(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, surfaces: &[Glass]) {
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
            slot[..size_of::<Glass>()].copy_from_slice(bytemuck::bytes_of(g));
        }
        queue.write_buffer(&self.surfaces, 0, &self.staging);
    }

    /// Where to draw the interface for [`Behind::Interface`], at `size`
    /// (the window's size, in its format). Call [`Self::blur_interface`] after.
    pub fn interface_target(&mut self, device: &wgpu::Device, size: [u32; 2]) -> &wgpu::TextureView {
        if self.interface.as_ref().is_none_or(|i| i.size != size) {
            self.interface = None;
        }
        let (layout, format) = (&self.textures, self.target);
        &self.interface.get_or_insert_with(|| Pyramid::new(device, layout, size, format, "glass interface")).levels[0]
    }

    pub fn blur_interface(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(i) = &self.interface {
            i.blur(encoder, &self.down_target, &self.globals_group);
        }
    }

    /// Free the interface copy (no menu or dialog is open).
    pub fn drop_interface(&mut self) {
        self.interface = None;
    }

    /// Draw the field over the whole target. The viewport must be the window.
    pub fn paint_backdrop(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(field) = &self.field else { return };
        pass.set_pipeline(&self.backdrop_pipeline);
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_bind_group(1, &field.read[0], &[]);
        pass.draw(0..3, 0..1);
    }

    /// Draw surface `index`. The viewport must be the whole window.
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>, index: u32, behind: Behind) {
        let interface = self.interface.as_ref().filter(|_| behind == Behind::Interface);
        let Some(source) = interface.or(self.field.as_ref()) else { return };
        if index as u64 >= self.capacity {
            return;
        }
        pass.set_pipeline(&self.glass_pipeline);
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_bind_group(1, &source.all, &[]);
        pass.set_bind_group(2, &self.surfaces_group, &[index * STRIDE as u32]);
        pass.draw(0..4, 0..1);
    }
}

/// The field is drawn at half the window's size: it is soft everywhere.
fn half(size: [u32; 2]) -> [u32; 2] {
    size.map(|s| s.div_ceil(2).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader reads `Glass` as eleven `vec4f`; it must fit one uniform slot.
    #[test]
    fn surface_layout_matches_the_shader() {
        assert_eq!(size_of::<Glass>(), 11 * 16);
        assert!(size_of::<Glass>() as u64 <= STRIDE);
        assert_eq!(size_of::<Globals>(), 32);
    }

    #[test]
    fn support_says_why_not() {
        let good = wgpu::TextureFormatFeatures {
            allowed_usages: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            flags: wgpu::TextureFormatFeatureFlags::FILTERABLE,
        };
        let none = wgpu::TextureFormatFeatures {
            allowed_usages: wgpu::TextureUsages::empty(),
            flags: wgpu::TextureFormatFeatureFlags::empty(),
        };
        let unorm = wgpu::TextureFormat::Bgra8Unorm;
        assert!(support(wgpu::DeviceType::DiscreteGpu, good, unorm).is_ok());
        assert!(support(wgpu::DeviceType::Cpu, good, unorm).unwrap_err().contains("software"));
        assert!(support(wgpu::DeviceType::IntegratedGpu, none, unorm).unwrap_err().contains("half-float"));
        assert!(support(wgpu::DeviceType::DiscreteGpu, good, wgpu::TextureFormat::Bgra8UnormSrgb).is_err());
    }
}
