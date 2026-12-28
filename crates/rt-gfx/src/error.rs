pub fn gfx(message: impl AsRef<str>) -> String {
    format!("rt:gfx: {}", message.as_ref())
}
