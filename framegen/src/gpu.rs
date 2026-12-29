use std::ffi::CStr;
use std::slice;
use std::time::Duration;

use ash::{Entry, vk};
use image::RgbaImage;

use crate::interpolate::{Position, same_size};
use crate::motion::{BLOCK, LEVELS, PROJECTED};

pub mod share;

/// Fields of vectors: from each real frame and of the generated one.
const FIELDS: u64 = 3;
const GENERATED: i32 = 2;
/// Positions of the real frames, from which the first two fields are searched.
const REAL: [i32; 2] = [0, 256];
/// Blocks of the projected level, in both real frames, that `landed` can tell apart.
const SOURCES: u64 = 1 << 18;
const TIMEOUT: Duration = Duration::from_millis(500);
const ENTRY_POINT: &CStr = c"main";
const RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};
const LAYERS: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
};

macro_rules! shaders {
    ($($variant:ident => $file:literal),* $(,)?) => {
        #[derive(Clone, Copy)]
        enum Shader { $($variant),* }

        const SHADERS: &[&[u8]] = &[
            $(include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".spv"))),*
        ];
    };
}

shaders! {
    Shrink => "shrink",
    Luma => "luma",
    Dim => "dim",
    Half => "half",
    Still => "still",
    Background => "background",
    Moving => "moving",
    Search => "search",
    Fill => "fill",
    Refine => "refine",
    Median => "median",
    Flat => "flat",
    Inherit => "inherit",
    Project => "project",
    Collect => "collect",
    Measure => "measure",
    Meeting => "meeting",
    Doubt => "doubt",
    Fade => "fade",
    Warp => "warp",
}

/// The steps that include `match.glsl`, for cards without wide enough subgroups.
const PORTABLE: [(Shader, &[u8]); 5] = [
    (
        Shader::Search,
        include_bytes!(concat!(env!("OUT_DIR"), "/search-portable.spv")),
    ),
    (
        Shader::Refine,
        include_bytes!(concat!(env!("OUT_DIR"), "/refine-portable.spv")),
    ),
    (
        Shader::Inherit,
        include_bytes!(concat!(env!("OUT_DIR"), "/inherit-portable.spv")),
    ),
    (
        Shader::Project,
        include_bytes!(concat!(env!("OUT_DIR"), "/project-portable.spv")),
    ),
    (
        Shader::Measure,
        include_bytes!(concat!(env!("OUT_DIR"), "/measure-portable.spv")),
    ),
];

/// Kind and number of the resources of each binding, in the order of `shaders/common.glsl`.
const BINDINGS: [(vk::DescriptorType, u32); 16] = [
    (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 2),
    (
        vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
        2 * LEVELS as u32,
    ),
    (vk::DescriptorType::STORAGE_IMAGE, 2 * LEVELS as u32),
    (vk::DescriptorType::STORAGE_IMAGE, 1),
    (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 1),
    (vk::DescriptorType::STORAGE_IMAGE, 1),
    (vk::DescriptorType::STORAGE_BUFFER, 1),
    (vk::DescriptorType::STORAGE_BUFFER, 1),
    (vk::DescriptorType::STORAGE_BUFFER, 1),
    (vk::DescriptorType::STORAGE_BUFFER, 1),
    (vk::DescriptorType::STORAGE_BUFFER, 1),
    (vk::DescriptorType::STORAGE_BUFFER, 1),
    (vk::DescriptorType::STORAGE_BUFFER, 1),
    (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 2),
    (vk::DescriptorType::STORAGE_IMAGE, 2),
    (vk::DescriptorType::COMBINED_IMAGE_SAMPLER, 1),
];

fn failed(what: &'static str) -> impl Fn(vk::Result) -> String {
    move |error| format!("{what}: {error}")
}

/// Owns the instance alone, so that it is destroyed even when no device works.
struct Instance {
    raw: ash::Instance,
    _entry: Entry,
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: the device, the only thing created from it, is destroyed before.
        unsafe { self.raw.destroy_instance(None) };
    }
}

struct Chosen {
    device: vk::PhysicalDevice,
    family: u32,
    /// Nanoseconds in a tick of the GPU clock.
    tick: f32,
    sharing: bool,
    portable: bool,
}

/// The Vulkan version of `warp::interpolate`.
pub struct Gpu {
    /// One for each search, in order.
    surfaces: Vec<Surface>,
    layout: vk::DescriptorSetLayout,
    pipeline_layout: vk::PipelineLayout,
    pipelines: Vec<vk::Pipeline>,
    descriptors: vk::DescriptorPool,
    sets: Vec<vk::DescriptorSet>,
    clamped: vk::Sampler,
    bordered: vk::Sampler,
    commands: vk::CommandPool,
    family: u32,
    buffer: vk::CommandBuffer,
    fence: vk::Fence,
    queries: vk::QueryPool,
    queue: vk::Queue,
    memory: vk::PhysicalDeviceMemoryProperties,
    largest: u32,
    scale: u32,
    light: bool,
    /// Whether blocks are compared without subgroups.
    portable: bool,
    /// The motion between the last two frames is still in the surfaces.
    known: bool,
    /// The motion of the pair of frames before is in the surfaces, to start from.
    past: bool,
    /// Whether frames can be shared with another process.
    sharing: bool,
    tick: f32,
    device: ash::Device,
    instance: Instance,
    card: vk::PhysicalDevice,
}

struct Image {
    raw: vk::Image,
    view: vk::ImageView,
    memory: vk::DeviceMemory,
}

struct Buffer {
    raw: vk::Buffer,
    memory: vk::DeviceMemory,
}

/// Everything whose size depends on the frame.
#[derive(Default)]
struct Surface {
    size: (u32, u32),
    /// Size of the copies that are compared: `size` times the scale.
    compared: (u32, u32),
    /// The two compared copies, the levels of each one, the result and the mask of what moves;
    /// then the two frames, unless their copies have the same size and take their place.
    images: Vec<Image>,
    /// The blocks, the vectors and the meetings, in the order of the bindings; then the two that
    /// the CPU reaches.
    buffers: Vec<Buffer>,
}

const RESULT: usize = 2 + 2 * LEVELS;
const MOVING: usize = RESULT + 1;
const FULL: usize = MOVING + 1;
/// Searches of one frame, at most.
const PASSES: usize = 3;

/// The sizes at which motion is searched, in hundredths, for a scale. A larger copy than the frame
/// was measured and finds nothing more; the average of searches at several sizes is better than
/// any of them, because their mistakes are in different places.
fn passes(scale: u32) -> &'static [u32] {
    match scale {
        ..=37 => &[25],
        38..=62 => &[50],
        63..=87 => &[75],
        88..=112 => &[100],
        113..=137 => &[50, 100],
        _ => &[50, 75, 100],
    }
}
const UPLOAD: usize = 7;
const DOWNLOAD: usize = 8;

impl Surface {
    fn scaled(&self) -> bool {
        self.compared != self.size
    }

    /// Where the first of the two frames is.
    fn frames(&self) -> usize {
        if self.scaled() { FULL } else { 0 }
    }
}

/// Where the frames come from and where the result goes.
#[derive(Clone, Copy)]
enum Route<'a> {
    /// The buffers that the CPU reaches.
    Memory,
    /// Images shared with another process: previous, next and result.
    Shared([&'a Image; 3]),
}

impl Gpu {
    /// Size at which motion is searched, in hundredths of the size of the frames. Above 100, the
    /// search is repeated at other sizes.
    pub fn set_scale(&mut self, percent: u32) {
        if passes(percent) != passes(self.scale) {
            self.release();
        }
        self.scale = percent;
    }

    /// The lighter search tries fewer motions: less work, a little less quality.
    pub fn set_light(&mut self, light: bool) -> Result<(), String> {
        if light == self.light {
            return Ok(());
        }
        self.light = light;
        // SAFETY: nothing runs after the wait, and the old steps are not used again.
        unsafe {
            let _ = self.device.device_wait_idle();
            for pipeline in self.pipelines.drain(..) {
                self.device.destroy_pipeline(pipeline, None);
            }
        }
        self.build().map_err(failed("setup"))
    }

    /// Checks that frames of this size fit and makes room for them.
    fn fit(&mut self, size: (u32, u32)) -> Result<(), String> {
        let blocks = |value: u32| u64::from(value.div_ceil(1 << PROJECTED).div_ceil(BLOCK as u32));
        if size.0.max(size.1) > self.largest || blocks(size.0) * blocks(size.1) * 2 > SOURCES {
            return Err(format!("{}x{} is too large for the GPU", size.0, size.1));
        }
        if self
            .surfaces
            .first()
            .is_none_or(|surface| surface.size != size)
        {
            self.release();
            for &percent in passes(self.scale) {
                if let Err(error) = self.add_surface(size, percent) {
                    // Half of the searches is not a smaller job, but a broken one.
                    self.release();
                    return Err(failed("memory")(error));
                }
            }
        }
        Ok(())
    }

    pub fn new() -> Result<Self, String> {
        Self::on(None)
    }

    /// On the card with this device number, or on the best one.
    pub fn on(card: Option<(i64, i64)>) -> Result<Self, String> {
        Self::create(card, false)
    }

    /// `portable` takes the way of cards with narrow subgroups on any of them.
    fn create(card: Option<(i64, i64)>, portable: bool) -> Result<Self, String> {
        // SAFETY: loads the system's Vulkan loader, which follows the Vulkan ABI.
        let entry = unsafe { Entry::load() }.map_err(|error| format!("no Vulkan: {error}"))?;
        let application = vk::ApplicationInfo::default()
            .application_name(c"lume-framegen")
            .api_version(vk::API_VERSION_1_3);
        let info = vk::InstanceCreateInfo::default().application_info(&application);
        // SAFETY: `info` only points to values that outlive the call.
        let raw = unsafe { entry.create_instance(&info, None) }.map_err(failed("Vulkan"))?;
        let instance = Instance { raw, _entry: entry };
        let chosen = choose(&instance.raw, card)?;
        let portable = portable || chosen.portable;

        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(chosen.family)
            .queue_priorities(&priorities)];
        let features = vk::PhysicalDeviceFeatures::default()
            .shader_storage_image_write_without_format(true)
            .shader_sampled_image_array_dynamic_indexing(true)
            .shader_storage_image_array_dynamic_indexing(true);
        let mut whole =
            vk::PhysicalDeviceVulkan13Features::default().compute_full_subgroups(!portable);
        let info = vk::DeviceCreateInfo::default()
            .push_next(&mut whole)
            .queue_create_infos(&queues)
            .enabled_extension_names(if chosen.sharing {
                share::EXTENSIONS
            } else {
                &[]
            })
            .enabled_features(&features);
        // SAFETY: `choose` checked the queue family and the features.
        let device = unsafe { instance.raw.create_device(chosen.device, &info, None) }
            .map_err(failed("device"))?;
        // SAFETY: the device was created with this queue, and the physical device is valid.
        let (queue, memory, properties) = unsafe {
            (
                device.get_device_queue(chosen.family, 0),
                instance
                    .raw
                    .get_physical_device_memory_properties(chosen.device),
                instance.raw.get_physical_device_properties(chosen.device),
            )
        };
        // Built before the rest, so that a failure half way destroys what already exists.
        let mut gpu = Self {
            surfaces: Vec::new(),
            layout: vk::DescriptorSetLayout::null(),
            pipeline_layout: vk::PipelineLayout::null(),
            pipelines: Vec::new(),
            descriptors: vk::DescriptorPool::null(),
            sets: Vec::new(),
            clamped: vk::Sampler::null(),
            bordered: vk::Sampler::null(),
            commands: vk::CommandPool::null(),
            family: chosen.family,
            sharing: chosen.sharing,
            buffer: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            queries: vk::QueryPool::null(),
            queue,
            memory,
            largest: properties.limits.max_image_dimension2_d,
            scale: 100,
            light: false,
            portable,
            known: false,
            past: false,
            tick: chosen.tick,
            device,
            card: chosen.device,
            instance,
        };
        gpu.prepare(chosen.family).map_err(failed("setup"))?;
        Ok(gpu)
    }

    /// Creates everything that does not depend on the size of the frames.
    fn prepare(&mut self, family: u32) -> Result<(), vk::Result> {
        let bindings: Vec<_> = BINDINGS
            .iter()
            .enumerate()
            .map(|(index, &(kind, count))| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(index as u32)
                    .descriptor_type(kind)
                    .descriptor_count(count)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            })
            .collect();
        let sizes: Vec<_> = BINDINGS
            .iter()
            .map(|&(kind, count)| {
                vk::DescriptorPoolSize::default()
                    .ty(kind)
                    .descriptor_count(count * PASSES as u32)
            })
            .collect();
        let constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(size_of::<[i32; 4]>() as u32)];
        let sampler = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR);
        let clamp = vk::SamplerAddressMode::CLAMP_TO_EDGE;
        let border = vk::SamplerAddressMode::CLAMP_TO_BORDER;
        let device = &self.device;

        // SAFETY: every structure only points to values that outlive its call, and every handle
        // was created just before from this device.
        unsafe {
            self.layout = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            self.pipeline_layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(slice::from_ref(&self.layout))
                    .push_constant_ranges(&constants),
                None,
            )?;
            self.descriptors = device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(PASSES as u32)
                    .pool_sizes(&sizes),
                None,
            )?;
            let layouts = [self.layout; PASSES];
            self.sets = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(self.descriptors)
                    .set_layouts(&layouts),
            )?;
            self.clamped = device
                .create_sampler(&sampler.address_mode_u(clamp).address_mode_v(clamp), None)?;
            // The default border is black: what is outside the frame does not count as moving.
            self.bordered = device
                .create_sampler(&sampler.address_mode_u(border).address_mode_v(border), None)?;
            self.commands = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
                    .queue_family_index(family),
                None,
            )?;
            self.buffer = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.commands)
                    .command_buffer_count(1),
            )?[0];
            self.fence = device.create_fence(&vk::FenceCreateInfo::default(), None)?;
            self.queries = device.create_query_pool(
                &vk::QueryPoolCreateInfo::default()
                    .query_type(vk::QueryType::TIMESTAMP)
                    .query_count(2),
                None,
            )?;
        }
        self.build()
    }

    /// Creates the steps, for the lighter search or for the whole one.
    fn build(&mut self) -> Result<(), vk::Result> {
        for (index, shader) in SHADERS.iter().enumerate() {
            let matching = PORTABLE
                .iter()
                .find(|(shader, _)| *shader as usize == index);
            let (shader, flags) = match matching {
                Some((_, portable)) if self.portable => (*portable, Default::default()),
                Some(_) => (
                    *shader,
                    vk::PipelineShaderStageCreateFlags::REQUIRE_FULL_SUBGROUPS,
                ),
                None => (*shader, Default::default()),
            };
            let pipeline = self.pipeline(shader, flags)?;
            self.pipelines.push(pipeline);
        }
        Ok(())
    }

    fn pipeline(
        &self,
        shader: &[u8],
        flags: vk::PipelineShaderStageCreateFlags,
    ) -> Result<vk::Pipeline, vk::Result> {
        let words: Vec<u32> = shader
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&bytes| u32::from_le_bytes(bytes))
            .collect();
        let light = u32::from(self.light).to_ne_bytes();
        let entries = [vk::SpecializationMapEntry::default().size(light.len())];
        let constants = vk::SpecializationInfo::default()
            .map_entries(&entries)
            .data(&light);
        let info = vk::ShaderModuleCreateInfo::default().code(&words);
        // SAFETY: the shader comes from glslc, uses the bindings of `layout` and declares `main`.
        unsafe {
            let module = self.device.create_shader_module(&info, None)?;
            // `match.glsl` counts on whole subgroups.
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .flags(flags)
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .specialization_info(&constants)
                .name(ENTRY_POINT);
            let info = vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(self.pipeline_layout);
            let created =
                self.device
                    .create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
            self.device.destroy_shader_module(module, None);
            created
                .map(|pipelines| pipelines[0])
                .map_err(|(_, error)| error)
        }
    }

    /// Creates the frame at `at`, and tells how long the GPU worked on it, copies not included.
    pub fn interpolate(
        &mut self,
        previous: &RgbaImage,
        next: &RgbaImage,
        at: Position,
    ) -> Result<(RgbaImage, Duration), String> {
        self.past = false;
        self.follow(previous, next, at)
    }

    /// The same, for frames that come after those of the last time: their motion helps to find this one.
    pub fn follow(
        &mut self,
        previous: &RgbaImage,
        next: &RgbaImage,
        at: Position,
    ) -> Result<(RgbaImage, Duration), String> {
        same_size(previous, next)?;
        if previous.is_empty() {
            return Ok((previous.clone(), Duration::ZERO));
        }
        let size = previous.dimensions();
        self.fit(size)?;
        self.run(Some([previous, next]), size, at)
            .map_err(failed("GPU"))
    }

    /// Another frame between the two of the last `interpolate`, whose motion is known.
    pub fn another(&mut self, at: Position) -> Result<(RgbaImage, Duration), String> {
        let size = self.surfaces.first().filter(|_| self.known);
        let size = size.ok_or("no frames before")?.size;
        self.run(None, size, at).map_err(failed("GPU"))
    }

    fn add_surface(&mut self, frame: (u32, u32), percent: u32) -> Result<(), vk::Result> {
        let scaled = |value: u32| {
            let value = u64::from(value) * u64::from(percent);
            (value.div_ceil(100) as u32).max(1)
        };
        let size = (scaled(frame.0), scaled(frame.1));
        // Stored first, so that `release` also finds what a failure half way leaves behind.
        self.surfaces.push(Surface::default());
        let levels = (0..2 * LEVELS).map(|index| {
            let reduced = |value: u32| value.div_ceil(1 << (index % LEVELS));
            (
                vk::Format::R8_UNORM,
                (reduced(size.0), reduced(size.1)),
                vk::ImageUsageFlags::STORAGE,
            )
        });
        let color = vk::Format::R8G8B8A8_UNORM;
        let output = vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::TRANSFER_SRC;
        let input = vk::ImageUsageFlags::TRANSFER_DST;
        let images = [(color, size, input | vk::ImageUsageFlags::STORAGE); 2]
            .into_iter()
            .chain(levels)
            .chain([
                (color, frame, output),
                (vk::Format::R8_UNORM, size, vk::ImageUsageFlags::STORAGE),
            ])
            .chain(
                [(color, frame, input); 2]
                    .into_iter()
                    .filter(|_| size != frame),
            );
        for (format, size, usage) in images {
            self.add_image(format, size, usage | vk::ImageUsageFlags::SAMPLED)?;
        }

        let grid = |level: usize| {
            let blocks = |value: u32| u64::from(value.div_ceil(1 << level).div_ceil(BLOCK as u32));
            blocks(size.0) * blocks(size.1)
        };
        let blocks = grid(0);
        let every_level = (0..LEVELS).map(grid).sum::<u64>();
        // The sizes of the structures in `shaders/common.glsl`.
        for bytes in [
            blocks * 12,
            every_level * FIELDS * 8,
            // Two fields of a reduced level fit too, even if it is as small as the full one.
            blocks * 2 * 16,
            blocks * 2 * 16,
            blocks * 24,
            12 + blocks * 4,
            blocks * 12,
        ] {
            self.add_buffer(
                bytes,
                vk::BufferUsageFlags::STORAGE_BUFFER,
                &[vk::MemoryPropertyFlags::DEVICE_LOCAL],
            )?;
        }
        let bytes = u64::from(frame.0) * u64::from(frame.1) * 4;
        let visible =
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let cached = visible | vk::MemoryPropertyFlags::HOST_CACHED;
        // The CPU gives the frames once and reads one result.
        let bytes = if self.surfaces.len() == 1 { bytes } else { 4 };
        self.add_buffer(bytes * 2, vk::BufferUsageFlags::TRANSFER_SRC, &[visible])?;
        self.add_buffer(
            bytes,
            vk::BufferUsageFlags::TRANSFER_DST,
            &[cached, visible],
        )?;
        if let Some(surface) = self.surfaces.last_mut() {
            surface.size = frame;
            surface.compared = size;
        }
        self.bind();
        Ok(())
    }

    fn allocate(
        &self,
        needs: vk::MemoryRequirements,
        wanted: &[vk::MemoryPropertyFlags],
    ) -> Result<vk::DeviceMemory, vk::Result> {
        let types = self.memory.memory_types_as_slice();
        let index = wanted
            .iter()
            .find_map(|&flags| {
                (0..types.len()).find(|&index| {
                    needs.memory_type_bits >> index & 1 == 1
                        && types[index].property_flags.contains(flags)
                })
            })
            .ok_or(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)?;
        let info = vk::MemoryAllocateInfo::default()
            .allocation_size(needs.size)
            .memory_type_index(index as u32);
        // SAFETY: the type exists and is one that the resource accepts.
        unsafe { self.device.allocate_memory(&info, None) }
    }

    fn add_image(
        &mut self,
        format: vk::Format,
        size: (u32, u32),
        usage: vk::ImageUsageFlags,
    ) -> Result<(), vk::Result> {
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(extent(size))
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .usage(usage);
        let Some(surface) = self.surfaces.last_mut() else {
            return Ok(());
        };
        // SAFETY: `choose` checked the formats; each handle is stored as soon as it exists, and
        // the memory is bound before the view is created.
        unsafe {
            surface.images.push(Image {
                raw: self.device.create_image(&info, None)?,
                view: vk::ImageView::null(),
                memory: vk::DeviceMemory::null(),
            });
        }
        let index = surface.images.len() - 1;
        let raw = surface.images[index].raw;
        // SAFETY: as above.
        unsafe {
            let needs = self.device.get_image_memory_requirements(raw);
            let memory = self.allocate(needs, &[vk::MemoryPropertyFlags::DEVICE_LOCAL])?;
            if let Some(surface) = self.surfaces.last_mut() {
                surface.images[index].memory = memory;
            }
            self.device.bind_image_memory(raw, memory, 0)?;
            let info = vk::ImageViewCreateInfo::default()
                .image(raw)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(format)
                .subresource_range(RANGE);
            let view = self.device.create_image_view(&info, None)?;
            if let Some(surface) = self.surfaces.last_mut() {
                surface.images[index].view = view;
            }
        }
        Ok(())
    }

    fn add_buffer(
        &mut self,
        bytes: u64,
        usage: vk::BufferUsageFlags,
        wanted: &[vk::MemoryPropertyFlags],
    ) -> Result<(), vk::Result> {
        let info = vk::BufferCreateInfo::default().size(bytes).usage(usage);
        // SAFETY: each handle is stored as soon as it exists.
        unsafe {
            let raw = self.device.create_buffer(&info, None)?;
            let needs = self.device.get_buffer_memory_requirements(raw);
            let memory = self.allocate(needs, wanted);
            if let Some(surface) = self.surfaces.last_mut() {
                surface.buffers.push(Buffer {
                    raw,
                    memory: memory.unwrap_or_default(),
                });
            }
            self.device.bind_buffer_memory(raw, memory?, 0)
        }
    }

    /// Points the descriptors to the resources of the surface.
    fn bind(&self) {
        let Some(surface) = self.surfaces.last() else {
            return;
        };
        let set = self.sets[self.surfaces.len() - 1];
        // What the search before this one made; the first one does not read it.
        let before = &self.surfaces[self.surfaces.len().saturating_sub(2)];
        let earlier = [vk::DescriptorImageInfo::default()
            .image_view(before.images[RESULT].view)
            .image_layout(vk::ImageLayout::GENERAL)
            .sampler(self.clamped)];
        let image = |index: usize, sampler: vk::Sampler| {
            vk::DescriptorImageInfo::default()
                .image_view(surface.images[index].view)
                .image_layout(vk::ImageLayout::GENERAL)
                .sampler(sampler)
        };
        let levels = |sampler| (2..RESULT).map(|index| image(index, sampler)).collect();
        let images: [Vec<_>; 6] = [
            vec![image(0, self.clamped), image(1, self.clamped)],
            levels(self.clamped),
            levels(vk::Sampler::null()),
            vec![image(RESULT, vk::Sampler::null())],
            vec![image(MOVING, self.bordered)],
            vec![image(MOVING, vk::Sampler::null())],
        ];
        let first = surface.frames();
        let full = [image(first, self.clamped), image(first + 1, self.clamped)];
        let copies = [0, 1].map(|index| image(index, vk::Sampler::null()));
        let buffers: Vec<_> = surface.buffers[..UPLOAD]
            .iter()
            .map(|buffer| {
                [vk::DescriptorBufferInfo::default()
                    .buffer(buffer.raw)
                    .range(vk::WHOLE_SIZE)]
            })
            .collect();
        let write = |index: usize| {
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(index as u32)
                .descriptor_type(BINDINGS[index].0)
        };
        let writes: Vec<_> = images
            .iter()
            .enumerate()
            .map(|(index, infos)| write(index).image_info(infos))
            .chain(
                buffers
                    .iter()
                    .enumerate()
                    .map(|(index, infos)| write(images.len() + index).buffer_info(infos)),
            )
            .chain([
                write(BINDINGS.len() - 3).image_info(&full),
                write(BINDINGS.len() - 2).image_info(&copies),
                write(BINDINGS.len() - 1).image_info(&earlier),
            ])
            .collect();
        // SAFETY: the GPU is idle, so nothing uses the set, and all the handles are valid.
        unsafe { self.device.update_descriptor_sets(&writes, &[]) };
    }

    /// Without frames, between those of the time before.
    fn run(
        &mut self,
        frames: Option<[&RgbaImage; 2]>,
        size: (u32, u32),
        at: Position,
    ) -> Result<(RgbaImage, Duration), vk::Result> {
        self.known &= frames.is_none();
        let Some(surface) = self.surfaces.first() else {
            return Err(vk::Result::ERROR_UNKNOWN);
        };
        let bytes = size.0 as usize * size.1 as usize * 4;
        let upload = surface.buffers[UPLOAD].memory;
        let download = surface.buffers[DOWNLOAD].memory;
        let device = &self.device;
        // SAFETY: the buffers hold two frames and one frame of `bytes` each, their memory is
        // coherent, and the fence guarantees that the GPU is done before the result is read.
        unsafe {
            if let Some(frames) = frames {
                let target = device
                    .map_memory(upload, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?
                    .cast::<u8>();
                for (index, frame) in frames.into_iter().enumerate() {
                    target
                        .add(index * bytes)
                        .copy_from_nonoverlapping(frame.as_ptr(), bytes);
                }
                device.unmap_memory(upload);
            }

            self.record(
                (at.value() * 256.0).round() as i32,
                Route::Memory,
                self.known,
            )?;
            device.reset_fences(&[self.fence])?;
            let submit = vk::SubmitInfo::default().command_buffers(slice::from_ref(&self.buffer));
            device.queue_submit(self.queue, &[submit], self.fence)?;
            device.wait_for_fences(&[self.fence], true, TIMEOUT.as_nanos() as u64)?;

            let mut ticks = [0u64; 2];
            device.get_query_pool_results(
                self.queries,
                0,
                &mut ticks,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
            )?;
            let nanoseconds = ticks[1].saturating_sub(ticks[0]) as f64 * f64::from(self.tick);

            let mut output = RgbaImage::new(size.0, size.1);
            let source = device
                .map_memory(download, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?
                .cast::<u8>();
            output.copy_from_slice(slice::from_raw_parts(source, bytes));
            device.unmap_memory(download);
            self.known = true;
            self.past = true;
            Ok((output, Duration::from_nanos(nanoseconds as u64)))
        }
    }

    /// With `again`, between the same two frames as the last time: they are not read, and their
    /// motion is not searched again.
    fn record(&self, at: i32, route: Route, again: bool) -> Result<(), vk::Result> {
        let device = &self.device;
        let commands = self.buffer;
        let (Some(first), Some(last)) = (self.surfaces.first(), self.surfaces.last()) else {
            return Err(vk::Result::ERROR_UNKNOWN);
        };
        let copy = |offset: usize| {
            vk::BufferImageCopy::default()
                .buffer_offset(offset as u64)
                .image_subresource(LAYERS)
                .image_extent(extent(first.size))
        };
        let frame = first.size.0 as usize * first.size.1 as usize * 4;
        let general = vk::ImageLayout::GENERAL;

        // SAFETY: the previous use of the command buffer has finished, all the handles belong to
        // this device, and a barrier separates each step from the one that reads its result.
        unsafe {
            device.begin_command_buffer(
                commands,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            device.cmd_reset_query_pool(commands, self.queries, 0, 2);
            let discard: Vec<_> = self
                .surfaces
                .iter()
                .filter(|_| !again)
                .flat_map(|surface| &surface.images)
                .map(|image| {
                    vk::ImageMemoryBarrier::default()
                        .dst_access_mask(
                            vk::AccessFlags::TRANSFER_WRITE | vk::AccessFlags::SHADER_WRITE,
                        )
                        .new_layout(general)
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .image(image.raw)
                        .subresource_range(RANGE)
                })
                .collect();
            device.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &discard,
            );
            let upload = first.buffers[UPLOAD].raw;
            if let Route::Shared([previous, next, result]) = route {
                if !again {
                    self.exchange(&[previous, next], general, true);
                }
                self.exchange(&[result], vk::ImageLayout::UNDEFINED, true);
            }
            for (index, surface) in self
                .surfaces
                .iter()
                .filter(|_| !again)
                .flat_map(|surface| [(0, surface), (1, surface)])
            {
                let image = &surface.images[surface.frames() + index];
                match route {
                    Route::Memory => device.cmd_copy_buffer_to_image(
                        commands,
                        upload,
                        image.raw,
                        general,
                        &[copy(index * frame)],
                    ),
                    Route::Shared(shared) => {
                        self.copy_image(shared[index], image, surface.size);
                    }
                }
            }
            self.barrier(
                (
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_WRITE,
                ),
                (
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::AccessFlags::SHADER_READ,
                ),
            );

            device.cmd_write_timestamp(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                self.queries,
                0,
            );
            for (pass, surface) in self.surfaces.iter().enumerate() {
                self.search(surface, pass, at, again);
            }
            device.cmd_write_timestamp(
                commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                self.queries,
                1,
            );

            self.barrier(
                (
                    vk::PipelineStageFlags::COMPUTE_SHADER,
                    vk::AccessFlags::SHADER_WRITE,
                ),
                (
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_READ,
                ),
            );
            if let Route::Shared([previous, next, result]) = route {
                self.copy_image(&last.images[RESULT], result, last.size);
                if !again {
                    self.exchange(&[previous, next], general, false);
                }
                self.exchange(&[result], general, false);
                return device.end_command_buffer(commands);
            }
            device.cmd_copy_image_to_buffer(
                commands,
                last.images[RESULT].raw,
                general,
                first.buffers[DOWNLOAD].raw,
                &[copy(0)],
            );
            self.barrier(
                (
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_WRITE,
                ),
                (vk::PipelineStageFlags::HOST, vk::AccessFlags::HOST_READ),
            );
            device.end_command_buffer(commands)
        }
    }

    /// Records one search of the motion and the frame made from it, averaged with the ones of the
    /// searches before.
    fn search(&self, surface: &Surface, pass: usize, at: i32, again: bool) {
        let full = surface.compared;
        let grid = |level: usize| {
            let groups = |value: u32| {
                value
                    .div_ceil(1 << level)
                    .div_ceil(BLOCK as u32)
                    .div_ceil(8)
            };
            (groups(full.0), groups(full.1))
        };
        // The shaders that include `match.glsl` do two blocks in each group, or 64.
        let pairs = |level: usize| {
            if self.portable {
                return grid(level);
            }
            let blocks = |value: u32| value.div_ceil(1 << level).div_ceil(BLOCK as u32);
            (blocks(full.0).div_ceil(2), blocks(full.1))
        };
        let pixels = |level: usize| {
            let groups = |value: u32| value.div_ceil(1 << level).div_ceil(8);
            (groups(full.0), groups(full.1))
        };
        // SAFETY: only called from `record`, where the command buffer is ready.
        unsafe {
            self.device.cmd_bind_descriptor_sets(
                self.buffer,
                vk::PipelineBindPoint::COMPUTE,
                self.pipeline_layout,
                0,
                &[self.sets[pass]],
                &[],
            );
            if again {
                // It also prepares the steps that add up, for each frame made.
                self.dispatch(Shader::Moving, at, 0, 0, pixels(0));
                self.finish_step();
            } else {
                self.find_motion(surface, at, (grid, pairs, pixels));
            }
            for field in 0..2 {
                self.dispatch(Shader::Project, at, PROJECTED, field, pairs(PROJECTED));
            }
            self.finish_step();
            for shader in [Shader::Collect, Shader::Fill] {
                self.dispatch(shader, at, PROJECTED, GENERATED, grid(PROJECTED));
                self.finish_step();
            }
            for level in (0..PROJECTED).rev() {
                self.dispatch(Shader::Refine, at, level, GENERATED, pairs(level));
                self.finish_step();
            }
            self.dispatch(Shader::Measure, at, 0, 0, pairs(0));
            self.finish_step();
            self.dispatch(Shader::Fill, at, 0, GENERATED, grid(0));
            self.finish_step();
            self.dispatch(Shader::Meeting, at, 0, 0, grid(0));
            self.dispatch(Shader::Doubt, at, 0, 0, grid(0));
            self.finish_step();
            self.dispatch(Shader::Fade, at, 0, 0, grid(0));
            self.finish_step();
            let whole = |value: u32| value.div_ceil(8);
            let groups = (whole(surface.size.0), whole(surface.size.1));
            self.dispatch(Shader::Warp, at, 0, pass as i32, groups);
            self.finish_step();
        }
    }

    /// Records the search of the motion between the two real frames. Nothing in it depends on where
    /// the new frame goes.
    fn find_motion(
        &self,
        surface: &Surface,
        at: i32,
        (grid, pairs, pixels): (
            impl Fn(usize) -> (u32, u32),
            impl Fn(usize) -> (u32, u32),
            impl Fn(usize) -> (u32, u32),
        ),
    ) {
        let smallest = LEVELS - 1;
        if surface.scaled() {
            for frame in 0..2 {
                self.dispatch(Shader::Shrink, at, 0, frame, pixels(0));
            }
            self.finish_step();
        }
        self.dispatch(Shader::Dim, at, 0, 0, (1, 1));
        self.finish_step();
        for frame in 0..2 {
            self.dispatch(Shader::Luma, at, 0, frame, pixels(0));
        }
        self.finish_step();
        for level in 1..LEVELS {
            for frame in 0..2 {
                self.dispatch(Shader::Half, at, level, frame, pixels(level));
            }
            self.finish_step();
        }
        self.dispatch(Shader::Still, at, 0, 0, pixels(0));
        self.finish_step();
        self.dispatch(Shader::Background, at, 0, 0, grid(0));
        self.finish_step();
        self.dispatch(Shader::Moving, at, 0, 0, pixels(0));
        for level in (PROJECTED..LEVELS).rev() {
            let search = if level == smallest {
                Shader::Search
            } else {
                Shader::Refine
            };
            for (shader, groups) in [(search, pairs(level)), (Shader::Median, grid(level))] {
                for (field, real) in (0..).zip(REAL) {
                    self.dispatch(shader, real, level, field, groups);
                }
                self.finish_step();
            }
        }
        // The lighter search leaves flat areas as they were found.
        let flat = [
            // One group is one block.
            (Shader::Flat, pixels(PROJECTED)),
            (Shader::Fill, grid(PROJECTED)),
            (Shader::Inherit, pairs(PROJECTED)),
        ];
        for (shader, groups) in flat.into_iter().filter(|_| !self.light) {
            for (field, real) in (0..).zip(REAL) {
                self.dispatch(shader, real, PROJECTED, field, groups);
            }
            self.finish_step();
        }
    }

    fn copy_image(&self, from: &Image, to: &Image, size: (u32, u32)) {
        let general = vk::ImageLayout::GENERAL;
        let region = vk::ImageCopy::default()
            .src_subresource(LAYERS)
            .dst_subresource(LAYERS)
            .extent(extent(size));
        // SAFETY: only called from `record`, with images of this size that are ready to be copied.
        unsafe {
            self.device
                .cmd_copy_image(self.buffer, from.raw, general, to.raw, general, &[region]);
        }
    }

    /// Takes shared images from the other process, or gives them back.
    fn exchange(&self, images: &[&Image], before: vk::ImageLayout, take: bool) {
        let (from, to) = if take {
            (vk::QUEUE_FAMILY_FOREIGN_EXT, self.family)
        } else {
            (self.family, vk::QUEUE_FAMILY_FOREIGN_EXT)
        };
        let used = vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE;
        let none = vk::AccessFlags::empty();
        let (source, target) = if take { (none, used) } else { (used, none) };
        let barriers: Vec<_> = images
            .iter()
            .map(|image| {
                vk::ImageMemoryBarrier::default()
                    .src_access_mask(source)
                    .dst_access_mask(target)
                    .old_layout(before)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .src_queue_family_index(from)
                    .dst_queue_family_index(to)
                    .image(image.raw)
                    .subresource_range(RANGE)
            })
            .collect();
        // SAFETY: only called from `record`, where the command buffer is ready.
        unsafe {
            self.device.cmd_pipeline_barrier(
                self.buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &barriers,
            );
        }
    }

    /// Records one step. The command buffer has to be recording, with the descriptors bound.
    fn dispatch(&self, shader: Shader, at: i32, level: usize, frame: i32, groups: (u32, u32)) {
        let constants: Vec<u8> = [at, level as i32, frame, i32::from(self.past)]
            .into_iter()
            .flat_map(i32::to_ne_bytes)
            .collect();
        // SAFETY: only called from `record`, where the command buffer is ready.
        unsafe {
            self.device.cmd_bind_pipeline(
                self.buffer,
                vk::PipelineBindPoint::COMPUTE,
                self.pipelines[shader as usize],
            );
            self.device.cmd_push_constants(
                self.buffer,
                self.pipeline_layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                &constants,
            );
            self.device.cmd_dispatch(self.buffer, groups.0, groups.1, 1);
        }
    }

    fn finish_step(&self) {
        let compute = vk::PipelineStageFlags::COMPUTE_SHADER;
        self.barrier(
            (compute, vk::AccessFlags::SHADER_WRITE),
            (
                compute,
                vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE,
            ),
        );
    }

    fn barrier(
        &self,
        before: (vk::PipelineStageFlags, vk::AccessFlags),
        after: (vk::PipelineStageFlags, vk::AccessFlags),
    ) {
        let barrier = vk::MemoryBarrier::default()
            .src_access_mask(before.1)
            .dst_access_mask(after.1);
        // SAFETY: only called from `record`, where the command buffer is ready.
        unsafe {
            self.device.cmd_pipeline_barrier(
                self.buffer,
                before.0,
                after.0,
                vk::DependencyFlags::empty(),
                &[barrier],
                &[],
                &[],
            );
        }
    }

    fn release(&mut self) {
        self.known = false;
        self.past = false;
        if self.surfaces.is_empty() {
            return;
        }
        let surfaces = std::mem::take(&mut self.surfaces);
        // SAFETY: nothing runs after the wait, and the handles are not used again. If the wait
        // fails the device is lost, and then destroying is allowed too.
        unsafe {
            let _ = self.device.device_wait_idle();
            for image in surfaces.iter().flat_map(|surface| &surface.images) {
                self.device.destroy_image_view(image.view, None);
                self.device.destroy_image(image.raw, None);
                self.device.free_memory(image.memory, None);
            }
            for buffer in surfaces.iter().flat_map(|surface| &surface.buffers) {
                self.device.destroy_buffer(buffer.raw, None);
                self.device.free_memory(buffer.memory, None);
            }
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        self.release();
        let device = &self.device;
        // SAFETY: `release` waited for the GPU; destroying a null handle does nothing.
        unsafe {
            for &pipeline in &self.pipelines {
                device.destroy_pipeline(pipeline, None);
            }
            device.destroy_query_pool(self.queries, None);
            device.destroy_fence(self.fence, None);
            device.destroy_command_pool(self.commands, None);
            device.destroy_sampler(self.clamped, None);
            device.destroy_sampler(self.bordered, None);
            device.destroy_descriptor_pool(self.descriptors, None);
            device.destroy_pipeline_layout(self.pipeline_layout, None);
            device.destroy_descriptor_set_layout(self.layout, None);
            device.destroy_device(None);
        }
    }
}

fn extent((width, height): (u32, u32)) -> vk::Extent3D {
    vk::Extent3D {
        width,
        height,
        depth: 1,
    }
}

/// Picks a real GPU that has everything the shaders use, a dedicated one if possible.
fn choose(instance: &ash::Instance, card: Option<(i64, i64)>) -> Result<Chosen, String> {
    // SAFETY: the instance is valid.
    let devices = unsafe { instance.enumerate_physical_devices() }.map_err(failed("GPU list"))?;
    devices
        .into_iter()
        .filter(|&device| card.is_none_or(|card| share::is_card(instance, device, card)))
        .filter_map(|device| {
            // SAFETY: the device was just listed by this instance.
            let (properties, features, families) = unsafe {
                (
                    instance.get_physical_device_properties(device),
                    instance.get_physical_device_features(device),
                    instance.get_physical_device_queue_family_properties(device),
                )
            };
            let rank = match properties.device_type {
                vk::PhysicalDeviceType::DISCRETE_GPU => 0,
                vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
                // One that runs on the CPU would be slower than the CPU version.
                _ => return None,
            };
            let supports = |format, needed| {
                // SAFETY: as above.
                let found =
                    unsafe { instance.get_physical_device_format_properties(device, format) };
                found.optimal_tiling_features.contains(needed)
            };
            let used = vk::FormatFeatureFlags::STORAGE_IMAGE
                | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR;
            let enough = properties.api_version >= vk::API_VERSION_1_3
                && features.shader_storage_image_write_without_format == vk::TRUE
                && features.shader_sampled_image_array_dynamic_indexing == vk::TRUE
                && features.shader_storage_image_array_dynamic_indexing == vk::TRUE
                && supports(vk::Format::R8_UNORM, used)
                && supports(vk::Format::R8G8B8A8_UNORM, used);
            if !enough {
                return None;
            }
            // A family without graphics works beside the game instead of waiting in its queue.
            let family = families
                .iter()
                .enumerate()
                .filter(|(_, family)| {
                    family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                        && family.timestamp_valid_bits > 0
                })
                .min_by_key(|(_, family)| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))?
                .0;
            let chosen = Chosen {
                device,
                family: family as u32,
                sharing: share::supported(instance, device),
                portable: !matches_blocks(instance, device),
                tick: properties.limits.timestamp_period,
            };
            Some((rank, chosen))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, chosen)| chosen)
        .ok_or_else(|| "no GPU with the needed features".into())
}

/// Whether the device can add up a block across 32 invocations, as `match.glsl` does.
/// It needs Vulkan 1.3.
fn matches_blocks(instance: &ash::Instance, device: vk::PhysicalDevice) -> bool {
    let mut groups = vk::PhysicalDeviceSubgroupProperties::default();
    let mut sizes = vk::PhysicalDeviceSubgroupSizeControlProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default()
        .push_next(&mut groups)
        .push_next(&mut sizes);
    let mut whole = vk::PhysicalDeviceVulkan13Features::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut whole);
    // SAFETY: the device belongs to the instance and has Vulkan 1.3, which defines the structures.
    unsafe {
        instance.get_physical_device_properties2(device, &mut properties);
        instance.get_physical_device_features2(device, &mut features);
    }
    sizes.min_subgroup_size >= 32
        && whole.compute_full_subgroups == vk::TRUE
        && groups
            .supported_operations
            .contains(vk::SubgroupFeatureFlags::CLUSTERED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interpolate::blend;
    use crate::quality;
    use crate::scene::Scene;
    use crate::warp;

    const SIZE: (u32, u32) = (640, 360);

    /// `None` on machines without a usable GPU, where these tests do nothing.
    fn gpu() -> Option<Gpu> {
        Gpu::new()
            .inspect_err(|error| eprintln!("skipped: {error}"))
            .ok()
    }

    #[test]
    fn is_as_good_as_the_cpu() {
        let Some(mut gpu) = gpu() else { return };
        for scene in Scene::ALL {
            for at in [0.25, 0.5] {
                let previous = scene.render(SIZE, 12.0, 0.0);
                let next = scene.render(SIZE, 12.0, 1.0);
                let reference = scene.render(SIZE, 12.0, at);
                let at = Position::new(at).unwrap();
                let (output, _) = gpu.interpolate(&previous, &next, at).unwrap();
                let cpu = warp::interpolate(&previous, &next, at).unwrap();
                let score = |image| quality::ssim(image, &reference).mean;
                let (gpu, cpu) = (score(&output), score(&cpu));
                assert!(
                    gpu > cpu - 0.007,
                    "{}: {gpu} on the GPU, {cpu} on the CPU",
                    scene.name()
                );
            }
        }
    }

    #[test]
    fn every_scale_finds_the_motion() {
        let Some(mut gpu) = gpu() else { return };
        let previous = Scene::Camera.render(SIZE, 12.0, 0.0);
        let next = Scene::Camera.render(SIZE, 12.0, 1.0);
        let reference = Scene::Camera.render(SIZE, 12.0, 0.5);
        let average = blend(&previous, &next, Position::MIDDLE).unwrap();
        let score = |image: &RgbaImage| quality::ssim(image, &reference).mean;
        let mut scores = Vec::new();
        for scale in [25, 50, 75, 100, 125, 150] {
            gpu.set_scale(scale);
            let (output, time) = gpu.interpolate(&previous, &next, Position::MIDDLE).unwrap();
            eprintln!("{scale}%: {:.4} in {time:?}", score(&output));
            assert!(score(&output) > score(&average) + 0.1, "{scale}%");
            scores.push(score(&output));
        }
        // Above 100% it takes longer, so it has to be better.
        assert!(scores[4] > scores[3] && scores[5] > scores[3], "{scores:?}");
    }

    #[test]
    fn the_lighter_search_still_finds_the_motion() {
        let Some(mut gpu) = gpu() else { return };
        gpu.set_light(true).unwrap();
        // There is no motion to find across a cut, which has a test of its own.
        let moving = |scene: &Scene| !matches!(scene, Scene::Cut);
        for scene in Scene::ALL.into_iter().filter(moving) {
            let [previous, next, reference] =
                [0.0, 1.0, 0.5].map(|at| scene.render(SIZE, 12.0, at));
            let (output, _) = gpu.interpolate(&previous, &next, Position::MIDDLE).unwrap();
            let average = blend(&previous, &next, Position::MIDDLE).unwrap();
            let score = |image| quality::ssim(image, &reference).mean;
            assert!(score(&output) > score(&average), "{}", scene.name());
            assert!(
                score(&output) > 0.93,
                "{}: {}",
                scene.name(),
                score(&output)
            );
        }
    }

    #[test]
    fn a_known_motion_gives_the_same_frame() {
        let Some(mut gpu) = gpu() else { return };
        let [previous, next] = [0.0, 1.0].map(|at| Scene::ALL[1].render(SIZE, 12.0, at));
        let [early, late] = [0.25, 0.75].map(|at| Position::new(at).unwrap());
        assert!(gpu.another(late).is_err());
        for (scale, light) in [(50, false), (100, true), (150, false)] {
            gpu.set_scale(scale);
            gpu.set_light(light).unwrap();
            let (whole, first) = gpu.interpolate(&previous, &next, late).unwrap();
            gpu.interpolate(&previous, &next, early).unwrap();
            let (again, second) = gpu.another(late).unwrap();
            eprintln!("{scale}%: {first:?}, then {second:?}");
            assert!(again == whole, "{scale}%");
        }
    }

    #[test]
    fn narrow_cards_find_the_same_motion() {
        let Some(mut wide) = gpu() else { return };
        let mut narrow = Gpu::create(None, true).unwrap();
        for scene in Scene::ALL {
            let [previous, next] = [0.0, 1.0].map(|at| scene.render(SIZE, 12.0, at));
            let (one, fast) = wide
                .interpolate(&previous, &next, Position::MIDDLE)
                .unwrap();
            let (other, slow) = narrow
                .interpolate(&previous, &next, Position::MIDDLE)
                .unwrap();
            eprintln!("{}: {fast:?}, portable {slow:?}", scene.name());
            assert!(quality::ssim(&one, &other).mean > 0.999, "{}", scene.name());
        }
    }

    #[test]
    fn equal_frames_stay_the_same() {
        let Some(mut gpu) = gpu() else { return };
        let image = Scene::Object.render(SIZE, 0.0, 0.0);
        let (output, _) = gpu.interpolate(&image, &image, Position::MIDDLE).unwrap();
        assert_eq!(output, image);
    }

    #[test]
    fn a_flash_becomes_the_average() {
        let Some(mut gpu) = gpu() else { return };
        let (white, scene) = crate::scene::flash(SIZE);
        let (output, _) = gpu.interpolate(&white, &scene, Position::MIDDLE).unwrap();
        let average = blend(&white, &scene, Position::MIDDLE).unwrap();
        assert!(quality::psnr(&output, &average) > 45.0);
    }

    #[test]
    fn a_cut_shows_the_nearest_frame() {
        let Some(mut gpu) = gpu() else { return };
        let [previous, next] = [0.0, 1.0].map(|at| Scene::Cut.render(SIZE, 12.0, at));
        for (at, shown) in [(0.25, &previous), (0.75, &next)] {
            let at = Position::new(at).unwrap();
            let (output, _) = gpu.interpolate(&previous, &next, at).unwrap();
            let score = quality::ssim(&output, shown).mean;
            assert!(score > 0.95, "{score} at {}", at.value());
        }
    }

    /// Only the frames of `follow` start from the motion before, which may be of something else.
    #[test]
    fn a_motion_before_helps_and_never_harms() {
        let Some(mut gpu) = gpu() else { return };
        gpu.set_scale(50);
        gpu.set_light(true).unwrap();
        let score = |image: &RgbaImage, exact: &RgbaImage| quality::ssim(image, exact).mean;
        for (before, least) in [(Scene::Camera, 0.02), (Scene::Object, -0.01)] {
            let frames = [-2.0, -1.0].map(|at| before.render(SIZE, 60.0, at));
            let [first, second, exact] =
                [0.0, 1.0, 0.5].map(|at| Scene::Camera.render(SIZE, 60.0, at));
            let (alone, _) = gpu.interpolate(&first, &second, Position::MIDDLE).unwrap();
            gpu.interpolate(&frames[0], &frames[1], Position::MIDDLE)
                .unwrap();
            gpu.follow(&frames[1], &first, Position::MIDDLE).unwrap();
            let (after, _) = gpu.follow(&first, &second, Position::MIDDLE).unwrap();
            let (alone, after) = (score(&alone, &exact), score(&after, &exact));
            eprintln!("{}: {alone}, then {after}", before.name());
            assert!(
                after > alone + least,
                "{}: {alone}, then {after}",
                before.name()
            );
        }
    }

    #[test]
    fn accepts_any_size() {
        let Some(mut gpu) = gpu() else { return };
        for size in [(0, 0), (1, 1), (7, 3), (129, 67), (8, 8)] {
            let previous = Scene::Camera.render(size, 5.0, 0.0);
            let next = Scene::Camera.render(size, 5.0, 1.0);
            let (output, _) = gpu.interpolate(&previous, &next, Position::MIDDLE).unwrap();
            assert_eq!(output.dimensions(), size);
        }
    }

    #[test]
    fn rejects_frames_larger_than_the_limit() {
        let Some(mut gpu) = gpu() else { return };
        let image = RgbaImage::new(gpu.largest + 1, 1);
        assert!(gpu.interpolate(&image, &image, Position::MIDDLE).is_err());
    }
}
