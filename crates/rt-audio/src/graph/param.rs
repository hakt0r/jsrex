use super::{Graph, ParamId};
use crate::param::AudioParam;

impl Graph {
    pub fn set_param_value(&mut self, param: ParamId, value: f64) -> bool {
        match self.params.get_mut(&param) {
            Some(param) => {
                param.set_value(value);
                true
            }
            None => false,
        }
    }

    pub fn param_value(&self, param: ParamId) -> Option<f64> {
        self.params.get(&param).map(AudioParam::value)
    }

    pub fn set_value_at_time(&mut self, param: ParamId, value: f64, time: f64) -> bool {
        match self.params.get_mut(&param) {
            Some(param) => {
                param.set_value_at_time(value, time);
                true
            }
            None => false,
        }
    }

    pub fn linear_ramp_to_value_at_time(&mut self, param: ParamId, value: f64, time: f64) -> bool {
        match self.params.get_mut(&param) {
            Some(param) => {
                param.linear_ramp_to_value_at_time(value, time);
                true
            }
            None => false,
        }
    }

    pub fn cancel_scheduled_values(&mut self, param: ParamId, time: f64) -> bool {
        match self.params.get_mut(&param) {
            Some(param) => {
                param.cancel_scheduled_values(time);
                true
            }
            None => false,
        }
    }

    pub(crate) fn new_param(&mut self, value: f64) -> ParamId {
        let id = self.next_param;
        self.next_param += 1;
        self.params.insert(id, AudioParam::new(value));
        id
    }
}
