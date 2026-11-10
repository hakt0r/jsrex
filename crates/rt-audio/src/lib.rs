//! Engine-free Web Audio subset: planar buffers, sample-accurate parameter
//! automation, a small node graph, deterministic offline rendering, and a
//! CPAL-backed system output for live contexts.
pub mod buffer;
pub mod graph;
pub mod param;
pub mod plugin;

mod context;
#[cfg(feature = "system-audio")]
mod live;

pub use buffer::AudioBuffer;
pub use context::{AudioContext, ContextState};
pub use graph::{NodeId, ParamId, Waveform};
pub use param::{AudioParam, ParamEvent};
