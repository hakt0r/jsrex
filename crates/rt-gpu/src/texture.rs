use crate::{Device, Error};

/// `GPUTextureUsage` bits, as WebGPU defines them.
pub mod usage {
    pub const COPY_SRC: u32 = 1;
    pub const COPY_DST: u32 = 2;
    pub const TEXTURE_BINDING: u32 = 4;
    pub const STORAGE_BINDING: u32 = 8;
    pub const RENDER_ATTACHMENT: u32 = 16;
}

/// The texture formats jsrex can export as a dma-buf: both map to an 8-bit
/// four-component DRM format, so the stride is the driver's row pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureFormat {
    Bgra8Unorm,
    Rgba8Unorm,
}

impl TextureFormat {
    pub fn from_name(name: &str) -> Result<Self, Error> {
        match name {
            "bgra8unorm" => Ok(Self::Bgra8Unorm),
            "rgba8unorm" => Ok(Self::Rgba8Unorm),
            other => Err(Error::Texture(format!(
                "unsupported texture format '{other}'"
            ))),
        }
    }

    pub(crate) fn to_wgpu(self) -> wgpu::TextureFormat {
        match self {
            Self::Bgra8Unorm => wgpu::TextureFormat::Bgra8Unorm,
            Self::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        }
    }
}

/// The `createTexture` subset jsrex supports. `usage` carries the raw
/// `GPUTextureUsage` bits.
#[derive(Clone, Copy, Debug)]
pub struct TextureDescriptor {
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
    pub usage: u32,
}

/// The `queue.writeTexture` subset jsrex supports: one mipped layer at the
/// origin, uploaded as tightly packed rows of `bytes_per_row` bytes.
#[derive(Clone, Copy, Debug)]
pub struct TextureUpload {
    pub bytes_per_row: u32,
    pub rows_per_image: u32,
    pub width: u32,
    pub height: u32,
}

/// A GPU texture. On the Vulkan backend the image is allocated with linear
/// tiling and external-memory export enabled, so [`Texture::export_dmabuf`]
/// hands out the image itself rather than a copy.
#[derive(Clone, Debug)]
pub struct Texture {
    pub(crate) inner: wgpu::Texture,
    pub(crate) device: wgpu::Device,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    pub(crate) stride: u64,
    pub(crate) external: bool,
}

impl Texture {
    pub fn create_view(&self) -> TextureView {
        let descriptor = wgpu::TextureViewDescriptor::default();
        TextureView {
            inner: self.inner.create_view(&descriptor),
        }
    }

    pub fn destroy(&self) {
        self.inner.destroy();
    }

    pub fn export_dmabuf(&self) -> Result<crate::Dmabuf, Error> {
        crate::dmabuf::export(self)
    }
}

impl TextureUpload {
    fn extent(self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        }
    }

    fn layout(self) -> wgpu::TexelCopyBufferLayout {
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(self.bytes_per_row),
            rows_per_image: Some(self.rows_per_image),
        }
    }

    fn validate(self, texture: &Texture, data: &[u8]) -> Result<(), Error> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::Texture("the upload region is empty".into()));
        }
        if self.width > texture.width || self.height > texture.height {
            return Err(Error::Texture(format!(
                "a {}x{} upload does not fit a {}x{} texture",
                self.width, self.height, texture.width, texture.height
            )));
        }
        if u64::from(self.bytes_per_row) < u64::from(self.width) * BYTES_PER_PIXEL {
            return Err(Error::Texture(format!(
                "bytes_per_row {} cannot hold {} pixels",
                self.bytes_per_row, self.width
            )));
        }
        if data.len() < self.required_bytes() {
            return Err(Error::Texture(format!(
                "{} bytes were offered, {} are needed",
                data.len(),
                self.required_bytes()
            )));
        }
        Ok(())
    }

    fn required_bytes(self) -> usize {
        let row = usize::try_from(self.bytes_per_row).unwrap_or(0);
        let rows = usize::try_from(self.height).unwrap_or(0);
        let tail = usize::try_from(self.width).unwrap_or(0) * BYTES_PER_PIXEL as usize;
        row.saturating_mul(rows.saturating_sub(1)) + tail
    }
}

impl Device {
    /// Allocate a texture. A Vulkan device allocates it as a linear,
    /// externally-exportable image; any other backend allocates a normal
    /// texture whose `export_dmabuf` reports why it cannot be exported.
    pub fn create_texture(&self, desc: &TextureDescriptor) -> Result<Texture, Error> {
        validate(desc)?;
        if self.vulkan() {
            return crate::dmabuf::create(self, desc);
        }
        Ok(self.create_plain_texture(desc))
    }

    /// Copy `data` into a `COPY_DST` texture. `wgpu` stages the upload, so the
    /// row pitch need not be 256-byte aligned.
    pub fn write_texture(
        &self,
        texture: &Texture,
        data: &[u8],
        upload: TextureUpload,
    ) -> Result<(), Error> {
        upload.validate(texture, data)?;
        let info = wgpu::TexelCopyTextureInfo {
            texture: &texture.inner,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        };
        self.queue
            .write_texture(info, data, upload.layout(), upload.extent());
        Ok(())
    }

    fn create_plain_texture(&self, desc: &TextureDescriptor) -> Texture {
        let descriptor = desc.to_wgpu();
        Texture {
            inner: self.inner.create_texture(&descriptor),
            device: self.inner.clone(),
            width: desc.width,
            height: desc.height,
            format: desc.format,
            stride: u64::from(desc.width) * BYTES_PER_PIXEL,
            external: false,
        }
    }

    pub(crate) fn vulkan(&self) -> bool {
        unsafe { self.inner.as_hal::<wgpu::hal::vulkan::Api>() }.is_some()
    }
}

impl TextureDescriptor {
    pub(crate) fn to_wgpu(self) -> wgpu::TextureDescriptor<'static> {
        wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format.to_wgpu(),
            usage: wgpu::TextureUsages::from_bits_truncate(self.usage),
            texture_binding_view_dimension: None,
            view_formats: &[],
        }
    }

    pub(crate) fn to_hal(self) -> wgpu::hal::TextureDescriptor<'static> {
        wgpu::hal::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format.to_wgpu(),
            usage: hal_usage(self.usage),
            memory_flags: wgpu::hal::MemoryFlags::empty(),
            texture_binding_view_dimension: None,
            view_formats: Vec::new(),
        }
    }
}

/// A view into a texture, the resource a bind group binds for a storage-texture
/// or sampled-texture binding.
#[derive(Clone, Debug)]
pub struct TextureView {
    pub(crate) inner: wgpu::TextureView,
}

fn validate(desc: &TextureDescriptor) -> Result<(), Error> {
    if desc.width == 0 || desc.height == 0 {
        return Err(Error::Texture("texture size must be non-zero".into()));
    }
    if desc.usage == 0 || desc.usage & !ALL_USAGE != 0 {
        return Err(Error::Texture(format!(
            "unsupported texture usage bits: {:#x}",
            desc.usage
        )));
    }
    Ok(())
}

fn hal_usage(usage: u32) -> wgpu::TextureUses {
    let mut uses = wgpu::TextureUses::empty();
    if usage & usage::COPY_SRC != 0 {
        uses |= wgpu::TextureUses::COPY_SRC;
    }
    if usage & usage::COPY_DST != 0 {
        uses |= wgpu::TextureUses::COPY_DST;
    }
    if usage & usage::TEXTURE_BINDING != 0 {
        uses |= wgpu::TextureUses::RESOURCE;
    }
    if usage & usage::STORAGE_BINDING != 0 {
        uses |= wgpu::TextureUses::STORAGE_READ_WRITE;
    }
    if usage & usage::RENDER_ATTACHMENT != 0 {
        uses |= wgpu::TextureUses::COLOR_TARGET;
    }
    uses
}

const BYTES_PER_PIXEL: u64 = 4;
const ALL_USAGE: u32 = usage::COPY_SRC
    | usage::COPY_DST
    | usage::TEXTURE_BINDING
    | usage::STORAGE_BINDING
    | usage::RENDER_ATTACHMENT;
