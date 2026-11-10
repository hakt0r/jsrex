use std::collections::HashMap;

use crate::name::Name;
use crate::record::{Rdata, Rr, OPT};

pub struct Encoder {
    out: Vec<u8>,
    names: HashMap<Vec<u8>, u16>,
}

impl Encoder {
    pub fn new(capacity: usize) -> Self {
        Self {
            out: Vec::with_capacity(capacity),
            names: HashMap::new(),
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.out
    }

    pub fn len(&self) -> usize {
        self.out.len()
    }

    pub fn is_empty(&self) -> bool {
        self.out.is_empty()
    }

    pub fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    pub fn u16(&mut self, value: u16) {
        self.out.extend_from_slice(&value.to_be_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.out.extend_from_slice(&value.to_be_bytes());
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.out.extend_from_slice(value);
    }

    pub fn patch_u16(&mut self, at: usize, value: u16) {
        self.out[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }

    pub fn name(&mut self, name: &Name) {
        let wire = name.as_wire();
        let mut at = 0;
        while at < wire.len() {
            let suffix = &wire[at..];
            if let Some(&offset) = self.names.get(suffix) {
                let pointer = 0xc000 | offset;
                self.u16(pointer);
                return;
            }
            let len = wire[at] as usize;
            if len == 0 {
                self.u8(0);
                return;
            }
            let offset = self.out.len();
            if offset < 0x4000 {
                self.names.entry(suffix.to_vec()).or_insert(offset as u16);
            }
            self.out.extend_from_slice(&wire[at..at + 1 + len]);
            at += 1 + len;
        }
    }

    pub fn rr(&mut self, rr: &Rr) {
        self.rr_named(rr, &rr.name);
    }

    pub fn rr_named(&mut self, rr: &Rr, owner: &Name) {
        self.name(owner);
        self.u16(rr.rtype());
        self.u16(1);
        self.u32(rr.ttl);
        let length_at = self.out.len();
        self.u16(0);
        let start = self.out.len();
        self.rdata(&rr.data);
        let length = (self.out.len() - start) as u16;
        self.patch_u16(length_at, length);
    }

    pub fn opt(&mut self, udp_size: u16, ext_rcode: u8, do_bit: bool) {
        self.u8(0);
        self.u16(OPT);
        self.u16(udp_size);
        let flags = ((ext_rcode as u32) << 24) | if do_bit { 0x8000 } else { 0 };
        self.u32(flags);
        self.u16(0);
    }

    fn rdata(&mut self, data: &Rdata) {
        match data {
            Rdata::A(ip) => self.bytes(&ip.octets()),
            Rdata::Aaaa(ip) => self.bytes(&ip.octets()),
            Rdata::Ns(name) | Rdata::Cname(name) | Rdata::Ptr(name) => self.name(name),
            Rdata::Mx {
                preference,
                exchange,
            } => {
                self.u16(*preference);
                self.name(exchange);
            }
            Rdata::Srv {
                priority,
                weight,
                port,
                target,
            } => {
                self.u16(*priority);
                self.u16(*weight);
                self.u16(*port);
                self.name(target);
            }
            Rdata::Soa {
                mname,
                rname,
                serial,
                refresh,
                retry,
                expire,
                minimum,
            } => {
                self.name(mname);
                self.name(rname);
                self.u32(*serial);
                self.u32(*refresh);
                self.u32(*retry);
                self.u32(*expire);
                self.u32(*minimum);
            }
            Rdata::Txt(text) => {
                if text.is_empty() {
                    self.u8(0);
                    return;
                }
                for chunk in text.chunks(255) {
                    self.u8(chunk.len() as u8);
                    self.bytes(chunk);
                }
            }
        }
    }
}
