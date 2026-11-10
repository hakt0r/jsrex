use std::io;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::buffer::AudioBuffer;
use crate::graph::{Graph, NodeId, ParamId, Waveform};
#[cfg(feature = "system-audio")]
use crate::live::LiveOutput;

#[cfg(not(feature = "system-audio"))]
struct LiveOutput;

#[cfg(not(feature = "system-audio"))]
impl LiveOutput {
    fn spawn(
        _graph: Arc<Mutex<Graph>>,
        _sample_rate: f64,
        _channels: usize,
        _state: Arc<AtomicU8>,
        _time_frames: Arc<AtomicU64>,
    ) -> Self {
        Self
    }

    fn play(&self) {}

    fn pause(&self) {}
}

pub(crate) const SUSPENDED: u8 = 0;
pub(crate) const RUNNING: u8 = 1;
pub(crate) const CLOSED: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextState {
    Suspended,
    Running,
    Closed,
}

impl ContextState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Suspended => "suspended",
            Self::Running => "running",
            Self::Closed => "closed",
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            RUNNING => Self::Running,
            CLOSED => Self::Closed,
            _ => Self::Suspended,
        }
    }
}

/// A live or offline `AudioContext`. Rendering state lives behind one mutex so
/// a CPAL callback and the runtime thread share the same graph.
pub struct AudioContext {
    graph: Arc<Mutex<Graph>>,
    state: Arc<AtomicU8>,
    time_frames: Arc<AtomicU64>,
    sample_rate: f64,
    channels: usize,
    offline_length: Option<usize>,
    rendered: bool,
    output: Option<LiveOutput>,
}

impl AudioContext {
    pub fn live(sample_rate: f64, channels: usize) -> io::Result<Self> {
        Ok(Self::new(Graph::new(sample_rate, channels)?, None))
    }

    pub fn offline(channels: usize, length: usize, sample_rate: f64) -> io::Result<Self> {
        Ok(Self::new(Graph::new(sample_rate, channels)?, Some(length)))
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn state(&self) -> ContextState {
        ContextState::from_u8(self.state.load(Ordering::Relaxed))
    }

    pub fn current_time(&self) -> f64 {
        self.time_frames.load(Ordering::Relaxed) as f64 / self.sample_rate
    }

    pub fn destination(&self) -> NodeId {
        self.graph().destination()
    }

    pub fn create_gain(&self) -> NodeId {
        self.graph().add_gain()
    }

    pub fn create_oscillator(&self, waveform: Waveform) -> NodeId {
        self.graph().add_oscillator(waveform)
    }

    pub fn create_buffer_source(&self) -> NodeId {
        self.graph().add_buffer_source()
    }

    pub fn param(&self, node: NodeId, which: u32) -> Option<ParamId> {
        self.graph().param(node, which)
    }

    pub fn connect(&self, source: NodeId, target: NodeId) -> bool {
        self.graph().connect(source, target)
    }

    pub fn set_param_value(&self, param: ParamId, value: f64) -> bool {
        self.graph().set_param_value(param, value)
    }

    pub fn param_value(&self, param: ParamId) -> Option<f64> {
        self.graph().param_value(param)
    }

    pub fn set_value_at_time(&self, param: ParamId, value: f64, time: f64) -> bool {
        self.graph().set_value_at_time(param, value, time)
    }

    pub fn linear_ramp_to_value_at_time(&self, param: ParamId, value: f64, time: f64) -> bool {
        self.graph()
            .linear_ramp_to_value_at_time(param, value, time)
    }

    pub fn cancel_scheduled_values(&self, param: ParamId, time: f64) -> bool {
        self.graph().cancel_scheduled_values(param, time)
    }

    pub fn set_oscillator_waveform(&self, node: NodeId, waveform: Waveform) -> bool {
        self.graph().set_oscillator_waveform(node, waveform)
    }

    pub fn oscillator_start(&self, node: NodeId, when: f64) -> bool {
        self.graph().oscillator_start(node, when)
    }

    pub fn oscillator_stop(&self, node: NodeId, when: f64) -> bool {
        self.graph().oscillator_stop(node, when)
    }

    pub fn buffer_source_start(&self, node: NodeId, when: f64) -> bool {
        self.graph().buffer_source_start(node, when)
    }

    pub fn buffer_source_stop(&self, node: NodeId, when: f64) -> bool {
        self.graph().buffer_source_stop(node, when)
    }

    pub fn set_buffer_source_buffer(&self, node: NodeId, buffer: AudioBuffer) -> bool {
        self.graph().set_buffer_source_buffer(node, buffer)
    }

    pub fn set_buffer_source_loop(&self, node: NodeId, looping: bool) -> bool {
        self.graph().set_buffer_source_loop(node, looping)
    }

    pub fn resume(&mut self) -> io::Result<()> {
        if self.state() == ContextState::Closed {
            return Err(closed());
        }
        if self.offline_length.is_some() {
            self.state.store(RUNNING, Ordering::Relaxed);
            return Ok(());
        }
        match self.output.as_ref() {
            Some(output) => {
                output.play();
                self.state.store(RUNNING, Ordering::Relaxed);
            }
            None => {
                self.output = Some(LiveOutput::spawn(
                    Arc::clone(&self.graph),
                    self.sample_rate,
                    self.channels,
                    Arc::clone(&self.state),
                    Arc::clone(&self.time_frames),
                ));
            }
        }
        Ok(())
    }

    pub fn suspend(&mut self) -> io::Result<()> {
        if self.state() == ContextState::Closed {
            return Err(closed());
        }
        if let Some(output) = &self.output {
            output.pause();
        }
        self.state.store(SUSPENDED, Ordering::Relaxed);
        Ok(())
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.state.store(CLOSED, Ordering::Relaxed);
        self.output = None;
        Ok(())
    }

    pub fn start_rendering(&mut self) -> io::Result<AudioBuffer> {
        let Some(length) = self.offline_length else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a live AudioContext does not render offline",
            ));
        };
        if self.rendered {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "startRendering already ran on this context",
            ));
        }
        self.rendered = true;
        self.state.store(RUNNING, Ordering::Relaxed);
        let buffer = self.graph().render(length)?;
        self.time_frames.store(length as u64, Ordering::Relaxed);
        self.state.store(CLOSED, Ordering::Relaxed);
        Ok(buffer)
    }

    fn new(graph: Graph, offline_length: Option<usize>) -> Self {
        let sample_rate = graph_sample_rate(&graph);
        let channels = graph_channels(&graph);
        Self {
            graph: Arc::new(Mutex::new(graph)),
            state: Arc::new(AtomicU8::new(SUSPENDED)),
            time_frames: Arc::new(AtomicU64::new(0)),
            sample_rate,
            channels,
            offline_length,
            rendered: false,
            output: None,
        }
    }

    fn graph(&self) -> MutexGuard<'_, Graph> {
        self.graph.lock().unwrap_or_else(|error| error.into_inner())
    }
}

fn graph_sample_rate(graph: &Graph) -> f64 {
    graph.sample_rate()
}

fn graph_channels(graph: &Graph) -> usize {
    graph.channels()
}

fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "the audio context is closed")
}
