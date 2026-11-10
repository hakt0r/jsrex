use crate::buffer::AudioBuffer;

pub type NodeId = u32;
pub type ParamId = u32;

pub(crate) const PARAM_FREQUENCY: u32 = 0;
pub(crate) const PARAM_DETUNE: u32 = 1;
pub(crate) const PARAM_GAIN: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waveform {
    Sine,
    Square,
    Sawtooth,
    Triangle,
}

impl Waveform {
    pub fn from_index(index: u32) -> Option<Self> {
        match index {
            0 => Some(Self::Sine),
            1 => Some(Self::Square),
            2 => Some(Self::Sawtooth),
            3 => Some(Self::Triangle),
            _ => None,
        }
    }
}

pub(crate) struct Node {
    pub(crate) kind: NodeKind,
    pub(crate) outputs: Vec<NodeId>,
}

pub(crate) enum NodeKind {
    Destination,
    Gain {
        gain: ParamId,
    },
    Oscillator {
        waveform: Waveform,
        frequency: ParamId,
        detune: ParamId,
        start: Option<f64>,
        stop: Option<f64>,
        phase: f64,
    },
    BufferSource {
        buffer: Option<AudioBuffer>,
        looping: bool,
        start: Option<f64>,
        stop: Option<f64>,
        position: f64,
    },
}
