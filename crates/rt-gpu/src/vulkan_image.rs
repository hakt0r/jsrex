use std::os::fd::{FromRawFd, OwnedFd};

use ash::vk;

use crate::texture::{usage, TextureDescriptor};
use crate::Error;

/// A linear, externally-exportable VkImage and its dedicated memory. wgpu
/// takes ownership of both once the image is wrapped with
/// `create_texture_from_hal`.
pub(crate) fn allocate(
    hal_device: &wgpu::hal::vulkan::Device,
    desc: &TextureDescriptor,
) -> Result<(vk::Image, vk::DeviceMemory, u64), Error> {
    let raw = hal_device.raw_device();
    let image = create_image(raw, desc)?;
    let result = bind_memory(raw, hal_device, image);
    match result {
        Ok((memory, stride)) => Ok((image, memory, stride)),
        Err(error) => {
            // SAFETY: the image is unbound; nothing else can reference it.
            unsafe { raw.destroy_image(image, None) };
            Err(error)
        }
    }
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
    let mut flags = vk::ImageUsageFlags::empty();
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
