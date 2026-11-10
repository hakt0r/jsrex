use rt_audio::{AudioBuffer, AudioContext, Waveform};

const SAMPLE_RATE: f64 = 48_000.0;

#[test]
fn offline_renders_a_gained_sine() {
    let frames = 4_800;
    let mut context = AudioContext::offline(2, frames, SAMPLE_RATE).expect("offline context");
    let oscillator = context.create_oscillator(Waveform::Sine);
    let gain = context.create_gain();
    let destination = context.destination();

    let frequency = context.param(oscillator, 0).expect("frequency param");
    let gain_param = context.param(gain, 2).expect("gain param");
    context.set_param_value(frequency, 440.0);
    context.set_param_value(gain_param, 0.5);
    assert!(context.connect(oscillator, gain));
    assert!(context.connect(gain, destination));
    assert!(context.oscillator_start(oscillator, 0.0));

    let buffer = context.start_rendering().expect("render");
    assert_eq!(buffer.length(), frames);
    assert_eq!(buffer.number_of_channels(), 2);
    assert_eq!(buffer.sample_rate(), SAMPLE_RATE);

    let channel = buffer.channel(0).expect("channel 0");
    let peak = channel
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    assert!((peak - 0.5).abs() < 1e-3, "peak was {peak}");

    let crossings: Vec<usize> = channel
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(index, _)| index)
        .collect();
    assert!(crossings.len() > 2, "too few zero crossings");
    let first = crossings[0] as f64;
    let last = crossings[crossings.len() - 1] as f64;
    let cycles = (crossings.len() - 1) as f64;
    let frequency = cycles * SAMPLE_RATE / (last - first);
    assert!((frequency - 440.0).abs() < 2.0, "measured {frequency} Hz");
}

#[test]
fn buffer_source_loops_and_stops() {
    let source_buffer = AudioBuffer::from_planar(vec![vec![1.0, 2.0, 3.0, 4.0]], SAMPLE_RATE)
        .expect("source buffer");

    let looping = render_source(source_buffer, true, None);
    assert_eq!(
        looping,
        vec![1.0, 2.0, 3.0, 4.0, 1.0, 2.0, 3.0, 4.0, 1.0, 2.0]
    );

    let stopped = render_source(
        AudioBuffer::from_planar(vec![(0..10).map(|n| n as f32).collect()], SAMPLE_RATE)
            .expect("source buffer"),
        false,
        Some(5.0 / SAMPLE_RATE),
    );
    assert_eq!(
        stopped,
        vec![0.0, 1.0, 2.0, 3.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    );
}

fn render_source(buffer: AudioBuffer, looping: bool, stop: Option<f64>) -> Vec<f32> {
    let frames = 10;
    let mut context = AudioContext::offline(1, frames, SAMPLE_RATE).expect("offline context");
    let source = context.create_buffer_source();
    let destination = context.destination();
    assert!(context.set_buffer_source_buffer(source, buffer));
    assert!(context.set_buffer_source_loop(source, looping));
    assert!(context.connect(source, destination));
    assert!(context.buffer_source_start(source, 0.0));
    if let Some(stop) = stop {
        assert!(context.buffer_source_stop(source, stop));
    }
    context
        .start_rendering()
        .expect("render")
        .channel(0)
        .expect("channel")
        .to_vec()
}
