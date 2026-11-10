use super::support::run_with_modules;

const AUDIO: &[(&str, &str)] = &[("rt-audio", "rt:audio")];
const NO_FEATURES: &[&str] = &[];

#[test]
fn offline_context_renders_a_sine() {
    run_with_modules(
        "audio-offline",
        r#"
const context = new OfflineAudioContext(2, 4800, 48000)
const oscillator = context.createOscillator()
const gain = context.createGain()
oscillator.frequency.value = 440
gain.gain.value = 0.5
oscillator.connect(gain).connect(context.destination)
oscillator.start(0)
const buffer = await context.startRendering()
eq(buffer.length, 4800, 'length')
eq(buffer.numberOfChannels, 2, 'channels')
eq(buffer.sampleRate, 48000, 'sample rate')
let peak = 0
for (const sample of buffer.getChannelData(0)) peak = Math.max(peak, Math.abs(sample))
ok(Math.abs(peak - 0.5) < 1e-3, `peak ${peak}`)
let crossings = 0
let first = -1
let last = -1
const samples = buffer.getChannelData(0)
for (let index = 1; index < samples.length; index++) {
  if (samples[index - 1] < 0 && samples[index] >= 0) {
    if (first < 0) first = index
    last = index
    crossings++
  }
}
const frequency = (crossings - 1) * buffer.sampleRate / (last - first)
ok(Math.abs(frequency - 440) < 3, `frequency ${frequency}`)
console.log('engine-audio: offline-ok')
"#,
        AUDIO,
        NO_FEATURES,
    );
}

#[test]
fn live_context_reports_its_device_state() {
    run_with_modules(
        "audio-live",
        r#"
const context = new AudioContext()
const oscillator = context.createOscillator()
const gain = context.createGain()
gain.gain.value = 0
oscillator.connect(gain).connect(context.destination)
oscillator.start(0)
await context.resume()
const deadline = Date.now() + 1000
while (context.state !== 'running' && context.state !== 'closed' && Date.now() < deadline) {
  await new Promise((resolve) => setTimeout(resolve, 10))
}
console.log(`engine-audio: live ${context.state}`)
await context.close()
eq(context.state, 'closed', 'closed state')
"#,
        AUDIO,
        NO_FEATURES,
    );
}
