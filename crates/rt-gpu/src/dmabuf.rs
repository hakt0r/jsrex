use ash::vk;

use crate::texture::{Texture, TextureDescriptor, TextureFormat};
use crate::vulkan_image;
use crate::{Device, Error};

/// A Linux dma-buf export of a texture. `format` is a DRM fourcc; the consumer
/// imports `(fd, width, height, stride, format)`.
#[derive(Debug)]
pub struct Dmabuf {
    pub fd: std::os::fd::OwnedFd,
    pub width: u32,
    pub height: u32,
    pub stride: u64,
    pub format: u32,
}

pub(crate) fn create(device: &Device, desc: &TextureDescriptor) -> Result<Texture, Error> {
    let hal_device = hal_device(&device.inner)?;
    let (image, memory, stride) = vulkan_image::allocate(&hal_device, desc)?;
    let hal_texture = unsafe {
        hal_device.texture_from_raw(
            image,
            &desc.to_hal(),
            None,
            wgpu::hal::vulkan::TextureMemory::Dedicated(memory),
        )
    };
    let descriptor = desc.to_wgpu();
    // SAFETY: `image` and `memory` were created on this device's raw VkDevice,
    // cleared to zero in TRANSFER_DST_OPTIMAL layout by `vulkan_image::allocate`,
    // and handed to wgpu wholesale; nothing else references them.
    let inner = unsafe {
        device
            .inner
            .create_texture_from_hal::<wgpu::hal::vulkan::Api>(
                hal_texture,
                &descriptor,
                wgpu::TextureUses::COPY_DST,
                true,
            )
    };
    Ok(Texture {
        inner,
        device: device.inner.clone(),
        width: desc.width,
        height: desc.height,
        format: desc.format,
        stride,
        external: true,
    })
}

pub(crate) fn export(texture: &Texture) -> Result<Dmabuf, Error> {
    if !texture.external {
        return Err(Error::Dmabuf(
            "the texture was not allocated for export (dma-buf needs the Vulkan backend)".into(),
        ));
    }
    let hal_device = hal_device(&texture.device)?;
    let hal_texture = hal_texture(texture)?;
    let memory = dedicated_memory(&hal_texture)?;
    let fd = vulkan_image::memory_fd(&hal_device, memory)?;
    Ok(Dmabuf {
        fd,
        width: texture.width,
        height: texture.height,
        stride: texture.stride,
        format: texture.format.fourcc(),
    })
}

fn dedicated_memory(texture: &wgpu::hal::vulkan::Texture) -> Result<vk::DeviceMemory, Error> {
    // SAFETY: the texture is alive for this borrow.
    match unsafe { texture.memory() } {
        wgpu::hal::vulkan::TextureMemory::Dedicated(memory) => Ok(*memory),
        _ => Err(Error::Dmabuf(
            "the texture memory is not a dedicated dma-buf allocation".into(),
        )),
    }
}

fn hal_device(
    inner: &wgpu::Device,
) -> Result<impl std::ops::Deref<Target = wgpu::hal::vulkan::Device> + '_, Error> {
    // SAFETY: the caller keeps `inner` alive; the guard only borrows it.
    unsafe { inner.as_hal::<wgpu::hal::vulkan::Api>() }
        .ok_or_else(|| Error::Dmabuf("the device is not on the Vulkan backend".into()))
}

fn hal_texture(
    texture: &Texture,
) -> Result<impl std::ops::Deref<Target = wgpu::hal::vulkan::Texture> + '_, Error> {
    // SAFETY: the texture is alive for this borrow.
    unsafe { texture.inner.as_hal::<wgpu::hal::vulkan::Api>() }
        .ok_or_else(|| Error::Dmabuf("the texture is not on the Vulkan backend".into()))
}

impl TextureFormat {
    pub(crate) fn vk(self) -> vk::Format {
        match self {
            Self::Bgra8Unorm => vk::Format::B8G8R8A8_UNORM,
            Self::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
        }
    }

    /// The DRM fourcc a DRI3 importer names: AR24 / AB24.
    pub(crate) fn fourcc(self) -> u32 {
        match self {
            Self::Bgra8Unorm => DRM_FORMAT_ARGB8888,
            Self::Rgba8Unorm => DRM_FORMAT_ABGR8888,
        }
    }
}

const DRM_FORMAT_ARGB8888: u32 = 0x3432_5241;
const DRM_FORMAT_ABGR8888: u32 = 0x3432_4241;
