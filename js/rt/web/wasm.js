// V8's streaming compile needs deno_core's wasm-streaming callback, which this runtime does not install: calling
// `WebAssembly.instantiateStreaming` then aborts the whole process. Buffer the response instead — same module, same
// result, one read.
const WASM_TYPE = /application\/wasm/i
const compile = WebAssembly.compile.bind(WebAssembly)
const instantiate = WebAssembly.instantiate.bind(WebAssembly)

const wasm_response = async (source) => {
  const response = await source
  if (!(response instanceof Response)) throw new TypeError('wasm streaming requires a Response')
  const type = response.headers.get('content-type') ?? ''
  if (!WASM_TYPE.test(type)) throw new TypeError(`Incorrect response MIME type "${type}"`)
  return response.arrayBuffer()
}

const compile_streaming = async (source) => compile(await wasm_response(source))
const instantiate_streaming = async (source, imports) => instantiate(await wasm_response(source), imports)

Object.defineProperty(WebAssembly, 'compileStreaming', { value: compile_streaming, writable: true, configurable: true })
Object.defineProperty(WebAssembly, 'instantiateStreaming', {
  value: instantiate_streaming,
  writable: true,
  configurable: true,
})
