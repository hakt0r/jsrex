use std::fmt;
use std::hash::Hash;

const MAX_NAME: usize = 255;
const MAX_LABEL: usize = 63;
const MAX_POINTERS: usize = 128;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(Box<[u8]>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameError(&'static str);

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for NameError {}

impl Name {
    pub fn root() -> Self {
        Self(Box::new([0]))
    }

    pub fn from_text(text: &str) -> Result<Self, NameError> {
        let text = text.strip_suffix('.').unwrap_or(text);
        if text.is_empty() {
            return Ok(Self::root());
        }
        let mut wire = Vec::with_capacity(text.len() + 2);
        for label in text.split('.') {
            if label.is_empty() {
                return Err(NameError("empty label"));
            }
            if label.len() > MAX_LABEL {
                return Err(NameError("label longer than 63 bytes"));
            }
            wire.push(label.len() as u8);
            wire.extend(label.bytes().map(|byte| byte.to_ascii_lowercase()));
        }
        wire.push(0);
        if wire.len() > MAX_NAME {
            return Err(NameError("name longer than 255 bytes"));
        }
        Ok(Self(wire.into_boxed_slice()))
    }

    pub fn from_wire(message: &[u8], start: usize) -> Result<(Self, usize), NameError> {
        Self::from_wire_impl(message, start, true)
    }

    pub fn from_wire_exact(message: &[u8], start: usize) -> Result<(Self, usize), NameError> {
        Self::from_wire_impl(message, start, false)
    }

    fn from_wire_impl(
        message: &[u8],
        start: usize,
        lowercase: bool,
    ) -> Result<(Self, usize), NameError> {
        let mut wire = Vec::with_capacity(32);
        let mut at = start;
        let mut consumed = 0;
        let mut jumped = false;
        let mut pointers = 0;
        loop {
            let len = *message.get(at).ok_or(NameError("truncated name"))?;
            if len & 0xc0 == 0xc0 {
                let low = *message.get(at + 1).ok_or(NameError("truncated pointer"))?;
                let target = (((len & 0x3f) as usize) << 8) | low as usize;
                if target >= at {
                    return Err(NameError("forward compression pointer"));
                }
                if !jumped {
                    consumed = at + 2 - start;
                    jumped = true;
                }
                pointers += 1;
                if pointers > MAX_POINTERS {
                    return Err(NameError("compression pointer loop"));
                }
                at = target;
                continue;
            }
            if len & 0xc0 != 0 {
                return Err(NameError("reserved label bits"));
            }
            let len = len as usize;
            if len == 0 {
                wire.push(0);
                if !jumped {
                    consumed = at + 1 - start;
                }
                break;
            }
            let end = at.checked_add(1 + len).ok_or(NameError("name overflow"))?;
            let label = message.get(at + 1..end).ok_or(NameError("truncated label"))?;
            if wire.len() + 1 + len > MAX_NAME {
                return Err(NameError("name longer than 255 bytes"));
            }
            wire.push(len as u8);
            if lowercase {
                wire.extend(label.iter().map(|byte| byte.to_ascii_lowercase()));
            } else {
                wire.extend_from_slice(label);
            }
            at = end;
        }
        Ok((Self(wire.into_boxed_slice()), consumed))
    }

    pub fn as_wire(&self) -> &[u8] {
        &self.0
    }

    pub fn lower(&self) -> Name {
        let mut wire = self.0.to_vec();
        let mut at = 0;
        while at < wire.len() {
            let len = wire[at] as usize;
            if len == 0 {
                break;
            }
            for byte in &mut wire[at + 1..at + 1 + len] {
                *byte = byte.to_ascii_lowercase();
            }
            at += 1 + len;
        }
        Self(wire.into_boxed_slice())
    }

    pub fn is_subdomain_of(&self, apex: &Name) -> bool {
        let mut at = 0;
        while at < self.0.len() {
            if self.0[at..] == apex.0[..] {
                return true;
            }
            let len = self.0[at] as usize;
            if len == 0 {
                break;
            }
            at += 1 + len;
        }
        false
    }

    pub fn wildcard(&self) -> Option<Name> {
        let mut wire = Vec::with_capacity(self.0.len() + 2);
        wire.push(1);
        wire.push(b'*');
        wire.extend_from_slice(&self.0);
        if wire.len() > MAX_NAME {
            return None;
        }
        Some(Self(wire.into_boxed_slice()))
    }

    pub fn parent(&self) -> Option<Name> {
        let len = *self.0.first()? as usize;
        if len == 0 {
            return None;
        }
        Some(Self(self.0[1 + len..].to_vec().into_boxed_slice()))
    }

    pub fn to_text(&self) -> String {
        if self.0.len() == 1 {
            return ".".to_string();
        }
        let mut out = String::new();
        let mut at = 0;
        while at < self.0.len() {
            let len = self.0[at] as usize;
            if len == 0 {
                break;
            }
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(&String::from_utf8_lossy(&self.0[at + 1..at + 1 + len]));
            at += 1 + len;
        }
        out
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_text())
    }
}

pub fn reverse_v4(address: std::net::Ipv4Addr) -> Result<Name, NameError> {
    let octets = address.octets();
    Name::from_text(&format!(
        "{}.{}.{}.{}.in-addr.arpa",
        octets[3], octets[2], octets[1], octets[0]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_wire_round_trip() {
        let name = Name::from_text("WWW.Example.COM.").unwrap();
        assert_eq!(name.to_text(), "www.example.com");
        let (decoded, used) = Name::from_wire(name.as_wire(), 0).unwrap();
        assert_eq!(decoded, name);
        assert_eq!(used, name.as_wire().len());
    }

    #[test]
    fn root_is_a_suffix() {
        let root = Name::root();
        let name = Name::from_text("example.com").unwrap();
        assert!(name.is_subdomain_of(&root));
        assert!(name.is_subdomain_of(&Name::from_text("com").unwrap()));
        assert!(!Name::from_text("notexample.com")
            .unwrap()
            .is_subdomain_of(&name));
    }

    #[test]
    fn compression_must_point_backwards() {
        let packet = [0xc0, 0x02, 0x00];
        assert!(Name::from_wire(&packet, 0).is_err());
    }
}
