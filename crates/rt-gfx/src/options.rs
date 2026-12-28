use serde::Deserialize;

use crate::error::gfx;

const MAX_WINDOW_SIZE: u32 = 16384;
const DEFAULT_WIDTH: u32 = 1280;
const DEFAULT_HEIGHT: u32 = 720;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WindowOptions {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub vsync: bool,
    pub resizable: bool,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "jsrex".to_owned(),
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            fullscreen: false,
            vsync: true,
            resizable: true,
        }
    }
}

pub fn parse_window_options(json: &str) -> Result<WindowOptions, String> {
    let options: WindowOptions =
        serde_json::from_str(json).map_err(|error| gfx(format!("window options: {error}")))?;
    validate(options)
}

fn validate(options: WindowOptions) -> Result<WindowOptions, String> {
    check_dimension(options.width, "width")?;
    check_dimension(options.height, "height")?;
    Ok(options)
}

fn check_dimension(value: u32, what: &str) -> Result<(), String> {
    if value == 0 || value > MAX_WINDOW_SIZE {
        return Err(gfx(format!(
            "window {what} must be between 1 and {MAX_WINDOW_SIZE}"
        )));
    }
    Ok(())
}
