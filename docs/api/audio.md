# Web Audio (`AudioContext`) — desktop

A Web Audio subset installed at boot when the desktop profile is built. Output
goes through PipeWire (Pulse/ALSA fallback) via `cpal`.

```js
const ctx = new AudioContext()
const osc = ctx.createOscillator()
const gain = ctx.createGain()

osc.connect(gain).connect(ctx.destination)
osc.start()
gain.gain.setValueAtTime(0.1, ctx.currentTime)
```

## Supported surface

| Object | Role |
| --- | --- |
| `AudioContext` | Live output context |
| `OfflineAudioContext` | Render without a device |
| `AudioBuffer` | PCM channels; `numberOfChannels`, `length`, `sampleRate`, `duration` |
| `AudioParam` | `value`, scheduling |
| `AudioNode` | `connect`, `disconnect` |
| `AudioDestinationNode` | `ctx.destination` |
| `GainNode` | `ctx.createGain()` |
| `OscillatorNode` | `ctx.createOscillator()` |
| `AudioBufferSourceNode` | `ctx.createBufferSource()` |

Both contexts extend `EventTarget` and expose `sampleRate`, `state`,
`currentTime` and `destination`.

## Live output

```js
const ctx = new AudioContext()

const buffer = ctx.createBuffer(1, ctx.sampleRate, ctx.sampleRate)
buffer.copyToChannel(samples, 0)

const source = ctx.createBufferSource()
source.buffer = buffer
source.connect(ctx.destination)
source.start()
```

## Offline rendering

```js
const offline = new OfflineAudioContext(1, 44100, 44100)
// build the graph, then:
const rendered = await offline.startRendering()
const samples = rendered.getChannelData(0)
```

## Not supported

`AudioWorklet`, `decodeAudioData`, and media decoding. There is no media element
and no codec stack.
