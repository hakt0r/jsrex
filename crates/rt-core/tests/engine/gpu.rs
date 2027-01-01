//! End-to-end compute: a real WGSL shader doubles an `f32` array. The test
//! probes for an adapter first and reports a skip when the machine has none.

use super::support::run_with_modules;

const MODULES: &[(&str, &str)] = &[("rt-gpu", "rt:gpu"), ("rt-ffi", "rt:ffi")];
const NO_FEATURES: &[&str] = &[];

#[test]
fn a_compute_shader_doubles_an_f32_array() {
    run_with_modules("gpu-compute", COMPUTE_JS, MODULES, NO_FEATURES);
}

#[test]
fn an_advertised_feature_is_one_the_shader_compiler_can_honour() {
    run_with_modules("gpu-features", FEATURES_JS, MODULES, NO_FEATURES);
}

#[test]
fn a_command_encoder_clears_a_buffer_range() {
    run_with_modules("gpu-clear-buffer", CLEAR_BUFFER_JS, MODULES, NO_FEATURES);
}

const FEATURES_JS: &str = r#"
const adapter = await navigator.gpu.requestAdapter()
if (adapter === null) {
  console.log('jsrex gpu: no adapter available, skipping features test')
} else {
  eq(adapter.features.has('subgroups'), false, 'subgroups is not advertised while naga cannot compile the WGSL extension')
  const device = await adapter.requestDevice({ requiredFeatures: ['subgroups'] })
  eq(device.features instanceof Set, true, 'an unknown required feature does not break the device')
  device.destroy()
  console.log('jsrex gpu: features avoid the subgroup extension')
}
"#;

const CLEAR_BUFFER_JS: &str = r#"
const adapter = await navigator.gpu.requestAdapter()
if (adapter === null) {
  console.log('jsrex gpu: no adapter available, skipping clearBuffer test')
} else {
  const device = await adapter.requestDevice()
  const size = 8
  const source = device.createBuffer({ size, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.COPY_SRC })
  const readback = device.createBuffer({ size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST })
  device.queue.writeBuffer(source, 0, new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]))

  const encoder = device.createCommandEncoder()
  encoder.copyBufferToBuffer(source, 0, readback, 0, size)
  encoder.clearBuffer(readback, 4)
  device.queue.submit([encoder.finish()])

  await readback.mapAsync(GPUMapMode.READ)
  const out = new Uint8Array(readback.getMappedRange())
  eq(out[0], 1, 'the bytes before the cleared range are kept')
  eq(out[3], 4, 'the last byte before the cleared range is kept')
  eq(out[4], 0, 'the cleared range starts at the offset')
  eq(out[7], 0, 'the cleared range runs to the end of the buffer')

  readback.unmap()
  readback.destroy()
  source.destroy()
  device.destroy()
  console.log('jsrex gpu: clearBuffer zeroed the tail')
}
"#;

const COMPUTE_JS: &str = r#"
const adapter = await navigator.gpu.requestAdapter()
if (adapter === null) {
  console.log('jsrex gpu: no adapter available, skipping compute test')
} else {
  const device = await adapter.requestDevice()
  // WebGPU consumers read these before anything else; a missing field breaks them silently.
  console.log('jsrex gpu: limits', adapter.limits.maxBufferSize > 0, 'device limits', device.limits.maxBufferSize > 0)
  console.log('jsrex gpu: features', adapter.features instanceof Set, device.features instanceof Set)
  console.log('jsrex gpu: events', typeof device.addEventListener === 'function', typeof device.lost?.then === 'function')
  const code = `
@group(0) @binding(0) var<storage, read_write> data: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i < arrayLength(&data)) {
    data[i] = data[i] * 2.0;
  }
}
`
  const values = new Float32Array([1, 2, 3, 4])
  const bytes = new Uint8Array(values.buffer.slice(0))
  const size = bytes.byteLength
  const storage = device.createBuffer({
    size,
    usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
  })
  const readback = device.createBuffer({
    size,
    usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST,
  })

  device.queue.writeBuffer(storage, 0, bytes)
  const module = await device.createShaderModule({ code })
  const pipeline = await device.createComputePipeline({
    layout: 'auto',
    compute: { module, entryPoint: 'main' },
  })
  const layout = pipeline.getBindGroupLayout(0)
  const bindGroup = await device.createBindGroup({
    layout,
    entries: [{ binding: 0, resource: { buffer: storage } }],
  })

  const encoder = device.createCommandEncoder()
  const pass = encoder.beginComputePass()
  pass.setPipeline(pipeline)
  pass.setBindGroup(0, bindGroup)
  pass.dispatchWorkgroups(1)
  pass.end()
  encoder.copyBufferToBuffer(storage, 0, readback, 0, size)
  device.queue.submit([encoder.finish()])

  eq(storage.mapState, 'unmapped', 'a new buffer is unmapped')
  const mapping = readback.mapAsync(GPUMapMode.READ)
  eq(readback.mapState, 'pending', 'a queued map is pending')
  await mapping
  eq(readback.mapState, 'mapped', 'a finished map is mapped')
  const mapped = readback.getMappedRange()
  const out = new Float32Array(mapped)
  eq(out.length, 4, 'read back four floats')
  eq(out[0], 2, 'first value doubled')
  eq(out[1], 4, 'second value doubled')
  eq(out[2], 6, 'third value doubled')
  eq(out[3], 8, 'fourth value doubled')

  readback.unmap()
  eq(readback.mapState, 'unmapped', 'an unmapped buffer reports unmapped')
  readback.destroy()
  storage.destroy()
  device.destroy()
  console.log('jsrex gpu: compute doubled four values')
}
"#;

/// A write-mapped buffer is how inference runtimes upload weights: allocate,
/// write through `getMappedRange`, `unmap`, then use it. The mapped range is a
/// copy, so the write has to be flushed on unmap.
#[test]
fn a_mapped_at_creation_buffer_reaches_the_gpu() {
    run_with_modules("gpu-mapped", MAPPED_JS, MODULES, NO_FEATURES);
}

const MAPPED_JS: &str = r#"
const adapter = await navigator.gpu.requestAdapter()
if (adapter === null) {
  console.log('jsrex gpu: no adapter available, skipping mapped test')
} else {
  const device = await adapter.requestDevice()
  const size = 16
  const storage = device.createBuffer({
    size,
    usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
    mappedAtCreation: true,
  })
  new Uint8Array(storage.getMappedRange()).set([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16])
  storage.unmap()

  const readback = device.createBuffer({ size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST })
  const encoder = device.createCommandEncoder()
  encoder.copyBufferToBuffer(storage, 0, readback, 0, size)
  device.queue.submit([encoder.finish()])

  await readback.mapAsync(GPUMapMode.READ)
  const out = new Uint8Array(readback.getMappedRange())
  eq(out[0], 1, 'the first written byte survives')
  eq(out[15], 16, 'the last written byte survives')

  readback.unmap()
  readback.destroy()
  storage.destroy()
  device.destroy()
  console.log('jsrex gpu: mapped-at-creation upload reached the gpu')
}
"#;

/// A storage-texture compute pass writes a known colour, then the texture is
/// exported as a Linux dma-buf. The test maps the descriptor back and checks
/// the first pixel, so the export is proven end to end rather than just
/// structurally.
#[test]
fn a_storage_texture_exports_as_a_dmabuf() {
    run_with_modules("gpu-dmabuf", DMABUF_JS, MODULES, NO_FEATURES);
}

const DMABUF_JS: &str = r#"
import { dlopen, readMemory } from 'rt:ffi'

const adapter = await navigator.gpu.requestAdapter()
if (adapter === null || adapter.info.backend !== 'Vulkan' || adapter.info.dmabuf !== true) {
  console.log('jsrex gpu: no dma-buf capable Vulkan adapter available, skipping dma-buf test')
} else {
  const device = await adapter.requestDevice()
  const width = 64
  const height = 16
  const texture = device.createTexture({
    size: { width, height },
    format: 'bgra8unorm',
    usage: GPUTextureUsage.STORAGE_BINDING | GPUTextureUsage.COPY_SRC,
  })
  const view = texture.createView()
  eq(view instanceof GPUTextureView, true, 'createView returns a GPUTextureView')

  const code = `
@group(0) @binding(0) var tex: texture_storage_2d<bgra8unorm, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let size = textureDimensions(tex);
  if (id.x >= size.x || id.y >= size.y) { return; }
  textureStore(tex, vec2<i32>(id.xy), vec4<f32>(1.0, 0.0, 0.0, 1.0));
}
`
  const module = device.createShaderModule({ code })
  const pipeline = device.createComputePipeline({ layout: 'auto', compute: { module, entryPoint: 'main' } })
  const bindGroup = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [{ binding: 0, resource: view }],
  })

  const encoder = device.createCommandEncoder()
  const pass = encoder.beginComputePass()
  pass.setPipeline(pipeline)
  pass.setBindGroup(0, bindGroup)
  pass.dispatchWorkgroups(Math.ceil(width / 8), Math.ceil(height / 8))
  pass.end()
  device.queue.submit([encoder.finish()])
  await device.queue.onSubmittedWorkDone()

  const dmabuf = await texture.exportDmabuf()
  eq(dmabuf.width, width, 'exported width')
  eq(dmabuf.height, height, 'exported height')
  eq(dmabuf.format, 0x34325241, 'bgra8unorm exports as DRM_FORMAT_ARGB8888')
  ok(Number(dmabuf.stride) >= width * 4, 'stride covers one row')

  const libc = await dlopen('libc.so.6')
  const mmap = await libc.symbol('mmap', 'ptr(i64, i64, i32, i32, i32, i64)')
  const munmap = await libc.symbol('munmap', 'i32(ptr, i64)')
  const size = Number(dmabuf.stride) * height
  const ptr = await mmap.call(0n, BigInt(size), 1, 1, dmabuf.fd, 0n)
  const bytes = await readMemory(ptr, 16)
  eq(bytes[0], 0, 'the red pixel has no blue component stored')
  eq(bytes[1], 0, 'the red pixel has no green component stored')
  eq(bytes[2], 255, 'the red component reaches the exported buffer')
  eq(bytes[3], 255, 'the alpha component reaches the exported buffer')
  await munmap.call(ptr, BigInt(size))
  await libc.close()

  texture.destroy()
  device.destroy()
  console.log('jsrex gpu: storage texture exported as a dma-buf')
}
"#;

/// WebGPU constructors are synchronous: a runtime that returns promises here
/// silently breaks inference engines that pass the result straight into the
/// next call. Error scopes are how those engines probe for allocation failure.
#[test]
fn synchronous_construction_and_error_scopes_match_webgpu() {
    run_with_modules("gpu-sync", SYNC_JS, MODULES, NO_FEATURES);
}

const SYNC_JS: &str = r#"
const adapter = await navigator.gpu.requestAdapter()
if (adapter === null) {
  console.log('jsrex gpu: no adapter available, skipping sync test')
} else {
  const device = await adapter.requestDevice()
  const code = `
@group(0) @binding(0) var<storage, read_write> data: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  data[id.x] = data[id.x] + 1.0;
}
`
  const size = 16
  const storage = device.createBuffer({
    size,
    usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
  })
  const readback = device.createBuffer({ size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST })
  device.queue.writeBuffer(storage, 0, new Uint8Array(16))

  const module = device.createShaderModule({ code })
  const pipeline = device.createComputePipeline({ layout: 'auto', compute: { module, entryPoint: 'main' } })
  const bindGroup = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [{ binding: 0, resource: { buffer: storage } }],
  })
  eq(pipeline instanceof GPUComputePipeline, true, 'createComputePipeline returns a pipeline, not a promise')
  eq(bindGroup instanceof GPUBindGroup, true, 'createBindGroup returns a bind group, not a promise')

  const encoder = device.createCommandEncoder()
  const pass = encoder.beginComputePass()
  pass.setPipeline(pipeline)
  pass.setBindGroup(0, bindGroup)
  pass.dispatchWorkgroups(4)
  pass.end()
  encoder.copyBufferToBuffer(storage, 0, readback, 0, size)
  device.queue.submit([encoder.finish()])
  await device.queue.onSubmittedWorkDone()

  device.pushErrorScope('validation')
  const broken = device.createShaderModule({ code: 'not valid wgsl' })
  device.createComputePipeline({ layout: 'auto', compute: { module: broken, entryPoint: 'main' } })
  const error = await device.popErrorScope()
  eq(error !== null, true, 'the validation error scope captured the broken shader')

  await readback.mapAsync(GPUMapMode.READ)
  const out = new Float32Array(readback.getMappedRange())
  eq(out[3], 1, 'the synchronous pipeline ran')

  readback.unmap()
  readback.destroy()
  storage.destroy()
  device.destroy()
  console.log('jsrex gpu: synchronous construction and error scopes work')
}
"#;

/// A CPU snapshot reaches the GPU through `queue.writeTexture` and leaves as a
/// dma-buf. This is the tray menu's upload path: the bytes are copied once on
/// the way in and never again.
#[test]
fn write_texture_uploads_rows_and_exports_them() {
    run_with_modules("gpu-upload", UPLOAD_JS, MODULES, NO_FEATURES);
}

const UPLOAD_JS: &str = r#"
import { dlopen, readMemory } from 'rt:ffi'

const adapter = await navigator.gpu.requestAdapter()
if (adapter === null || adapter.info.backend !== 'Vulkan' || adapter.info.dmabuf !== true) {
  console.log('jsrex gpu: no dma-buf capable Vulkan adapter available, skipping upload test')
} else {
  const device = await adapter.requestDevice()
  const width = 5
  const height = 3
  const stride = width * 4
  const texture = device.createTexture({
    size: { width, height },
    format: 'bgra8unorm',
    usage: GPUTextureUsage.COPY_DST,
  })
  const data = new Uint8Array(stride * height)
  for (let index = 0; index < data.length; index += 4) {
    data[index] = 1
    data[index + 1] = 2
    data[index + 2] = 3
    data[index + 3] = 255
  }
  device.queue.writeTexture({ texture }, data, { bytesPerRow: stride, rowsPerImage: height }, { width, height })
  await device.queue.onSubmittedWorkDone()

  const dmabuf = await texture.exportDmabuf()
  eq(dmabuf.width, width, 'exported width')
  eq(dmabuf.height, height, 'exported height')
  ok(Number(dmabuf.stride) >= stride, 'the export row pitch covers the upload')

  const libc = await dlopen('libc.so.6')
  const mmap = await libc.symbol('mmap', 'ptr(i64, i64, i32, i32, i32, i64)')
  const munmap = await libc.symbol('munmap', 'i32(ptr, i64)')
  const pitch = Number(dmabuf.stride)
  const size = pitch * height
  const ptr = await mmap.call(0n, BigInt(size), 1, 1, dmabuf.fd, 0n)
  const bytes = await readMemory(ptr, size)
  const first = 0
  const last = pitch * (height - 1) + (width - 1) * 4
  eq(bytes[first], 1, 'the first uploaded pixel keeps its blue channel')
  eq(bytes[first + 2], 3, 'the first uploaded pixel keeps its red channel')
  eq(bytes[last], 1, 'the last uploaded row is present')
  eq(bytes[last + 3], 255, 'the last uploaded pixel keeps its alpha')
  await munmap.call(ptr, BigInt(size))
  await libc.close()

  device.pushErrorScope('validation')
  const rejected = throwsSync(() => {
    device.queue.writeTexture({ texture }, new Uint8Array(8), { bytesPerRow: stride, rowsPerImage: height }, { width, height })
  })
  eq(rejected, true, 'a short upload is refused instead of reading past the data')
  await device.popErrorScope()

  texture.destroy()
  device.destroy()
  console.log('jsrex gpu: writeTexture uploaded rows into the exported dma-buf')
}
"#;
