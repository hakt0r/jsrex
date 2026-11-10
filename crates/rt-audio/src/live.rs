use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::context::{RUNNING, SUSPENDED};
use crate::graph::{Graph, BLOCK_FRAMES};

const IDLE_POLL: Duration = Duration::from_millis(10);

pub(crate) struct LiveOutput {
    playing: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    _thread: Option<JoinHandle<()>>,
}

impl LiveOutput {
    pub(crate) fn spawn(
        graph: Arc<Mutex<Graph>>,
        sample_rate: f64,
        channels: usize,
        state: Arc<AtomicU8>,
        time_frames: Arc<AtomicU64>,
    ) -> Self {
        let playing = Arc::new(AtomicBool::new(true));
        let stopped = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("rt-audio-output".into())
            .spawn({
                let playing = Arc::clone(&playing);
                let stopped = Arc::clone(&stopped);
                move || {
                    run(
                        graph,
                        sample_rate,
                        channels,
                        state,
                        time_frames,
                        playing,
                        stopped,
                    )
                }
            })
            .ok();
        Self {
            playing,
            stopped,
            _thread: thread,
        }
    }

    pub(crate) fn play(&self) {
        self.playing.store(true, Ordering::Relaxed);
    }

    pub(crate) fn pause(&self) {
        self.playing.store(false, Ordering::Relaxed);
    }
}

impl Drop for LiveOutput {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

fn run(
    graph: Arc<Mutex<Graph>>,
    sample_rate: f64,
    channels: usize,
    state: Arc<AtomicU8>,
    time_frames: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
) {
    match open_stream(graph, sample_rate, channels, &time_frames, &playing) {
        Ok(stream) => {
            state.store(RUNNING, Ordering::Relaxed);
            while !stopped.load(Ordering::Relaxed) {
                std::thread::sleep(IDLE_POLL);
            }
            drop(stream);
        }
        Err(error) => {
            eprintln!("rt-audio: no live output: {error}");
            state.store(SUSPENDED, Ordering::Relaxed);
        }
    }
}

fn open_stream(
    graph: Arc<Mutex<Graph>>,
    sample_rate: f64,
    channels: usize,
    time_frames: &Arc<AtomicU64>,
    playing: &Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no default output device".to_string())?;
    let config = pick_config(&device, channels, sample_rate)?;
    let device_channels = config.channels() as usize;
    let stream_config: cpal::StreamConfig = config.into();
    let mut scratch = vec![vec![0.0f32; BLOCK_FRAMES]; channels];

    let callback_playing = Arc::clone(playing);
    let callback_graph = Arc::clone(&graph);
    let callback_time = Arc::clone(time_frames);
    let stream = device
        .build_output_stream(
            stream_config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let frames = data.len() / device_channels.max(1);
                data.fill(0.0);
                if !callback_playing.load(Ordering::Relaxed) || frames == 0 {
                    return;
                }
                let mut graph = callback_graph
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                graph.render_interleaved(data, device_channels, &mut scratch);
                callback_time.fetch_add(frames as u64, Ordering::Relaxed);
            },
            move |error| eprintln!("rt-audio: output stream error: {error}"),
            None,
        )
        .map_err(|error| error.to_string())?;
    stream.play().map_err(|error| error.to_string())?;
    Ok(stream)
}

fn pick_config(
    device: &cpal::Device,
    channels: usize,
    sample_rate: f64,
) -> Result<cpal::SupportedStreamConfig, String> {
    let wanted = sample_rate.round().clamp(1.0, u32::MAX as f64) as u32;
    let configs = device
        .supported_output_configs()
        .map_err(|error| error.to_string())?;
    for range in configs {
        if range.sample_format() != cpal::SampleFormat::F32 {
            continue;
        }
        if range.channels() as usize != channels {
            continue;
        }
        if wanted < range.min_sample_rate() || wanted > range.max_sample_rate() {
            continue;
        }
        return Ok(range.with_sample_rate(wanted));
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("no f32 output config with {channels} channels at {wanted} Hz"),
    )
    .to_string())
}
