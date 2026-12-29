//! Frames that stay in the memory of the card and are shared with another process.

use std::ffi::CStr;
use std::os::fd::{AsRawFd, IntoRawFd, OwnedFd};
use std::slice;
use std::time::Duration;

use ash::{ext, khr, vk};

use image::RgbaImage;

use super::{DOWNLOAD, Gpu, Image, LAYERS, Route, TIMEOUT, extent, failed};
use crate::interpolate::Position;

pub const EXTENSIONS: &[*const std::ffi::c_char] = &[
    khr::external_memory_fd::NAME.as_ptr(),
    khr::external_semaphore_fd::NAME.as_ptr(),
    ext::external_memory_dma_buf::NAME.as_ptr(),
    ext::image_drm_format_modifier::NAME.as_ptr(),
    ext::queue_family_foreign::NAME.as_ptr(),
];
const NAMES: [&CStr; 5] = [
    khr::external_memory_fd::NAME,
    khr::external_semaphore_fd::NAME,
    ext::external_memory_dma_buf::NAME,
    ext::image_drm_format_modifier::NAME,
    ext::queue_family_foreign::NAME,
];
const FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
const HANDLE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;

fn has(instance: &ash::Instance, device: vk::PhysicalDevice, names: &[&CStr]) -> bool {
    // SAFETY: the device belongs to the instance.
    let found =
        unsafe { instance.enumerate_device_extension_properties(device) }.unwrap_or_default();
    names.iter().all(|name| {
        found
            .iter()
            .any(|extension| extension.extension_name_as_c_str() == Ok(name))
    })
}

pub fn supported(instance: &ash::Instance, device: vk::PhysicalDevice) -> bool {
    has(instance, device, &NAMES)
}

/// Whether the device is the card with this number, by any of its nodes.
pub fn is_card(
    instance: &ash::Instance,
    device: vk::PhysicalDevice,
    (major, minor): (i64, i64),
) -> bool {
    if !has(instance, device, &[ext::physical_device_drm::NAME]) {
        return false;
    }
    let mut nodes = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut nodes);
    // SAFETY: the device has the extension that defines the structure.
    unsafe { instance.get_physical_device_properties2(device, &mut properties) };
    (nodes.has_render == vk::TRUE && (nodes.render_major, nodes.render_minor) == (major, minor))
        || (nodes.has_primary == vk::TRUE
            && (nodes.primary_major, nodes.primary_minor) == (major, minor))
}

/// How the pixels of a shared frame are laid out in its memory.
#[derive(Clone, Copy)]
pub struct Layout {
    pub modifier: u64,
    pub offset: u64,
    pub stride: u64,
}

/// The images of a session: the frames that come and those that are made.
pub struct Shared {
    size: (u32, u32),
    inputs: Vec<Image>,
    outputs: Vec<Image>,
    arrived: vk::Semaphore,
}

impl Gpu {
    /// The layouts in which frames can be shared.
    pub fn modifiers(&self) -> Vec<u64> {
        if !self.sharing {
            return Vec::new();
        }
        let instance = &self.instance.raw;
        let needed = vk::FormatFeatureFlags::TRANSFER_SRC | vk::FormatFeatureFlags::TRANSFER_DST;
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
        let mut properties = vk::FormatProperties2::default().push_next(&mut list);
        // SAFETY: the first call tells how many there are and the second one fills them in.
        unsafe {
            instance.get_physical_device_format_properties2(self.card, FORMAT, &mut properties);
        }
        let count = list.drm_format_modifier_count as usize;
        let mut found = vec![vk::DrmFormatModifierPropertiesEXT::default(); count];
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default()
            .drm_format_modifier_properties(&mut found);
        let mut properties = vk::FormatProperties2::default().push_next(&mut list);
        // SAFETY: as above.
        unsafe {
            instance.get_physical_device_format_properties2(self.card, FORMAT, &mut properties);
        }
        found
            .iter()
            .filter(|found| {
                found.drm_format_modifier_plane_count == 1
                    && found.drm_format_modifier_tiling_features.contains(needed)
            })
            .map(|found| found.drm_format_modifier)
            .collect()
    }

    pub fn share(
        &mut self,
        size: (u32, u32),
        inputs: Vec<(OwnedFd, Layout)>,
        outputs: Vec<(OwnedFd, Layout)>,
    ) -> Result<Shared, String> {
        self.fit(size)?;
        let mut shared = Shared {
            size,
            inputs: Vec::new(),
            outputs: Vec::new(),
            arrived: vk::Semaphore::null(),
        };
        let result = self.open(&mut shared, inputs, outputs);
        if let Err(error) = result {
            self.unshare(shared);
            return Err(failed("shared memory")(error));
        }
        Ok(shared)
    }

    fn open(
        &self,
        shared: &mut Shared,
        inputs: Vec<(OwnedFd, Layout)>,
        outputs: Vec<(OwnedFd, Layout)>,
    ) -> Result<(), vk::Result> {
        // SAFETY: the structure is complete.
        shared.arrived = unsafe {
            self.device
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?
        };
        let copied = vk::ImageUsageFlags::TRANSFER_SRC;
        for (file, layout) in inputs {
            self.import(&mut shared.inputs, file, layout, shared.size, copied)?;
        }
        let written = vk::ImageUsageFlags::TRANSFER_DST;
        for (file, layout) in outputs {
            self.import(&mut shared.outputs, file, layout, shared.size, written)?;
        }
        Ok(())
    }

    fn import(
        &self,
        images: &mut Vec<Image>,
        file: OwnedFd,
        layout: Layout,
        size: (u32, u32),
        usage: vk::ImageUsageFlags,
    ) -> Result<(), vk::Result> {
        let planes = [vk::SubresourceLayout::default()
            .offset(layout.offset)
            .row_pitch(layout.stride)];
        let mut modifier = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
            .drm_format_modifier(layout.modifier)
            .plane_layouts(&planes);
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(HANDLE);
        let info = vk::ImageCreateInfo::default()
            .push_next(&mut external)
            .push_next(&mut modifier)
            .image_type(vk::ImageType::TYPE_2D)
            .format(FORMAT)
            .extent(extent(size))
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(usage);
        let memory = khr::external_memory_fd::Device::new(&self.instance.raw, &self.device);
        // SAFETY: each handle is stored as soon as it exists. The import takes the descriptor
        // only when it succeeds; until then `file` closes it.
        unsafe {
            let raw = self.device.create_image(&info, None)?;
            images.push(Image {
                raw,
                view: vk::ImageView::null(),
                memory: vk::DeviceMemory::null(),
            });
            let mut accepted = vk::MemoryFdPropertiesKHR::default();
            memory.get_memory_fd_properties(HANDLE, file.as_raw_fd(), &mut accepted)?;
            let needs = self.device.get_image_memory_requirements(raw);
            let types = needs.memory_type_bits & accepted.memory_type_bits;
            if types == 0 {
                return Err(vk::Result::ERROR_INVALID_EXTERNAL_HANDLE);
            }
            let mut own = vk::MemoryDedicatedAllocateInfo::default().image(raw);
            let mut import = vk::ImportMemoryFdInfoKHR::default()
                .handle_type(HANDLE)
                .fd(file.as_raw_fd());
            let info = vk::MemoryAllocateInfo::default()
                .push_next(&mut import)
                .push_next(&mut own)
                .allocation_size(needs.size)
                .memory_type_index(types.trailing_zeros());
            let allocated = self.device.allocate_memory(&info, None)?;
            let _ = file.into_raw_fd();
            if let Some(image) = images.last_mut() {
                image.memory = allocated;
            }
            self.device.bind_image_memory(raw, allocated, 0)
        }
    }

    /// Makes a frame between two of the shared ones, after `ready` if there is one, and returns
    /// once it is done. With `again`, the two are those of the time before.
    pub fn generate(
        &mut self,
        shared: &Shared,
        [previous, next, output]: [usize; 3],
        at: Position,
        again: bool,
        ready: Option<OwnedFd>,
    ) -> Result<Duration, String> {
        let (Some(previous), Some(next), Some(output)) = (
            shared.inputs.get(previous),
            shared.inputs.get(next),
            shared.outputs.get(output),
        ) else {
            return Err("unknown frame".into());
        };
        self.fit(shared.size)?;
        let again = again && self.known;
        self.known = false;
        let time = self
            .submit(shared.arrived, [previous, next, output], (at, again), ready)
            .map_err(failed("GPU"))?;
        self.known = true;
        self.past = true;
        Ok(time)
    }

    fn submit(
        &self,
        arrived: vk::Semaphore,
        images: [&Image; 3],
        (at, again): (Position, bool),
        ready: Option<OwnedFd>,
    ) -> Result<Duration, vk::Result> {
        let device = &self.device;
        let at = ((at.value() * 256.0).round() as i32).clamp(1, 255);
        // SAFETY: the fence of the previous use was waited for, and the import of the semaphore
        // takes the descriptor only when it succeeds.
        unsafe {
            self.record(at, Route::Shared(images), again)?;
            let waits = if let Some(ready) = ready {
                let info = vk::ImportSemaphoreFdInfoKHR::default()
                    .semaphore(arrived)
                    .flags(vk::SemaphoreImportFlags::TEMPORARY)
                    .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD)
                    .fd(ready.as_raw_fd());
                khr::external_semaphore_fd::Device::new(&self.instance.raw, device)
                    .import_semaphore_fd(&info)?;
                let _ = ready.into_raw_fd();
                slice::from_ref(&arrived)
            } else {
                &[]
            };
            let stages = [vk::PipelineStageFlags::TRANSFER];
            device.reset_fences(&[self.fence])?;
            let submit = vk::SubmitInfo::default()
                .command_buffers(slice::from_ref(&self.buffer))
                .wait_semaphores(waits)
                .wait_dst_stage_mask(&stages[..waits.len()]);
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
            Ok(Duration::from_nanos(nanoseconds as u64))
        }
    }

    /// Copies one of the frames that came to the memory of the processor.
    pub fn read(&self, shared: &Shared, index: usize) -> Result<RgbaImage, String> {
        let frame = shared.inputs.get(index).ok_or("unknown frame")?;
        self.copy_out(frame, shared.size).map_err(failed("copy"))
    }

    fn copy_out(&self, frame: &Image, size: (u32, u32)) -> Result<RgbaImage, vk::Result> {
        let device = &self.device;
        let surface = self.surfaces.first().ok_or(vk::Result::ERROR_UNKNOWN)?;
        let target = &surface.buffers[DOWNLOAD];
        let mut output = RgbaImage::new(size.0, size.1);
        let region = vk::BufferImageCopy::default()
            .image_subresource(LAYERS)
            .image_extent(extent(size));
        // SAFETY: nothing else runs, since every use of the command buffer is waited for, and the
        // buffer holds a frame of this size, which `fit` made for the session.
        unsafe {
            let begin = vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            device.begin_command_buffer(self.buffer, &begin)?;
            self.exchange(&[frame], vk::ImageLayout::GENERAL, true);
            device.cmd_copy_image_to_buffer(
                self.buffer,
                frame.raw,
                vk::ImageLayout::GENERAL,
                target.raw,
                &[region],
            );
            self.exchange(&[frame], vk::ImageLayout::GENERAL, false);
            self.barrier(
                (
                    vk::PipelineStageFlags::TRANSFER,
                    vk::AccessFlags::TRANSFER_WRITE,
                ),
                (vk::PipelineStageFlags::HOST, vk::AccessFlags::HOST_READ),
            );
            device.end_command_buffer(self.buffer)?;
            device.reset_fences(&[self.fence])?;
            let submit = vk::SubmitInfo::default().command_buffers(slice::from_ref(&self.buffer));
            device.queue_submit(self.queue, &[submit], self.fence)?;
            device.wait_for_fences(&[self.fence], true, TIMEOUT.as_nanos() as u64)?;
            let source = device
                .map_memory(
                    target.memory,
                    0,
                    vk::WHOLE_SIZE,
                    vk::MemoryMapFlags::empty(),
                )?
                .cast::<u8>();
            let bytes = output.len();
            output.copy_from_slice(slice::from_raw_parts(source, bytes));
            device.unmap_memory(target.memory);
        }
        Ok(output)
    }

    pub fn unshare(&self, shared: Shared) {
        // SAFETY: nothing runs after the wait, and the handles are not used again.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.device.destroy_semaphore(shared.arrived, None);
            for image in shared.inputs.into_iter().chain(shared.outputs) {
                self.device.destroy_image(image.raw, None);
                self.device.free_memory(image.memory, None);
            }
        }
    }
}
