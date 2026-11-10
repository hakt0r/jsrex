//! The declarative scene and window-option shapes accepted over the ABI.
//!
//! Every field is optional; unknown fields are ignored by serde and an unknown
//! `kind` is a parse error, so a malformed scene is rejected instead of
//! panicking the UI thread.

use gpui::{rgb, rgba, Rgba};
use serde::Deserialize;

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct WindowOptions {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub background: String,
}

impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "jsrex".to_owned(),
            width: 480.0,
            height: 320.0,
            background: "#ffffff".to_owned(),
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Scene {
    Column(Container),
    Row(Container),
    Label(Label),
    Button(Button),
    Spacer,
    Divider(Divider),
}

impl Default for Scene {
    fn default() -> Self {
        Scene::Column(Container::default())
    }
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Container {
    pub gap: Option<f32>,
    pub padding: Option<f32>,
    pub background: Option<String>,
    pub border: Option<String>,
    pub radius: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub grow: bool,
    pub align: Option<Align>,
    pub justify: Option<Justify>,
    pub children: Vec<Scene>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Label {
    pub text: String,
    pub size: Option<f32>,
    pub color: Option<String>,
    pub bold: bool,
    pub wrap: bool,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Button {
    pub id: u32,
    pub label: String,
    pub size: Option<f32>,
    pub color: Option<String>,
    pub background: Option<String>,
    pub padding: Option<f32>,
    pub radius: Option<f32>,
    pub bold: bool,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Divider {
    pub color: Option<String>,
}

pub fn parse_scene(json: &str) -> Result<Scene, String> {
    serde_json::from_str(json).map_err(|error| error.to_string())
}

pub fn parse_window_options(json: &str) -> Result<WindowOptions, String> {
    if json.trim().is_empty() {
        return Ok(WindowOptions::default());
    }
    serde_json::from_str(json).map_err(|error| error.to_string())
}

pub fn parse_color(input: &str) -> Rgba {
    parse_hex(input).map_or(rgb(0x000000), |(red, green, blue, alpha)| {
        rgba(compose(red, green, blue, alpha))
    })
}

fn compose(red: u8, green: u8, blue: u8, alpha: u8) -> u32 {
    (u32::from(red) << 24) | (u32::from(green) << 16) | (u32::from(blue) << 8) | u32::from(alpha)
}

fn parse_hex(input: &str) -> Option<(u8, u8, u8, u8)> {
    let hex = input.strip_prefix('#')?;
    let bytes = hex.as_bytes();
    match bytes.len() {
        6 => Some((pair(bytes, 0)?, pair(bytes, 2)?, pair(bytes, 4)?, 255)),
        8 => Some((
            pair(bytes, 0)?,
            pair(bytes, 2)?,
            pair(bytes, 4)?,
            pair(bytes, 6)?,
        )),
        _ => None,
    }
}

fn pair(bytes: &[u8], at: usize) -> Option<u8> {
    Some(digit(*bytes.get(at)?)? * 16 + digit(*bytes.get(at + 1)?)?)
}

fn digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_shapes() {
        let scene: Scene = parse_scene(
            r##"{"kind":"column","gap":8,"padding":12,"background":"#101010",
                "border":"#333333","radius":6,"width":300,"height":200,
                "align":"center","justify":"between","children":[
                  {"kind":"label","text":"hi","size":18,"color":"#ffffff","bold":true},
                  {"kind":"button","id":7,"label":"go","background":"#3366ff"},
                  {"kind":"spacer"},
                  {"kind":"divider","color":"#444444"}
                ]}"##,
        )
        .expect("scene");

        let Scene::Column(container) = scene else {
            panic!("expected a column");
        };
        assert_eq!(container.gap, Some(8.0));
        assert_eq!(container.align, Some(Align::Center));
        assert_eq!(container.justify, Some(Justify::Between));
        assert_eq!(container.children.len(), 4);
        assert!(matches!(container.children[1], Scene::Button(_)));
    }

    #[test]
    fn unknown_kinds_are_rejected() {
        let error = parse_scene(r#"{"kind":"canvas"}"#).expect_err("unknown kind");
        assert!(error.contains("canvas"), "{error}");
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let scene = parse_scene(r#"{"kind":"label","text":"x","nonsense":true}"#).expect("scene");
        assert_eq!(
            scene,
            Scene::Label(Label {
                text: "x".into(),
                ..Default::default()
            })
        );
    }

    #[test]
    fn window_options_default_when_empty() {
        let options = parse_window_options("").expect("options");
        assert_eq!(options, WindowOptions::default());
        assert_eq!(options.title, "jsrex");
        assert_eq!(options.width, 480.0);
        assert_eq!(options.height, 320.0);
    }

    #[test]
    fn colors_parse_hex_and_fall_back() {
        assert_eq!(parse_color("#ff0000"), rgb(0xff0000));
        assert_eq!(parse_color("#00ff00aa"), rgba(0x00ff00aa));
        assert_eq!(parse_color("not-a-color"), rgb(0x000000));
        assert_eq!(parse_color("#12345"), rgb(0x000000));
        assert_eq!(parse_color("#💥💥💥"), rgb(0x000000));
    }
}
