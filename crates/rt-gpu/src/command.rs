use crate::pipeline::{BindGroup, ComputePipeline};
use crate::{Buffer, Error};

/// A recorded compute pass. Commands are buffered here and replayed into a
/// real `wgpu` pass by `CommandEncoder::record_compute`, which keeps the
/// encoder and pass free of self-referential lifetimes.
pub struct ComputePass {
    label: Option<String>,
    commands: Vec<PassCommand>,
}

enum PassCommand {
    Pipeline(ComputePipeline),
    BindGroup(u32, BindGroup),
    Dispatch(u32, u32, u32),
}

impl ComputePass {
    pub(crate) fn new(label: Option<String>) -> Self {
        Self {
            label,
            commands: Vec::new(),
        }
    }

    pub fn set_pipeline(&mut self, pipeline: &ComputePipeline) {
        self.commands.push(PassCommand::Pipeline(pipeline.clone()));
    }

    pub fn set_bind_group(&mut self, index: u32, group: &BindGroup) {
        self.commands
            .push(PassCommand::BindGroup(index, group.clone()));
    }

    pub fn dispatch_workgroups(&mut self, x: u32, y: u32, z: u32) {
        self.commands.push(PassCommand::Dispatch(x, y, z));
    }
}

/// A command encoder. Fails once finished; `rt-core` never keeps a finished
/// handle.
pub struct CommandEncoder {
    inner: Option<wgpu::CommandEncoder>,
}

impl CommandEncoder {
    pub(crate) fn new(inner: wgpu::CommandEncoder) -> Self {
        Self { inner: Some(inner) }
    }

    pub fn begin_compute_pass(&self) -> ComputePass {
        ComputePass::new(None)
    }

    pub fn record_compute(&mut self, pass: ComputePass) -> Result<(), Error> {
        let inner = self.inner_mut()?;
        let descriptor = wgpu::ComputePassDescriptor {
            label: pass.label.as_deref(),
            timestamp_writes: None,
        };
        let mut encoder = inner.begin_compute_pass(&descriptor);
        for command in &pass.commands {
            match command {
                PassCommand::Pipeline(pipeline) => encoder.set_pipeline(&pipeline.inner),
                PassCommand::BindGroup(index, group) => {
                    encoder.set_bind_group(*index, &group.inner, &[])
                }
                PassCommand::Dispatch(x, y, z) => encoder.dispatch_workgroups(*x, *y, *z),
            }
        }
        Ok(())
    }

    pub fn copy_buffer_to_buffer(
        &mut self,
        source: &Buffer,
        source_offset: u64,
        destination: &Buffer,
        destination_offset: u64,
        size: u64,
    ) -> Result<(), Error> {
        if size == 0 {
            return Err(Error::Invalid("copy size must be non-zero".into()));
        }
        check_fits(source, source_offset, size)?;
        check_fits(destination, destination_offset, size)?;
        let inner = self.inner_mut()?;
        inner.copy_buffer_to_buffer(
            &source.inner,
            source_offset,
            &destination.inner,
            destination_offset,
            size,
        );
        Ok(())
    }

    /// `GPUCommandEncoder.clearBuffer`: zero `[offset, offset + size)`, or the
    /// rest of the buffer when `size` is `None`.
    pub fn clear_buffer(
        &mut self,
        buffer: &Buffer,
        offset: u64,
        size: Option<u64>,
    ) -> Result<(), Error> {
        if !buffer.has_usage(wgpu::BufferUsages::COPY_DST) {
            return Err(Error::Invalid("clearBuffer needs COPY_DST usage".into()));
        }
        let end = match size {
            Some(size) => offset.checked_add(size),
            None => Some(buffer.size()),
        }
        .filter(|end| offset <= *end && *end <= buffer.size())
        .ok_or_else(|| Error::Invalid("clearBuffer range exceeds the buffer".into()))?;
        let size = end - offset;
        if offset % 4 != 0 || size % 4 != 0 {
            return Err(Error::Invalid(
                "clearBuffer range must be 4-byte aligned".into(),
            ));
        }
        if size == 0 {
            return Ok(());
        }
        let inner = self.inner_mut()?;
        inner.clear_buffer(&buffer.inner, offset, Some(size));
        Ok(())
    }

    pub fn finish(mut self) -> Result<CommandBuffer, Error> {
        let inner = self
            .inner
            .take()
            .ok_or_else(|| Error::Invalid("command encoder already finished".into()))?;
        Ok(CommandBuffer {
            inner: inner.finish(),
        })
    }

    fn inner_mut(&mut self) -> Result<&mut wgpu::CommandEncoder, Error> {
        self.inner
            .as_mut()
            .ok_or_else(|| Error::Invalid("command encoder already finished".into()))
    }
}

/// A finished, submittable command buffer. Cloning is not part of WebGPU, so
/// submission consumes the handle in `rt-core`.
pub struct CommandBuffer {
    pub(crate) inner: wgpu::CommandBuffer,
}

fn check_fits(buffer: &Buffer, offset: u64, size: u64) -> Result<(), Error> {
    let end = offset
        .checked_add(size)
        .ok_or_else(|| Error::Invalid("buffer range overflows".into()))?;
    if end > buffer.size() {
        return Err(Error::Invalid(format!(
            "range {offset}..{end} exceeds the {} byte buffer",
            buffer.size()
        )));
    }
    Ok(())
}
