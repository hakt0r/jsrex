use std::os::fd::{FromRawFd, OwnedFd};

use ash::vk;

use crate::texture::{usage, TextureDescriptor};
use crate::Error;

pub(crate) fn export_supported(adapter: &wgpu::Adapter) -> bool {
    // SAFETY: the adapter is alive for this borrow and this crate requests Vulkan only.
    let Some(hal) = (unsafe { adapter.as_hal::<wgpu::hal::vulkan::Api>() }) else {
        return false;
    };
    let instance = hal.shared_instance().raw_instance();
    let mut external = vk::PhysicalDeviceExternalImageFormatInfo::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(vk::Format::B8G8R8A8_UNORM)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::LINEAR)
        .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC)
        .push_next(&mut external);
    let mut properties = vk::ExternalImageFormatProperties::default();
    let mut result = vk::ImageFormatProperties2::default().push_next(&mut properties);
    // SAFETY: the physical device belongs to the instance and all pointers live for the call.
    let ok = unsafe {
        instance.get_physical_device_image_format_properties2(hal.raw_physical_device(), &info, &mut result)
    };
    ok.is_ok()
        && properties
            .external_memory_properties
            .external_memory_features
            .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
}

/// A linear, externally-exportable VkImage and its dedicated memory. wgpu
/// takes ownership of both once the image is wrapped with
/// `create_texture_from_hal`.
pub(crate) fn allocate(
    hal_device: &wgpu::hal::vulkan::Device,
    desc: &TextureDescriptor,
) -> Result<(vk::Image, vk::DeviceMemory, u64), Error> {
    let raw = hal_device.raw_device();
    let image = create_image(raw, desc)?;
    let (memory, stride) = match bind_memory(raw, hal_device, image) {
        Ok(bound) => bound,
        Err(error) => {
            // SAFETY: the image is unbound; nothing else can reference it.
            unsafe { raw.destroy_image(image, None) };
            return Err(error);
        }
    };
    if let Err(error) = clear_image(hal_device, image) {
        // SAFETY: nothing else references the image or its dedicated memory.
        unsafe {
            raw.destroy_image(image, None);
            raw.free_memory(memory, None);
        }
        return Err(error);
    }
    Ok((image, memory, stride))
}

fn clear_image(hal_device: &wgpu::hal::vulkan::Device, image: vk::Image) -> Result<(), Error> {
    let raw = hal_device.raw_device();
    let pool = create_pool(raw, hal_device.queue_family_index())?;
    let command = allocate_command(raw, pool)?;
    let recorded = record_clear(raw, image, command);
    if let Err(error) = recorded {
        // SAFETY: no command was submitted; the pool owns the unsubmitted buffer.
        unsafe { raw.destroy_command_pool(pool, None) };
        return Err(error);
    }
    let done = submit_clear(raw, hal_device.raw_queue(), command);
    // SAFETY: the fence was waited on (or submission failed); no command is in flight.
    unsafe { raw.destroy_command_pool(pool, None) };
    done
}

pub(crate) fn memory_fd(
    hal_device: &wgpu::hal::vulkan::Device,
    memory: vk::DeviceMemory,
) -> Result<OwnedFd, Error> {
    let instance = hal_device.shared_instance().raw_instance();
    let external = ash::khr::external_memory_fd::Device::new(instance, hal_device.raw_device());
    let info = vk::MemoryGetFdInfoKHR::default()
        .memory(memory)
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    // SAFETY: `memory` was allocated with the DMA_BUF handle type on this device.
    let fd = unsafe { external.get_memory_fd(&info) }
        .map_err(|error| Error::Dmabuf(format!("vkGetMemoryFdKHR: {error}")))?;
    // SAFETY: Vulkan transfers ownership of the returned descriptor to the caller.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn create_image(raw: &ash::Device, desc: &TextureDescriptor) -> Result<vk::Image, Error> {
    let mut external = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(desc.format.vk())
        .extent(vk::Extent3D {
            width: desc.width,
            height: desc.height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::LINEAR)
        .usage(vk_usage(desc.usage))
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(&mut external);
    // SAFETY: `info` is fully initialized and every pointer in it lives for the call.
    unsafe { raw.create_image(&info, None) }
        .map_err(|error| Error::Dmabuf(format!("vkCreateImage: {error}")))
}

fn bind_memory(
    raw: &ash::Device,
    hal_device: &wgpu::hal::vulkan::Device,
    image: vk::Image,
) -> Result<(vk::DeviceMemory, u64), Error> {
    let stride = row_pitch(raw, image)?;
    // SAFETY: `image` was just created on `raw`.
    let requirements = unsafe { raw.get_image_memory_requirements(image) };
    let instance = hal_device.shared_instance().raw_instance();
    // SAFETY: `instance` owns `raw`'s physical device.
    let properties =
        unsafe { instance.get_physical_device_memory_properties(hal_device.raw_physical_device()) };
    let index = memory_type(requirements.memory_type_bits, &properties)?;
    let memory = allocate_memory(raw, image, requirements.size, index)?;
    // SAFETY: `memory` was allocated for this image's requirements and is bound at 0.
    match unsafe { raw.bind_image_memory(image, memory, 0) } {
        Ok(()) => Ok((memory, stride)),
        Err(error) => {
            // SAFETY: nothing else references the allocation.
            unsafe { raw.free_memory(memory, None) };
            Err(Error::Dmabuf(format!("vkBindImageMemory: {error}")))
        }
    }
}

fn allocate_memory(
    raw: &ash::Device,
    image: vk::Image,
    size: u64,
    index: u32,
) -> Result<vk::DeviceMemory, Error> {
    let mut export = vk::ExportMemoryAllocateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let info = vk::MemoryAllocateInfo::default()
        .allocation_size(size)
        .memory_type_index(index)
        .push_next(&mut export)
        .push_next(&mut dedicated);
    // SAFETY: `info` is fully initialized and the image is dedicated to this allocation.
    unsafe { raw.allocate_memory(&info, None) }
        .map_err(|error| Error::Dmabuf(format!("vkAllocateMemory(dma-buf): {error}")))
}

fn row_pitch(raw: &ash::Device, image: vk::Image) -> Result<u64, Error> {
    let subresource = vk::ImageSubresource {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: 0,
        array_layer: 0,
    };
    // SAFETY: the image is linear-tiled, so the driver reports a real row pitch.
    let layout = unsafe { raw.get_image_subresource_layout(image, subresource) };
    if layout.row_pitch == 0 {
        return Err(Error::Dmabuf("the driver reported a zero row pitch".into()));
    }
    Ok(layout.row_pitch as u64)
}

fn memory_type(bits: u32, properties: &vk::PhysicalDeviceMemoryProperties) -> Result<u32, Error> {
    // A dma-buf consumer may mmap the buffer, so prefer memory the CPU can map;
    // device-local host-visible is the best of both.
    let preferences = [
        vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE,
        vk::MemoryPropertyFlags::HOST_VISIBLE,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
        vk::MemoryPropertyFlags::empty(),
    ];
    for wanted in preferences {
        let found = (0..properties.memory_type_count)
            .filter(|index| bits & (1 << index) != 0)
            .find(|index| {
                let flags = properties.memory_types[*index as usize].property_flags;
                flags.contains(wanted)
            });
        if let Some(index) = found {
            return Ok(index);
        }
    }
    Err(Error::Dmabuf(
        "no memory type is compatible with the image".into(),
    ))
}

fn vk_usage(usage: u32) -> vk::ImageUsageFlags {
    let mut flags = vk::ImageUsageFlags::TRANSFER_DST;
    if usage & usage::COPY_SRC != 0 {
        flags |= vk::ImageUsageFlags::TRANSFER_SRC;
    }
    if usage & usage::COPY_DST != 0 {
        flags |= vk::ImageUsageFlags::TRANSFER_DST;
    }
    if usage & usage::TEXTURE_BINDING != 0 {
        flags |= vk::ImageUsageFlags::SAMPLED;
    }
    if usage & usage::STORAGE_BINDING != 0 {
        flags |= vk::ImageUsageFlags::STORAGE;
    }
    if usage & usage::RENDER_ATTACHMENT != 0 {
        flags |= vk::ImageUsageFlags::COLOR_ATTACHMENT;
    }
    flags
}

fn create_pool(raw: &ash::Device, family: u32) -> Result<vk::CommandPool, Error> {
    let info = vk::CommandPoolCreateInfo::default()
        .queue_family_index(family)
        .flags(vk::CommandPoolCreateFlags::TRANSIENT);
    // SAFETY: `info` is fully initialized and names a valid queue family.
    unsafe { raw.create_command_pool(&info, None) }
        .map_err(|error| Error::Dmabuf(format!("vkCreateCommandPool: {error}")))
}

fn allocate_command(raw: &ash::Device, pool: vk::CommandPool) -> Result<vk::CommandBuffer, Error> {
    let info = vk::CommandBufferAllocateInfo::default()
        .command_pool(pool)
        .level(vk::CommandBufferLevel::PRIMARY)
        .command_buffer_count(1);
    // SAFETY: `pool` is alive and `info` is fully initialized.
    let buffers = unsafe { raw.allocate_command_buffers(&info) }
        .map_err(|error| Error::Dmabuf(format!("vkAllocateCommandBuffers: {error}")))?;
    buffers
        .into_iter()
        .next()
        .ok_or_else(|| Error::Dmabuf("vkAllocateCommandBuffers returned no buffer".into()))
}

fn record_clear(raw: &ash::Device, image: vk::Image, command: vk::CommandBuffer) -> Result<(), Error> {
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let barrier = vk::ImageMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::empty())
        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .old_layout(vk::ImageLayout::UNDEFINED)
        .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(range);
    let begin = vk::CommandBufferBeginInfo::default()
        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
    // SAFETY: `command` is freshly allocated and `image` is owned by the caller.
    unsafe {
        raw.begin_command_buffer(command, &begin)
            .map_err(|error| Error::Dmabuf(format!("vkBeginCommandBuffer: {error}")))?;
        raw.cmd_pipeline_barrier(
            command,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
        let zero = vk::ClearColorValue {
            float32: [0.0, 0.0, 0.0, 0.0],
        };
        raw.cmd_clear_color_image(
            command,
            image,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &zero,
            &[range],
        );
        raw.end_command_buffer(command)
            .map_err(|error| Error::Dmabuf(format!("vkEndCommandBuffer: {error}")))?;
    }
    Ok(())
}

fn submit_clear(raw: &ash::Device, queue: vk::Queue, command: vk::CommandBuffer) -> Result<(), Error> {
    let fence_info = vk::FenceCreateInfo::default();
    // SAFETY: `fence_info` is fully initialized.
    let fence = unsafe { raw.create_fence(&fence_info, None) }
        .map_err(|error| Error::Dmabuf(format!("vkCreateFence: {error}")))?;
    let commands = [command];
    let submit = vk::SubmitInfo::default().command_buffers(&commands);
    // SAFETY: `queue` is the device's queue and `command` is recorded for it.
    let submitted = unsafe { raw.queue_submit(queue, &[submit], fence) };
    let waited = match submitted {
        Ok(()) => unsafe { raw.wait_for_fences(&[fence], true, u64::MAX) },
        Err(error) => Err(error),
    };
    // SAFETY: the submission completed or failed; the fence is no longer needed.
    unsafe { raw.destroy_fence(fence, None) };
    waited.map_err(|error| Error::Dmabuf(format!("vkQueueSubmit(clear): {error}")))
}
