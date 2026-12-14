// WebGPU device, queue and adapter objects, installed by `installWebGpu` in gpu.js.
function installGpuDevice(globalThis, ops, settled, define, helpers) {
  const { ERROR_FILTER, POWER_PREFERENCE, toBytes, toBindEntry, classes } = helpers
  const {
    GPUBuffer,
    GPUTexture,
    GPUTextureView,
    GPUShaderModule,
    GPUBindGroupLayout,
    GPUPipelineLayout,
    GPUBindGroup,
    GPUComputePipeline,
    GPUCommandBuffer,
    GPUComputePassEncoder,
    GPUCommandEncoder,
  } = classes

  class GPUQueue {
    constructor(device) {
      this._device = device
    }

    writeBuffer(buffer, bufferOffset, data) {
      const bytes = toBytes(data)
      ops.op_gpu_buffer_write(this._device._id, buffer._id, Number(bufferOffset), bytes)
    }

    // One mipped layer at the origin; `rowsPerImage` defaults to the region height, as WebGPU does.
    writeTexture(destination, data, layout, size) {
      const bytes = toBytes(data)
      ops.op_gpu_queue_write_texture(
        this._device._id,
        destination.texture._id,
        bytes,
        Number(layout.bytesPerRow ?? 0),
        Number(layout.rowsPerImage ?? size.height),
        Number(size.width),
        Number(size.height),
      )
    }

    submit(commandBuffers) {
      const ids = commandBuffers.map((commandBuffer) => commandBuffer._id)
      ops.op_gpu_queue_submit(this._device._id, ids)
    }

    onSubmittedWorkDone() {
      return settled(ops.op_gpu_queue_on_submitted_work_done(this._device._id))
    }
  }

  class GPUDevice {
    constructor(id) {
      this._id = id
      this.queue = new GPUQueue(this)
      // No swapchain and no external reset: a device is lost only when it is destroyed by its owner.
      this.lost = new Promise(() => {})
      this._listeners = new Map()
    }

    addEventListener(type, listener) {
      const list = this._listeners.get(type) ?? []
      list.push(listener)
      this._listeners.set(type, list)
    }

    removeEventListener(type, listener) {
      const list = this._listeners.get(type) ?? []
      this._listeners.set(
        type,
        list.filter((item) => item !== listener),
      )
    }

    dispatchEvent(event) {
      for (const listener of this._listeners.get(event?.type) ?? []) listener(event)
      return true
    }

    pushErrorScope(filter) {
      ops.op_gpu_device_push_error_scope(this._id, ERROR_FILTER[filter] ?? 0)
    }

    popErrorScope() {
      return settled(ops.op_gpu_device_pop_error_scope(this._id)).then((reply) => reply.error ?? null)
    }

    createBuffer({ size, usage, mappedAtCreation = false }) {
      const id = ops.op_gpu_create_buffer(this._id, Number(size), Number(usage), Boolean(mappedAtCreation))
      return new GPUBuffer(this, id, Number(size), Number(usage), Boolean(mappedAtCreation))
    }

    createTexture({ size, format, usage }) {
      const width = Number(size.width)
      const height = Number(size.height)
      const id = ops.op_gpu_create_texture(this._id, width, height, String(format), Number(usage))
      return new GPUTexture(this, id, width, height, String(format), Number(usage))
    }

    createShaderModule({ code }) {
      return new GPUShaderModule(ops.op_gpu_create_shader_module(this._id, String(code)))
    }

    createBindGroupLayout({ entries = [] }) {
      const input = entries.map((entry) => ({
        binding: entry.binding,
        visibility: entry.visibility,
        buffer: { type: entry.buffer?.type ?? 'uniform' },
      }))
      return new GPUBindGroupLayout(ops.op_gpu_create_bind_group_layout(this._id, input))
    }

    createPipelineLayout({ bindGroupLayouts = [] }) {
      const ids = bindGroupLayouts.map((layout) => layout._id)
      return new GPUPipelineLayout(ops.op_gpu_create_pipeline_layout(this._id, ids))
    }

    createComputePipeline({ layout, compute }) {
      const layoutId = layout === undefined || layout === 'auto' ? -1 : layout._id
      const id = ops.op_gpu_create_compute_pipeline(this._id, layoutId, compute.module._id, String(compute.entryPoint))
      return new GPUComputePipeline(id)
    }

    createComputePipelineAsync({ layout, compute }) {
      const layoutId = layout === undefined || layout === 'auto' ? -1 : layout._id
      return settled(
        ops.op_gpu_create_compute_pipeline_async(this._id, layoutId, compute.module._id, String(compute.entryPoint)),
      ).then((id) => new GPUComputePipeline(id))
    }

    createBindGroup({ layout, entries }) {
      const input = entries.map(toBindEntry)
      return new GPUBindGroup(ops.op_gpu_create_bind_group(this._id, layout._id, input))
    }

    createCommandEncoder() {
      return new GPUCommandEncoder(this, ops.op_gpu_create_command_encoder(this._id))
    }

    destroy() {
      ops.op_gpu_device_destroy(this._id)
    }
  }

  class GPUAdapter {
    constructor(id, info, limits, features) {
      this._id = id
      this.info = info
      this.limits = limits
      this.features = new Set(features)
    }

    requestDevice(options = {}) {
      const limits = options.requiredLimits ?? {}
      const features = [...(options.requiredFeatures ?? [])]
      return settled(ops.op_gpu_request_device(this._id, features, limits)).then((id) => {
        const device = new GPUDevice(id)
        device.limits = ops.op_gpu_device_limits(id)
        device.features = new Set(this.features)
        return device
      })
    }
  }

  const requestAdapter = async (options = {}) => {
    const power = POWER_PREFERENCE[options.powerPreference] ?? 0
    const reply = await ops.op_gpu_request_adapter(power)
    const id = reply?.adapter
    if (id === null || id === undefined) return null
    const { limits, features, ...info } = ops.op_gpu_adapter_info(id)
    return new GPUAdapter(id, info, limits, features)
  }

  // WebGPU reports device errors as DOMException subclasses; runtimes that construct them from a validation result
  // need the names to exist.
  class GPUValidationError extends Error {
    constructor(message) {
      super(message)
      this.name = 'GPUValidationError'
    }
  }
  class GPUOutOfMemoryError extends Error {
    constructor(message) {
      super(message)
      this.name = 'GPUOutOfMemoryError'
    }
  }
  class GPUInternalError extends Error {
    constructor(message) {
      super(message)
      this.name = 'GPUInternalError'
    }
  }

  define('GPUAdapter', GPUAdapter)
  define('GPUDevice', GPUDevice)
  define('GPUBuffer', GPUBuffer)
  define('GPUTexture', GPUTexture)
  define('GPUTextureView', GPUTextureView)
  define('GPUQueue', GPUQueue)
  define('GPUShaderModule', GPUShaderModule)
  define('GPUValidationError', GPUValidationError)
  define('GPUOutOfMemoryError', GPUOutOfMemoryError)
  define('GPUInternalError', GPUInternalError)
  define('GPUBindGroupLayout', GPUBindGroupLayout)
  define('GPUPipelineLayout', GPUPipelineLayout)
  define('GPUBindGroup', GPUBindGroup)
  define('GPUComputePipeline', GPUComputePipeline)
  define('GPUCommandEncoder', GPUCommandEncoder)
  define('GPUCommandBuffer', GPUCommandBuffer)
  define('GPUComputePassEncoder', GPUComputePassEncoder)

  if (globalThis.navigator !== undefined) globalThis.navigator.gpu = { requestAdapter }
}
