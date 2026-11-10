// Compute-only WebGPU, installed at boot by `engine/boot.rs` after `locks.js`.
// The native half is the `rt:gpu` module; when those ops are absent this
// fragment leaves `navigator.gpu` undefined rather than publishing a global
// that always rejects.
function installWebGpu(globalThis) {
  const ops = globalThis.Deno?.core?.ops
  if (typeof ops?.op_gpu_request_adapter !== 'function') return

  const settled = (value) => Promise.resolve(value)

  const BUFFER_USAGE = Object.freeze({
    MAP_READ: 1,
    MAP_WRITE: 2,
    COPY_SRC: 4,
    COPY_DST: 8,
    INDEX: 16,
    VERTEX: 32,
    UNIFORM: 64,
    STORAGE: 128,
    INDIRECT: 256,
    QUERY_RESOLVE: 512,
  })
  const SHADER_STAGE = Object.freeze({ VERTEX: 1, FRAGMENT: 2, COMPUTE: 4 })
  const MAP_MODE = Object.freeze({ READ: 1, WRITE: 2 })
  const ERROR_FILTER = Object.freeze({ validation: 1, 'out-of-memory': 2, internal: 3 })
  const TEXTURE_USAGE = Object.freeze({
    COPY_SRC: 1,
    COPY_DST: 2,
    TEXTURE_BINDING: 4,
    STORAGE_BINDING: 8,
    RENDER_ATTACHMENT: 16,
  })
  const POWER_PREFERENCE = { lowPower: 1, highPerformance: 2 }

  const define = (name, value) => {
    if (globalThis[name] === undefined) globalThis[name] = value
  }
  define('GPUBufferUsage', BUFFER_USAGE)
  define('GPUShaderStage', SHADER_STAGE)
  define('GPUMapMode', MAP_MODE)
  define('GPUTextureUsage', TEXTURE_USAGE)

  const toBytes = (data) => {
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
    if (data instanceof ArrayBuffer) return new Uint8Array(data)
    throw new TypeError('GPUQueue upload: expected an ArrayBuffer or an ArrayBufferView')
  }

  const restSize = (size) => (size === undefined ? -1 : Number(size))

  const map_succeeded = (buffer, writable) => () => {
    buffer._mapped = true
    buffer._writable = writable
    buffer._mapState = 'mapped'
  }

  const map_failed = (buffer) => (error) => {
    buffer._mapState = 'unmapped'
    throw error
  }

  const toBindEntry = (entry) => {
    const resource = entry.resource
    const view = resource instanceof GPUTextureView ? resource : resource?.texture_view
    if (view instanceof GPUTextureView) return { binding: entry.binding, resource: { textureView: view._id } }
    return {
      binding: entry.binding,
      resource: {
        buffer: resource.buffer._id,
        offset: Number(resource.offset ?? 0),
        size: resource.size === undefined ? undefined : Number(resource.size),
      },
    }
  }

  class GPUBuffer {
    constructor(device, id, size, usage, mapped = false) {
      this._device = device
      this._id = id
      this.size = size
      this.usage = usage
      this._mapped = mapped
      this._writable = mapped
      this._mapState = mapped ? 'mapped' : 'unmapped'
      this._pristine = mapped
      this._ranges = new Map()
    }

    get mapState() {
      return this._mapState
    }

    mapAsync(mode, offset = 0, size) {
      this._mapState = 'pending'
      this._pristine = false
      return settled(
        ops.op_gpu_buffer_map(this._device._id, this._id, Number(mode), Number(offset), restSize(size)),
      ).then(map_succeeded(this, Number(mode) === MAP_MODE.WRITE), map_failed(this))
    }

    // The same range always yields the same ArrayBuffer, as WebGPU promises, so a
    // consumer that probes one mapping repeatedly pays for the bytes once.
    getMappedRange(offset = 0, size) {
      if (!this._mapped) throw new Error('GPUBuffer.getMappedRange: the buffer is not mapped')
      const start = Number(offset)
      const end = size === undefined ? this.size : start + Number(size)
      const key = `${start}:${end}`
      const cached = this._ranges.get(key)
      if (cached !== undefined) return cached.buffer
      // A creation mapping starts zeroed, and reading those bytes back drags the
      // whole range through write-combined staging memory (tens of milliseconds
      // per megabyte on Vulkan). The zeros are already known; hand them out.
      const bytes =
        this._writable && this._pristine
          ? new Uint8Array(end - start)
          : ops.op_gpu_buffer_get_mapped_range(this._device._id, this._id, start, end - start)
      this._ranges.set(key, bytes)
      return bytes.buffer
    }

    unmap() {
      if (!this._mapped) return
      if (this._writable) write_ranges(this)
      ops.op_gpu_buffer_unmap(this._device._id, this._id)
      this._mapped = false
      this._writable = false
      this._pristine = false
      this._mapState = 'unmapped'
      this._ranges.clear()
    }

    destroy() {
      ops.op_gpu_buffer_destroy(this._id)
      this._mapped = false
      this._mapState = 'unmapped'
    }
  }

  const write_ranges = (buffer) => {
    for (const [key, bytes] of buffer._ranges) {
      const start = Number(key.split(':')[0])
      ops.op_gpu_buffer_write_mapped(buffer._device._id, buffer._id, start, bytes)
    }
  }

  class GPUTextureView {
    constructor(id) {
      this._id = id
    }
  }

  class GPUTexture {
    constructor(device, id, width, height, format, usage) {
      this._device = device
      this._id = id
      this.width = width
      this.height = height
      this.depthOrArrayLayers = 1
      this.format = format
      this.usage = usage
      this.mipLevelCount = 1
      this.sampleCount = 1
    }

    createView() {
      return new GPUTextureView(ops.op_gpu_texture_create_view(this._id))
    }

    exportDmabuf() {
      return ops.op_gpu_texture_export_dmabuf(this._id)
    }

    destroy() {
      ops.op_gpu_texture_destroy(this._id)
    }
  }

  class GPUShaderModule {
    constructor(id) {
      this._id = id
    }
  }

  class GPUBindGroupLayout {
    constructor(id) {
      this._id = id
    }
  }

  class GPUPipelineLayout {
    constructor(id) {
      this._id = id
    }
  }

  class GPUBindGroup {
    constructor(id) {
      this._id = id
    }
  }

  class GPUComputePipeline {
    constructor(id) {
      this._id = id
    }

    getBindGroupLayout(index) {
      return new GPUBindGroupLayout(ops.op_gpu_pipeline_get_bind_group_layout(this._id, Number(index)))
    }
  }

  class GPUCommandBuffer {
    constructor(id) {
      this._id = id
    }
  }

  class GPUComputePassEncoder {
    constructor(id) {
      this._id = id
      this._ended = false
    }

    setPipeline(pipeline) {
      ops.op_gpu_pass_set_pipeline(this._id, pipeline._id)
    }

    setBindGroup(index, bindGroup) {
      ops.op_gpu_pass_set_bind_group(this._id, Number(index), bindGroup._id)
    }

    dispatchWorkgroups(x, y = 1, z = 1) {
      ops.op_gpu_pass_dispatch(this._id, Number(x), Number(y), Number(z))
    }

    end() {
      ops.op_gpu_pass_end(this._id)
      this._ended = true
    }
  }

  class GPUCommandEncoder {
    constructor(device, id) {
      this._device = device
      this._id = id
      this._finished = false
    }

    beginComputePass() {
      return new GPUComputePassEncoder(ops.op_gpu_encoder_begin_compute_pass(this._id))
    }

    copyBufferToBuffer(source, sourceOffset, destination, destinationOffset, size) {
      ops.op_gpu_encoder_copy_buffer(
        this._id,
        source._id,
        Number(sourceOffset),
        destination._id,
        Number(destinationOffset),
        Number(size),
      )
    }

    clearBuffer(buffer, offset = 0, size) {
      ops.op_gpu_encoder_clear_buffer(this._id, buffer._id, Number(offset), restSize(size))
    }

    finish() {
      const id = ops.op_gpu_encoder_finish(this._id)
      this._finished = true
      return new GPUCommandBuffer(id)
    }
  }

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
installWebGpu(globalThis)
