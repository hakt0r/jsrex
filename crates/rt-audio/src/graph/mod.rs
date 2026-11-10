use std::collections::{BTreeSet, HashMap};
use std::io;

use crate::buffer::AudioBuffer;
use crate::param::AudioParam;

mod nodes;
mod param;
mod render;

pub(crate) use nodes::{Node, NodeKind};
pub use nodes::{NodeId, ParamId, Waveform};

pub const BLOCK_FRAMES: usize = 128;

pub struct Graph {
    sample_rate: f64,
    channels: usize,
    destination: NodeId,
    nodes: HashMap<NodeId, Node>,
    params: HashMap<ParamId, AudioParam>,
    next_node: NodeId,
    next_param: ParamId,
    frame: u64,
}

impl Graph {
    pub fn new(sample_rate: f64, channels: usize) -> io::Result<Self> {
        if channels == 0 {
            return Err(invalid("an audio context needs at least one channel"));
        }
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err(invalid("sample rate must be positive"));
        }
        let destination = 1;
        let mut nodes = HashMap::new();
        nodes.insert(
            destination,
            Node {
                kind: NodeKind::Destination,
                outputs: Vec::new(),
            },
        );
        Ok(Self {
            sample_rate,
            channels,
            destination,
            nodes,
            params: HashMap::new(),
            next_node: destination + 1,
            next_param: 1,
            frame: 0,
        })
    }

    pub fn destination(&self) -> NodeId {
        self.destination
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn add_gain(&mut self) -> NodeId {
        let gain = self.new_param(1.0);
        self.new_node(NodeKind::Gain { gain })
    }

    pub fn add_oscillator(&mut self, waveform: Waveform) -> NodeId {
        let frequency = self.new_param(440.0);
        let detune = self.new_param(0.0);
        self.new_node(NodeKind::Oscillator {
            waveform,
            frequency,
            detune,
            start: None,
            stop: None,
            phase: 0.0,
        })
    }

    pub fn add_buffer_source(&mut self) -> NodeId {
        self.new_node(NodeKind::BufferSource {
            buffer: None,
            looping: false,
            start: None,
            stop: None,
            position: 0.0,
        })
    }

    pub fn param(&self, node: NodeId, which: u32) -> Option<ParamId> {
        match &self.nodes.get(&node)?.kind {
            NodeKind::Gain { gain } if which == nodes::PARAM_GAIN => Some(*gain),
            NodeKind::Oscillator {
                frequency, detune, ..
            } => match which {
                nodes::PARAM_FREQUENCY => Some(*frequency),
                nodes::PARAM_DETUNE => Some(*detune),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn connect(&mut self, source: NodeId, target: NodeId) -> bool {
        if !self.nodes.contains_key(&source)
            || !self.nodes.contains_key(&target)
            || self.reaches(target, source)
        {
            return false;
        }
        let outputs = &mut self.nodes.get_mut(&source).map(|node| &mut node.outputs);
        match outputs {
            Some(outputs) if !outputs.contains(&target) => {
                outputs.push(target);
                true
            }
            _ => false,
        }
    }

    pub fn set_oscillator_waveform(&mut self, node: NodeId, waveform: Waveform) -> bool {
        match self.nodes.get_mut(&node).map(|node| &mut node.kind) {
            Some(NodeKind::Oscillator {
                waveform: current, ..
            }) => {
                *current = waveform;
                true
            }
            _ => false,
        }
    }

    pub fn oscillator_start(&mut self, node: NodeId, when: f64) -> bool {
        self.source_timing(node, when, true)
    }

    pub fn oscillator_stop(&mut self, node: NodeId, when: f64) -> bool {
        self.source_timing(node, when, false)
    }

    pub fn buffer_source_start(&mut self, node: NodeId, when: f64) -> bool {
        self.source_timing(node, when, true)
    }

    pub fn buffer_source_stop(&mut self, node: NodeId, when: f64) -> bool {
        self.source_timing(node, when, false)
    }

    pub fn set_buffer_source_buffer(&mut self, node: NodeId, buffer: AudioBuffer) -> bool {
        match self.nodes.get_mut(&node).map(|node| &mut node.kind) {
            Some(NodeKind::BufferSource { buffer: slot, .. }) => {
                *slot = Some(buffer);
                true
            }
            _ => false,
        }
    }

    pub fn set_buffer_source_loop(&mut self, node: NodeId, looping: bool) -> bool {
        match self.nodes.get_mut(&node).map(|node| &mut node.kind) {
            Some(NodeKind::BufferSource { looping: slot, .. }) => {
                *slot = looping;
                true
            }
            _ => false,
        }
    }

    fn source_timing(&mut self, node: NodeId, when: f64, starting: bool) -> bool {
        let when = if when.is_finite() { when.max(0.0) } else { 0.0 };
        let kind = self.nodes.get_mut(&node).map(|node| &mut node.kind);
        match kind {
            Some(NodeKind::Oscillator { start, stop, .. })
            | Some(NodeKind::BufferSource { start, stop, .. }) => {
                if starting {
                    *start = Some(when);
                } else {
                    *stop = Some(when);
                }
                true
            }
            _ => false,
        }
    }

    fn new_node(&mut self, kind: NodeKind) -> NodeId {
        let id = self.next_node;
        self.next_node += 1;
        self.nodes.insert(
            id,
            Node {
                kind,
                outputs: Vec::new(),
            },
        );
        id
    }

    fn reaches(&self, from: NodeId, target: NodeId) -> bool {
        let mut pending = vec![from];
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if id == target {
                return true;
            }
            if !seen.insert(id) {
                continue;
            }
            if let Some(node) = self.nodes.get(&id) {
                pending.extend(node.outputs.iter().copied());
            }
        }
        false
    }

    fn topological_order(&self) -> Vec<NodeId> {
        let mut indegree: HashMap<NodeId, usize> = self.nodes.keys().map(|&id| (id, 0)).collect();
        for node in self.nodes.values() {
            for target in &node.outputs {
                if let Some(count) = indegree.get_mut(target) {
                    *count += 1;
                }
            }
        }
        let mut ready: BTreeSet<NodeId> = indegree
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(&id, _)| id)
            .collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(id) = ready.pop_first() {
            order.push(id);
            if let Some(node) = self.nodes.get(&id) {
                for target in &node.outputs {
                    if let Some(count) = indegree.get_mut(target) {
                        *count -= 1;
                        if *count == 0 {
                            ready.insert(*target);
                        }
                    }
                }
            }
        }
        if order.len() < self.nodes.len() {
            let mut closed: Vec<NodeId> = indegree
                .into_iter()
                .filter(|(_, count)| *count > 0)
                .map(|(id, _)| id)
                .collect();
            closed.sort_unstable();
            order.extend(closed);
        }
        order
    }
}

pub(crate) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
