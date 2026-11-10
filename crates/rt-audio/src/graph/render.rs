use std::collections::HashMap;
use std::io;

use crate::buffer::AudioBuffer;
use crate::param::AudioParam;

use super::{Graph, NodeId, NodeKind, ParamId, Waveform, BLOCK_FRAMES};

impl Graph {
    pub fn render(&mut self, frames: usize) -> io::Result<AudioBuffer> {
        let order = self.topological_order();
        let mut output = vec![vec![0.0; frames]; self.channels];
        let mut offset = 0;
        while offset < frames {
            let length = (frames - offset).min(BLOCK_FRAMES);
            let mut block = vec![vec![0.0; length]; self.channels];
            self.render_block(&mut block, &order);
            for channel in 0..self.channels {
                output[channel][offset..offset + length].copy_from_slice(&block[channel]);
            }
            offset += length;
        }
        AudioBuffer::from_planar(output, self.sample_rate)
    }

    #[cfg(feature = "system-audio")]
    pub(crate) fn render_interleaved(
        &mut self,
        out: &mut [f32],
        device_channels: usize,
        scratch: &mut [Vec<f32>],
    ) {
        let frames = out.len() / device_channels.max(1);
        if frames == 0 {
            return;
        }
        for channel in scratch.iter_mut() {
            channel.clear();
            channel.resize(frames, 0.0);
        }
        let order = self.topological_order();
        self.render_block(scratch, &order);
        for frame in 0..frames {
            for device_channel in 0..device_channels {
                let value = if device_channel < scratch.len() {
                    scratch[device_channel][frame]
                } else if scratch.len() == 1 {
                    scratch[0][frame]
                } else {
                    0.0
                };
                out[frame * device_channels + device_channel] = value;
            }
        }
    }

    fn render_block(&mut self, block: &mut [Vec<f32>], order: &[NodeId]) {
        let frames = block.first().map(Vec::len).unwrap_or(0);
        let mut inputs: HashMap<NodeId, Vec<Vec<f32>>> = self
            .nodes
            .keys()
            .map(|&id| (id, vec![vec![0.0; frames]; self.channels]))
            .collect();
        for &id in order {
            let output = {
                let input = inputs.get(&id).map(Vec::as_slice).unwrap_or(&[]);
                let params = &self.params;
                match self.nodes.get_mut(&id) {
                    Some(node) => render_node(
                        &mut node.kind,
                        params,
                        input,
                        frames,
                        self.frame,
                        self.sample_rate,
                        self.channels,
                    ),
                    None => continue,
                }
            };
            let outputs = self
                .nodes
                .get(&id)
                .map(|node| node.outputs.clone())
                .unwrap_or_default();
            for target in outputs {
                if let Some(destination) = inputs.get_mut(&target) {
                    for (dst, src) in destination.iter_mut().zip(&output) {
                        for (dst_sample, src_sample) in dst.iter_mut().zip(src) {
                            *dst_sample += *src_sample;
                        }
                    }
                }
            }
        }
        if let Some(destination) = inputs.get(&self.destination) {
            for (dst, src) in block.iter_mut().zip(destination) {
                dst.copy_from_slice(src);
            }
        }
        self.frame += frames as u64;
    }
}

fn render_node(
    kind: &mut NodeKind,
    params: &HashMap<ParamId, AudioParam>,
    input: &[Vec<f32>],
    frames: usize,
    start_frame: u64,
    sample_rate: f64,
    channels: usize,
) -> Vec<Vec<f32>> {
    let mut output = vec![vec![0.0; frames]; channels];
    match kind {
        NodeKind::Destination => {
            for (channel, samples) in output.iter_mut().enumerate() {
                if let Some(source) = input.get(channel) {
                    samples.copy_from_slice(source);
                }
            }
        }
        NodeKind::Gain { gain } => {
            let gain = param(params, *gain);
            for frame in 0..frames {
                let time = frame_time(start_frame, frame, sample_rate);
                let value = gain.map_or(1.0, |param| param.value_at(time)) as f32;
                for channel in 0..channels {
                    let sample = input
                        .get(channel)
                        .and_then(|samples| samples.get(frame))
                        .copied()
                        .unwrap_or(0.0);
                    output[channel][frame] = sample * value;
                }
            }
        }
        NodeKind::Oscillator {
            waveform,
            frequency,
            detune,
            start,
            stop,
            phase,
        } => {
            let frequency = param(params, *frequency);
            let detune = param(params, *detune);
            let start = start.unwrap_or(f64::INFINITY);
            for frame in 0..frames {
                let time = frame_time(start_frame, frame, sample_rate);
                if time < start || stop.is_some_and(|stop| time >= stop) {
                    continue;
                }
                let value = sample_waveform(*waveform, *phase);
                for channel in &mut output {
                    channel[frame] = value;
                }
                let hertz = frequency.map_or(440.0, |param| param.value_at(time));
                let cents = detune.map_or(0.0, |param| param.value_at(time));
                let rate = hertz * 2.0f64.powf(cents / 1200.0) / sample_rate;
                *phase = (*phase + rate).rem_euclid(1.0);
            }
        }
        NodeKind::BufferSource {
            buffer,
            looping,
            start,
            stop,
            position,
        } => {
            let Some(buffer) = buffer.as_ref() else {
                return output;
            };
            let length = buffer.length();
            let source_channels = buffer.number_of_channels();
            let start = start.unwrap_or(f64::INFINITY);
            for frame in 0..frames {
                let time = frame_time(start_frame, frame, sample_rate);
                if length == 0 || time < start || stop.is_some_and(|stop| time >= stop) {
                    continue;
                }
                if *position >= length as f64 {
                    if *looping {
                        *position = position.rem_euclid(length as f64);
                    } else {
                        continue;
                    }
                }
                let index = (*position as usize).min(length - 1);
                for channel in 0..channels {
                    let source_channel = source_channel(channel, source_channels);
                    if let Some(samples) = buffer.channel(source_channel) {
                        output[channel][frame] = samples[index];
                    }
                }
                *position += 1.0;
            }
        }
    }
    output
}

fn param(params: &HashMap<ParamId, AudioParam>, id: ParamId) -> Option<&AudioParam> {
    params.get(&id)
}

fn frame_time(start_frame: u64, frame: usize, sample_rate: f64) -> f64 {
    (start_frame + frame as u64) as f64 / sample_rate
}

fn source_channel(channel: usize, source_channels: usize) -> usize {
    if source_channels == 1 {
        0
    } else {
        channel.min(source_channels - 1)
    }
}

fn sample_waveform(waveform: Waveform, phase: f64) -> f32 {
    match waveform {
        Waveform::Sine => (phase * std::f64::consts::TAU).sin() as f32,
        Waveform::Square => {
            if phase < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        Waveform::Sawtooth => (2.0 * phase - 1.0) as f32,
        Waveform::Triangle => (1.0 - 4.0 * (phase - 0.5).abs()) as f32,
    }
}
