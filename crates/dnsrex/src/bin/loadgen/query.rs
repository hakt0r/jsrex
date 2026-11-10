use std::io;

use dnsrex::name::Name;
use dnsrex::record::{A, AAAA, ANY, MX, TXT};
use dnsrex::wire::Encoder;

use crate::config::{invalid, Config, TypeChoice};

const NX_VARIANTS: usize = 8;
const NODATA_TYPES: [u16; 4] = [65, 35, 99, 13];

pub struct Templates {
    normal: Vec<Vec<u8>>,
    mixed: Vec<Vec<u8>>,
    mix_pct: u32,
}

impl Templates {
    pub fn new(config: &Config) -> io::Result<Self> {
        let base = Name::from_text(&config.name)
            .map_err(|error| invalid(format!("invalid --name: {error}")))?;
        let normal = types(config.qtype)
            .iter()
            .map(|&qtype| encode(&base, qtype, config.edns))
            .collect();
        let mixed = mixed_templates(&base, &config.name, config.edns);
        Ok(Self {
            normal,
            mixed,
            mix_pct: config.mix_pct,
        })
    }

    pub fn pick(&self, rng: &mut Rng) -> &[u8] {
        let pool = if self.mix_pct > 0 && rng.below(100) < u64::from(self.mix_pct) {
            &self.mixed
        } else {
            &self.normal
        };
        &pool[rng.below(pool.len() as u64) as usize]
    }
}

fn types(choice: TypeChoice) -> Vec<u16> {
    match choice {
        TypeChoice::Fixed(qtype) => vec![qtype],
        TypeChoice::Random => vec![A, AAAA, MX, TXT, ANY],
    }
}

fn mixed_templates(base: &Name, text: &str, edns: Option<u16>) -> Vec<Vec<u8>> {
    let mut mixed: Vec<Vec<u8>> = (0..NX_VARIANTS)
        .filter_map(|index| nx_name(text, index))
        .map(|name| encode(&name, A, edns))
        .collect();
    mixed.extend(NODATA_TYPES.iter().map(|&qtype| encode(base, qtype, edns)));
    mixed
}

fn nx_name(text: &str, index: usize) -> Option<Name> {
    let host = text.trim_end_matches('.');
    let candidate = if host.is_empty() {
        format!("nx{index}")
    } else {
        format!("nx{index}.{host}")
    };
    Name::from_text(&candidate).ok()
}

fn encode(name: &Name, qtype: u16, edns: Option<u16>) -> Vec<u8> {
    let mut encoder = Encoder::new(64);
    encoder.u16(0);
    encoder.u16(0x0100);
    encoder.u16(1);
    encoder.u16(0);
    encoder.u16(0);
    encoder.u16(u16::from(edns.is_some()));
    encoder.name(name);
    encoder.u16(qtype);
    encoder.u16(1);
    if let Some(size) = edns {
        encoder.opt(size, 0, false);
    }
    encoder.into_bytes()
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value >> 12;
        value ^= value << 25;
        value ^= value >> 27;
        self.0 = value;
        value.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next_u64() % bound
        }
    }

    pub fn fill(&mut self, out: &mut Vec<u8>, len: usize) {
        out.clear();
        out.reserve(len);
        while out.len() < len {
            out.extend_from_slice(&self.next_u64().to_le_bytes());
        }
        out.truncate(len);
    }
}
