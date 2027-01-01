# WebGPU (`navigator.gpu`) — desktop

A compute-only WebGPU subset over `wgpu`, installed at boot when the desktop
profile is built. There is no canvas and no swapchain; this is for compute, not
presentation.

```js
const adapter = await navigator.gpu.requestAdapter()
const device = await adapter.requestDevice()
```

`navigator.gpu` is `undefined` in a build without the `gpu` feature, so feature
detect:

```js
if (navigator.gpu) {
  const adapter = await navigator.gpu.requestAdapter()
  const canHalf = adapter.features.has('shader-f16')
  const room = adapter.limits.maxStorageBufferBindingSize
  // ...
}
```

`adapter.limits` is the adapter's `GPUSupportedLimits` subset (buffer sizes,
workgroup limits, bind groups, buffer-offset alignments) and `adapter.features`
is a `Set` of the WebGPU feature names the adapter reports (`shader-f16`,
`timestamp-query`, `subgroups`). `adapter.info` reports `name`, `vendor`,
`device`, `driver`, `backend`, `description`, `architecture` and `dmabuf`
(whether the Vulkan adapter can allocate linear external-memory images and
export them as Linux dma-bufs). A device inherits both, plus `device.lost`, a
promise that never settles until the device is destroyed, and a minimal
`addEventListener`/`removeEventListener` pair so runtimes that listen for
`uncapturederror` do not throw.

## Supported surface

| Object | Role |
| --- | --- |
| `GPUAdapter` | `requestDevice`, `info`, `limits`, `features` |
| `GPUDevice` | Buffers, shader modules, bind groups, pipelines, queues; `limits`, `features`, `lost`, `addEventListener` |
| `GPUBuffer` | `mapAsync`, `getMappedRange`, `unmap`, `destroy` |
| `GPUShaderModule` | A WGSL module |
| `GPUComputePipeline` | `getBindGroupLayout` |
| `GPUBindGroup`, `GPUBindGroupLayout`, `GPUPipelineLayout` | Resource binding |
| `GPUCommandEncoder` | `beginComputePass`, `copyBufferToBuffer`, `finish` |
| `GPUComputePassEncoder` | `setPipeline`, `setBindGroup`, `dispatchWorkgroups`, `end` |
| `GPUQueue` | `submit`, `writeBuffer` |

Constants: `GPUBufferUsage`, `GPUShaderStage`, `GPUMapMode`, `GPUTextureUsage`.

## Example

```js
const module = device.createShaderModule({
  code: `
    @group(0) @binding(0) var<storage, read_write> data: array<f32>;
    @compute @workgroup_size(64)
    fn main(@builtin(global_invocation_id) id: vec3u) {
      data[id.x] = data[id.x] * 2.0;
    }`,
})

const buffer = device.createBuffer({
  size: 1024,
  usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
})
device.queue.writeBuffer(buffer, 0, input)

const pipeline = device.createComputePipeline({ module, entryPoint: 'main' })
const encoder = device.createCommandEncoder()
const pass = encoder.beginComputePass()
pass.setPipeline(pipeline)
pass.setBindGroup(0, device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: { buffer } }] }))
pass.dispatchWorkgroups(1)
pass.end()
device.queue.submit([encoder.finish()])
```

## Not supported

Textures, render pipelines, canvas/swapchain, and presentation. There is no fake
presentation path — if you need graphics, this is not it.
