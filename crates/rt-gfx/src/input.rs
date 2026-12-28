use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

use crate::error::gfx;

#[derive(Debug, Clone, Copy, Default)]
pub struct PadReading {
    pub id: u32,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub lt: f32,
    pub rt: f32,
}

#[derive(Debug, Clone, Default)]
pub struct PadState {
    pub connected: bool,
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub lt: f32,
    pub rt: f32,
    pub down: BTreeSet<&'static str>,
    pub pressed: Vec<&'static str>,
}

#[derive(Debug, Clone, Default)]
pub struct MouseState {
    pub x: f64,
    pub y: f64,
    pub down: BTreeSet<&'static str>,
}

#[derive(Debug, Clone, Default)]
pub struct InputState {
    pub closed: bool,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    keys: BTreeSet<String>,
    pressed_keys: Vec<String>,
    mouse: MouseState,
    pads: BTreeMap<u32, PadState>,
}

pub fn key_name(code: KeyCode) -> String {
    format!("{code:?}")
}

pub fn mouse_button_name(button: MouseButton) -> Option<&'static str> {
    match button {
        MouseButton::Left => Some("left"),
        MouseButton::Right => Some("right"),
        MouseButton::Middle => Some("middle"),
        MouseButton::Back => Some("back"),
        MouseButton::Forward => Some("forward"),
        MouseButton::Other(_) => None,
    }
}

impl InputState {
    pub fn key_down(&mut self, name: String, repeat: bool) {
        if self.keys.contains(&name) {
            return;
        }
        if repeat {
            return;
        }
        self.keys.insert(name.clone());
        self.pressed_keys.push(name);
    }

    pub fn key_up(&mut self, name: &str) {
        self.keys.remove(name);
    }

    pub fn mouse_moved(&mut self, x: f64, y: f64) {
        self.mouse.x = x;
        self.mouse.y = y;
    }

    pub fn mouse_button(&mut self, name: &'static str, pressed: bool) {
        if pressed {
            self.mouse.down.insert(name);
        } else {
            self.mouse.down.remove(name);
        }
    }

    pub fn set_closed(&mut self) {
        self.closed = true;
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.width = width;
            self.height = height;
        }
    }

    pub fn set_fps(&mut self, fps: f32) {
        self.fps = finite(fps);
    }

    pub fn apply_pads(&mut self, readings: &[PadReading], pressed: &[(u32, &'static str)]) {
        let connected: BTreeSet<u32> = readings.iter().map(|reading| reading.id).collect();
        self.pads.retain(|id, _| connected.contains(id));
        for reading in readings {
            let pad = self.pads.entry(reading.id).or_default();
            pad.connected = true;
            pad.lx = finite(reading.lx);
            pad.ly = finite(reading.ly);
            pad.rx = finite(reading.rx);
            pad.ry = finite(reading.ry);
            pad.lt = finite(reading.lt);
            pad.rt = finite(reading.rt);
        }
        for &(id, name) in pressed {
            if let Some(pad) = self.pads.get_mut(&id) {
                pad.pressed.push(name);
            }
        }
    }

    pub fn apply_pad_buttons(&mut self, id: u32, buttons: &[&'static str]) {
        if let Some(pad) = self.pads.get_mut(&id) {
            pad.down = buttons.iter().copied().collect();
        }
    }

    pub fn poll_json(&mut self) -> Result<String, String> {
        let result = self.serialize();
        self.pressed_keys.clear();
        for pad in self.pads.values_mut() {
            pad.pressed.clear();
        }
        result
    }

    fn serialize(&self) -> Result<String, String> {
        let keys: Vec<&str> = self.keys.iter().map(String::as_str).collect();
        let pressed: Vec<&str> = self.pressed_keys.iter().map(String::as_str).collect();
        let down: Vec<&str> = self.mouse.down.iter().copied().collect();
        let pads: Vec<PadJson> = self
            .pads
            .values()
            .filter(|pad| pad.connected)
            .take(4)
            .map(pad_json)
            .collect();
        let snapshot = SnapshotJson {
            closed: self.closed,
            width: self.width,
            height: self.height,
            fps: finite(self.fps),
            keys,
            pressed,
            mouse: MouseJson {
                x: self.mouse.x,
                y: self.mouse.y,
                down,
            },
            pads,
        };
        serde_json::to_string(&snapshot).map_err(|error| gfx(format!("input snapshot: {error}")))
    }
}

fn pad_json(pad: &PadState) -> PadJson<'_> {
    PadJson {
        connected: pad.connected,
        lx: finite(pad.lx),
        ly: finite(pad.ly),
        rx: finite(pad.rx),
        ry: finite(pad.ry),
        lt: finite(pad.lt),
        rt: finite(pad.rt),
        down: pad.down.iter().copied().collect(),
        pressed: pad.pressed.iter().copied().collect(),
    }
}

fn finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

#[derive(Serialize)]
struct SnapshotJson<'a> {
    closed: bool,
    width: u32,
    height: u32,
    fps: f32,
    keys: Vec<&'a str>,
    pressed: Vec<&'a str>,
    mouse: MouseJson<'a>,
    pads: Vec<PadJson<'a>>,
}

#[derive(Serialize)]
struct MouseJson<'a> {
    x: f64,
    y: f64,
    down: Vec<&'a str>,
}

#[derive(Serialize)]
struct PadJson<'a> {
    connected: bool,
    lx: f32,
    ly: f32,
    rx: f32,
    ry: f32,
    lt: f32,
    rt: f32,
    down: Vec<&'a str>,
    pressed: Vec<&'a str>,
}
