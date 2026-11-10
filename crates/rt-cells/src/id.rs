use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellId {
    pub class: String,
    pub id: String,
}

impl CellId {
    pub fn new(class: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            class: class.into(),
            id: id.into(),
        }
    }

    pub(crate) fn dir(&self, root: &Path) -> PathBuf {
        root.join("cells")
            .join(sanitize(&self.class))
            .join(sanitize(&self.id))
    }
}

pub(crate) fn sanitize(value: &str) -> String {
    const HEX: [u8; 16] = *b"0123456789abcdef";
    if value.is_empty() {
        return "_".to_string();
    }
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            out.push(char::from(byte));
        } else {
            out.push('_');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_components_never_escape_the_root() {
        let id = CellId::new("../../etc", "a/b c");
        let dir = id.dir(Path::new("/state"));
        assert_eq!(
            dir,
            Path::new("/state/cells/_2e_2e_2f_2e_2e_2fetc/a_2fb_20c")
        );
    }

    #[test]
    fn empty_components_are_named() {
        assert_eq!(sanitize(""), "_");
        assert_eq!(sanitize("_"), "_5f");
    }
}
