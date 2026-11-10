// Web Audio subset installed at boot after `locks.js`. v1 deliberately has no
// media decoding: `decodeAudioData` is absent, and so are AudioWorklet, filters
// and panners. Rendering is offline or through CPAL's PipeWire host.
function installWebAudio(globalThis) {
  const ops = globalThis.Deno?.core?.ops
  if (!ops || typeof ops.op_audio_context_new !== 'function') return

  const WAVEFORMS = { sine: 0, square: 1, sawtooth: 2, triangle: 3 }
  const DEFAULT_SAMPLE_RATE = 48000
  const DEFAULT_CHANNELS = 2

  const waveformIndex = (type) => {
    const index = WAVEFORMS[type]
    if (index === undefined) throw new TypeError(`unsupported oscillator type '${type}'`)
    return index
  }

  const paramOf = (node, which) => new AudioParam(ops.op_audio_node_param(node, which))

  const stateOf = (context) => {
    const next = ops.op_audio_context_state(context._id)
    if (next !== context._stateName) {
      context._stateName = next
      context.dispatchEvent(new globalThis.Event('statechange'))
    }
    return next
  }

  const waitForState = (context, wanted) => {
    const { promise, resolve } = Promise.withResolvers()
    let attempts = 0
    const poll = () => {
      const state = stateOf(context)
      if (state === wanted || state === 'closed' || ++attempts > 100) return resolve()
      globalThis.setTimeout(poll, 10)
    }
    poll()
    return promise
  }

  const uploadBuffer = (node, buffer) => {
    const channels = buffer.numberOfChannels
    const length = buffer.length
    const bytes = new Uint8Array(channels * length * 4)
    const view = new DataView(bytes.buffer)
    for (let channel = 0; channel < channels; channel++) {
      const samples = buffer.getChannelData(channel)
      let offset = channel * length * 4
      for (let index = 0; index < length; index++, offset += 4) view.setFloat32(offset, samples[index], true)
    }
    ops.op_audio_buffer_source_set_buffer(node, channels, length, buffer.sampleRate, bytes)
  }

  const bufferFromBytes = (bytes, numberOfChannels, length, sampleRate) => {
    const buffer = new AudioBuffer({ numberOfChannels, length, sampleRate })
    const data = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)
    const view = new DataView(data.buffer, data.byteOffset, data.byteLength)
    for (let channel = 0; channel < numberOfChannels; channel++) {
      const samples = buffer.getChannelData(channel)
      let offset = channel * length * 4
      for (let index = 0; index < length; index++, offset += 4) samples[index] = view.getFloat32(offset, true)
    }
    return buffer
  }

  class AudioBuffer {
    constructor(numberOfChannels, length, sampleRate) {
      const options = typeof numberOfChannels === 'object' ? numberOfChannels : { numberOfChannels, length, sampleRate }
      const channels = options.numberOfChannels ?? 1
      const frames = options.length
      const rate = options.sampleRate
      if (!Number.isInteger(channels) || channels < 1 || channels > 32) {
        throw new RangeError('AudioBuffer needs between 1 and 32 channels')
      }
      if (!Number.isInteger(frames) || frames < 0) throw new RangeError('AudioBuffer length must be a non-negative integer')
      if (!Number.isFinite(rate) || rate <= 0) throw new RangeError('AudioBuffer sampleRate must be positive')
      this._sampleRate = rate
      this._channels = Array.from({ length: channels }, () => new Float32Array(frames))
    }

    get numberOfChannels() {
      return this._channels.length
    }

    get length() {
      return this._channels[0].length
    }

    get sampleRate() {
      return this._sampleRate
    }

    get duration() {
      return this.length / this._sampleRate
    }

    getChannelData(channel) {
      const data = this._channels[channel]
      if (!data) throw new RangeError(`no channel ${channel}`)
      return data
    }

    copyToChannel(source, channel, startInChannel = 0) {
      this.getChannelData(channel).set(source, startInChannel)
    }

    copyFromChannel(destination, channel, startInChannel = 0) {
      const data = this.getChannelData(channel).subarray(startInChannel)
      destination.set(data.subarray(0, destination.length))
    }
  }

  class AudioParam {
    constructor(id) {
      this._id = id
    }

    get value() {
      return ops.op_audio_param_value(this._id)
    }

    set value(value) {
      ops.op_audio_param_set_value(this._id, Number(value))
    }

    setValueAtTime(value, startTime) {
      ops.op_audio_param_set_value_at_time(this._id, Number(value), Number(startTime))
      return this
    }

    linearRampToValueAtTime(value, endTime) {
      ops.op_audio_param_linear_ramp(this._id, Number(value), Number(endTime))
      return this
    }

    cancelScheduledValues(cancelTime) {
      ops.op_audio_param_cancel(this._id, Number(cancelTime))
      return this
    }
  }

  class AudioNode {
    constructor(context) {
      this.context = context
      this._id = 0
    }

    connect(destination) {
      if (!destination || typeof destination._id !== 'number') throw new TypeError('connect() needs an AudioNode')
      if (!ops.op_audio_connect(this._id, destination._id)) {
        throw new globalThis.DOMException('the nodes cannot be connected', 'InvalidAccessError')
      }
      return destination
    }
  }

  class AudioDestinationNode extends AudioNode {
    constructor(context) {
      super(context)
      this._id = ops.op_audio_destination_new(context._id)
    }

    get maxChannelCount() {
      return this.context._channels
    }
  }

  class GainNode extends AudioNode {
    constructor(context) {
      super(context)
      this._id = ops.op_audio_gain_new(context._id)
      this.gain = paramOf(this._id, 2)
    }
  }

  class OscillatorNode extends AudioNode {
    constructor(context, options = {}) {
      super(context)
      this._type = options.type ?? 'sine'
      this._id = ops.op_audio_oscillator_new(context._id, waveformIndex(this._type))
      this.frequency = paramOf(this._id, 0)
      this.detune = paramOf(this._id, 1)
    }

    get type() {
      return this._type
    }

    set type(value) {
      ops.op_audio_oscillator_type(this._id, waveformIndex(value))
      this._type = value
    }

    start(when = 0) {
      ops.op_audio_oscillator_start(this._id, Number(when))
    }

    stop(when = 0) {
      ops.op_audio_oscillator_stop(this._id, Number(when))
    }
  }

  class AudioBufferSourceNode extends AudioNode {
    constructor(context) {
      super(context)
      this._id = ops.op_audio_buffer_source_new(context._id)
      this._buffer = null
      this._loop = false
    }

    get buffer() {
      return this._buffer
    }

    set buffer(value) {
      this._buffer = value ?? null
      if (this._buffer) uploadBuffer(this._id, this._buffer)
    }

    get loop() {
      return this._loop
    }

    set loop(value) {
      this._loop = Boolean(value)
      ops.op_audio_buffer_source_loop(this._id, this._loop)
    }

    start(when = 0) {
      ops.op_audio_buffer_source_start(this._id, Number(when))
    }

    stop(when = 0) {
      ops.op_audio_buffer_source_stop(this._id, Number(when))
    }
  }

  class BaseAudioContext extends globalThis.EventTarget {
    constructor(id, sampleRate, channels) {
      super()
      this._id = id
      this._sampleRate = sampleRate
      this._channels = channels
      this._stateName = ops.op_audio_context_state(id)
      this._destinationNode = null
    }

    get sampleRate() {
      return this._sampleRate
    }

    get state() {
      return stateOf(this)
    }

    get currentTime() {
      return ops.op_audio_context_time(this._id)
    }

    get destination() {
      if (!this._destinationNode) this._destinationNode = new AudioDestinationNode(this)
      return this._destinationNode
    }

    createGain() {
      return new GainNode(this)
    }

    createOscillator() {
      return new OscillatorNode(this)
    }

    createBufferSource() {
      return new AudioBufferSourceNode(this)
    }

    createBuffer(numberOfChannels, length, sampleRate) {
      return new AudioBuffer({ numberOfChannels, length, sampleRate })
    }
  }

  class AudioContext extends BaseAudioContext {
    constructor(options = {}) {
      const sampleRate = typeof options === 'number' ? options : (options.sampleRate ?? DEFAULT_SAMPLE_RATE)
      super(ops.op_audio_context_new(sampleRate, DEFAULT_CHANNELS), sampleRate, DEFAULT_CHANNELS)
    }

    resume() {
      if (this._stateName === 'closed') return Promise.reject(new globalThis.DOMException('the context is closed', 'InvalidStateError'))
      ops.op_audio_context_resume(this._id)
      return waitForState(this, 'running')
    }

    suspend() {
      ops.op_audio_context_suspend(this._id)
      stateOf(this)
      return Promise.resolve()
    }

    close() {
      ops.op_audio_context_close(this._id)
      stateOf(this)
      return Promise.resolve()
    }
  }

  class OfflineAudioContext extends BaseAudioContext {
    constructor(numberOfChannels = DEFAULT_CHANNELS, length, sampleRate = DEFAULT_SAMPLE_RATE) {
      if (typeof numberOfChannels === 'object') {
        const options = numberOfChannels
        numberOfChannels = options.numberOfChannels ?? DEFAULT_CHANNELS
        length = options.length
        sampleRate = options.sampleRate ?? DEFAULT_SAMPLE_RATE
      }
      if (!Number.isInteger(length) || length < 0) throw new RangeError('OfflineAudioContext length must be a non-negative integer')
      super(ops.op_audio_offline_new(numberOfChannels, length, sampleRate), sampleRate, numberOfChannels)
      this._length = length
    }

    get length() {
      return this._length
    }

    startRendering() {
      return Promise.resolve().then(() => {
        const bytes = ops.op_audio_offline_render(this._id)
        stateOf(this)
        return bufferFromBytes(bytes, this._channels, this._length, this._sampleRate)
      })
    }

    resume() {
      ops.op_audio_context_resume(this._id)
      return Promise.resolve()
    }

    suspend() {
      ops.op_audio_context_suspend(this._id)
      return Promise.resolve()
    }

    close() {
      ops.op_audio_context_close(this._id)
      stateOf(this)
      return Promise.resolve()
    }
  }

  globalThis.AudioContext = AudioContext
  globalThis.OfflineAudioContext = OfflineAudioContext
  globalThis.AudioBuffer = AudioBuffer
  globalThis.GainNode = GainNode
  globalThis.OscillatorNode = OscillatorNode
  globalThis.AudioBufferSourceNode = AudioBufferSourceNode
}
installWebAudio(globalThis)
