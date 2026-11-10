use std::io;

/// A planar Float32 audio buffer, matching `AudioBuffer`'s channel layout.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioBuffer {
    sample_rate: f64,
    channels: Vec<Vec<f32>>,
}

impl AudioBuffer {
    pub fn new(number_of_channels: usize, length: usize, sample_rate: f64) -> io::Result<Self> {
        if number_of_channels == 0 {
            return Err(invalid("an audio buffer needs at least one channel"));
        }
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err(invalid("sample rate must be positive"));
        }
        Ok(Self {
            sample_rate,
            channels: vec![vec![0.0; length]; number_of_channels],
        })
    }

    pub fn from_planar(channels: Vec<Vec<f32>>, sample_rate: f64) -> io::Result<Self> {
        let length = channels.first().map(Vec::len).unwrap_or(0);
        if channels.is_empty() {
            return Err(invalid("an audio buffer needs at least one channel"));
        }
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return Err(invalid("sample rate must be positive"));
        }
        if channels.iter().any(|channel| channel.len() != length) {
            return Err(invalid("every channel must have the same length"));
        }
        Ok(Self {
            sample_rate,
            channels,
        })
    }

    pub fn number_of_channels(&self) -> usize {
        self.channels.len()
    }

    pub fn length(&self) -> usize {
        self.channels.first().map(Vec::len).unwrap_or(0)
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    pub fn duration(&self) -> f64 {
        self.length() as f64 / self.sample_rate
    }

    pub fn channel(&self, index: usize) -> Option<&[f32]> {
        self.channels.get(index).map(Vec::as_slice)
    }

    pub fn channel_mut(&mut self, index: usize) -> Option<&mut [f32]> {
        self.channels.get_mut(index).map(Vec::as_mut_slice)
    }

    pub fn channels(&self) -> &[Vec<f32>] {
        &self.channels
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
