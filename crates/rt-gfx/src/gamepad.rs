use gilrs::{Axis, Button, EventType, Gamepad, Gilrs};

use crate::input::{InputState, PadReading};

const MAX_PADS: usize = 4;

const BUTTONS: [(Button, &str); 16] = [
    (Button::South, "a"),
    (Button::East, "b"),
    (Button::West, "x"),
    (Button::North, "y"),
    (Button::LeftTrigger, "lb"),
    (Button::RightTrigger, "rb"),
    (Button::Start, "start"),
    (Button::Select, "select"),
    (Button::LeftThumb, "ls"),
    (Button::RightThumb, "rs"),
    (Button::DPadUp, "dpadUp"),
    (Button::DPadDown, "dpadDown"),
    (Button::DPadLeft, "dpadLeft"),
    (Button::DPadRight, "dpadRight"),
    (Button::LeftTrigger2, "lt"),
    (Button::RightTrigger2, "rt"),
];

pub struct Pads {
    gilrs: Option<Gilrs>,
}

impl Pads {
    pub fn new() -> Self {
        Self {
            gilrs: Gilrs::new().ok(),
        }
    }

    pub fn poll(&mut self, input: &mut InputState) {
        let Some(gilrs) = self.gilrs.as_mut() else {
            return;
        };
        let pressed = drain_presses(gilrs);
        let readings = read_pads(gilrs);
        input.apply_pads(&readings, &pressed);
        for (id, gamepad) in gilrs.gamepads().take(MAX_PADS) {
            let id = usize::from(id) as u32;
            input.apply_pad_buttons(id, &pressed_buttons(&gamepad));
        }
    }
}

fn drain_presses(gilrs: &mut Gilrs) -> Vec<(u32, &'static str)> {
    let mut pressed = Vec::new();
    while let Some(event) = gilrs.next_event() {
        if let EventType::ButtonPressed(button, _) = event.event {
            if let Some(name) = button_name(button) {
                pressed.push((usize::from(event.id) as u32, name));
            }
        }
    }
    pressed
}

fn read_pads(gilrs: &Gilrs) -> Vec<PadReading> {
    gilrs
        .gamepads()
        .take(MAX_PADS)
        .map(|(id, gamepad)| PadReading {
            id: usize::from(id) as u32,
            lx: axis(&gamepad, Axis::LeftStickX),
            ly: axis(&gamepad, Axis::LeftStickY),
            rx: axis(&gamepad, Axis::RightStickX),
            ry: axis(&gamepad, Axis::RightStickY),
            lt: trigger(&gamepad, Button::LeftTrigger2),
            rt: trigger(&gamepad, Button::RightTrigger2),
        })
        .collect()
}

fn axis(gamepad: &Gamepad, axis: Axis) -> f32 {
    gamepad.value(axis).clamp(-1.0, 1.0)
}

fn trigger(gamepad: &Gamepad, analog: Button) -> f32 {
    let value = gamepad
        .button_data(analog)
        .map(|data| data.value())
        .unwrap_or(0.0);
    if value > 0.0 {
        return value.clamp(0.0, 1.0);
    }
    if gamepad.is_pressed(analog) {
        1.0
    } else {
        0.0
    }
}

fn pressed_buttons(gamepad: &Gamepad) -> Vec<&'static str> {
    BUTTONS
        .iter()
        .filter(|(button, _)| gamepad.is_pressed(*button))
        .map(|(_, name)| *name)
        .collect()
}

pub fn button_name(button: Button) -> Option<&'static str> {
    match button {
        Button::South => Some("a"),
        Button::East => Some("b"),
        Button::West => Some("x"),
        Button::North => Some("y"),
        Button::LeftTrigger => Some("lb"),
        Button::RightTrigger => Some("rb"),
        Button::Start => Some("start"),
        Button::Select => Some("select"),
        Button::LeftThumb => Some("ls"),
        Button::RightThumb => Some("rs"),
        Button::DPadUp => Some("dpadUp"),
        Button::DPadDown => Some("dpadDown"),
        Button::DPadLeft => Some("dpadLeft"),
        Button::DPadRight => Some("dpadRight"),
        Button::LeftTrigger2 => Some("lt"),
        Button::RightTrigger2 => Some("rt"),
        _ => None,
    }
}
