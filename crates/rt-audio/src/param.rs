/// One automation point. A ramp reaches `value` at `time`, interpolating from
/// the previous event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamEvent {
    Set { time: f64, value: f64 },
    LinearRamp { time: f64, value: f64 },
}

impl ParamEvent {
    fn time(self) -> f64 {
        match self {
            Self::Set { time, .. } | Self::LinearRamp { time, .. } => time,
        }
    }
}

/// `AudioParam`'s value plus a sorted automation timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioParam {
    value: f64,
    events: Vec<ParamEvent>,
}

impl AudioParam {
    pub fn new(value: f64) -> Self {
        Self {
            value,
            events: Vec::new(),
        }
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn set_value(&mut self, value: f64) {
        self.value = value;
    }

    pub fn set_value_at_time(&mut self, value: f64, time: f64) {
        if valid_time(time) {
            self.insert(ParamEvent::Set { time, value });
        }
    }

    pub fn linear_ramp_to_value_at_time(&mut self, value: f64, time: f64) {
        if valid_time(time) {
            self.insert(ParamEvent::LinearRamp { time, value });
        }
    }

    pub fn cancel_scheduled_values(&mut self, cancel_time: f64) {
        if valid_time(cancel_time) {
            self.events.retain(|event| event.time() < cancel_time);
        }
    }

    /// The automation value at context time `time`.
    pub fn value_at(&self, time: f64) -> f64 {
        let mut previous_time = 0.0;
        let mut previous_value = self.value;
        for event in &self.events {
            match *event {
                ParamEvent::Set { time: at, value } => {
                    if time < at {
                        return previous_value;
                    }
                    previous_time = at;
                    previous_value = value;
                }
                ParamEvent::LinearRamp { time: at, value } => {
                    if time < at {
                        return ramp(previous_time, previous_value, at, value, time);
                    }
                    previous_time = at;
                    previous_value = value;
                }
            }
        }
        previous_value
    }

    fn insert(&mut self, event: ParamEvent) {
        let index = self
            .events
            .partition_point(|existing| existing.time() <= event.time());
        self.events.insert(index, event);
    }
}

fn valid_time(time: f64) -> bool {
    time.is_finite() && time >= 0.0
}

fn ramp(start_time: f64, start: f64, end_time: f64, end: f64, time: f64) -> f64 {
    let span = end_time - start_time;
    if span <= 0.0 {
        return end;
    }
    let fraction = ((time - start_time) / span).clamp(0.0, 1.0);
    start + (end - start) * fraction
}
