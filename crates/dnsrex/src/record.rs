use std::net::{Ipv4Addr, Ipv6Addr};

use crate::name::Name;

pub const A: u16 = 1;
pub const NS: u16 = 2;
pub const CNAME: u16 = 5;
pub const SOA: u16 = 6;
pub const PTR: u16 = 12;
pub const MX: u16 = 15;
pub const TXT: u16 = 16;
pub const AAAA: u16 = 28;
pub const SRV: u16 = 33;
pub const OPT: u16 = 41;
pub const IXFR: u16 = 251;
pub const AXFR: u16 = 252;
pub const ANY: u16 = 255;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rdata {
    A(Ipv4Addr),
    Aaaa(Ipv6Addr),
    Ns(Name),
    Cname(Name),
    Ptr(Name),
    Mx { preference: u16, exchange: Name },
    Txt(Vec<u8>),
    Srv { priority: u16, weight: u16, port: u16, target: Name },
    Soa {
        mname: Name,
        rname: Name,
        serial: u32,
        refresh: u32,
        retry: u32,
        expire: u32,
        minimum: u32,
    },
}

impl Rdata {
    pub fn rtype(&self) -> u16 {
        match self {
            Self::A(_) => A,
            Self::Aaaa(_) => AAAA,
            Self::Ns(_) => NS,
            Self::Cname(_) => CNAME,
            Self::Ptr(_) => PTR,
            Self::Mx { .. } => MX,
            Self::Txt(_) => TXT,
            Self::Srv { .. } => SRV,
            Self::Soa { .. } => SOA,
        }
    }

    pub fn name(&self) -> Option<&Name> {
        match self {
            Self::Ns(name) | Self::Cname(name) | Self::Ptr(name) => Some(name),
            Self::Mx { exchange, .. } => Some(exchange),
            Self::Srv { target, .. } => Some(target),
            Self::Soa { mname, .. } => Some(mname),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::A(_) => "A",
            Self::Aaaa(_) => "AAAA",
            Self::Ns(_) => "NS",
            Self::Cname(_) => "CNAME",
            Self::Ptr(_) => "PTR",
            Self::Mx { .. } => "MX",
            Self::Txt(_) => "TXT",
            Self::Srv { .. } => "SRV",
            Self::Soa { .. } => "SOA",
        }
    }

    pub fn value_text(&self) -> String {
        match self {
            Self::A(ip) => ip.to_string(),
            Self::Aaaa(ip) => ip.to_string(),
            Self::Ns(name) | Self::Cname(name) | Self::Ptr(name) => name.to_text(),
            Self::Mx {
                preference,
                exchange,
            } => format!("{preference} {}", exchange.to_text()),
            Self::Srv {
                priority,
                weight,
                port,
                target,
            } => format!("{priority} {weight} {port} {}", target.to_text()),
            Self::Soa {
                mname,
                rname,
                serial,
                refresh,
                retry,
                expire,
                minimum,
            } => format!(
                "{} {} {serial} {refresh} {retry} {expire} {minimum}",
                mname.to_text(),
                rname.to_text()
            ),
            Self::Txt(text) => String::from_utf8_lossy(text).into_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rr {
    pub name: Name,
    pub ttl: u32,
    pub data: Rdata,
}

impl Rr {
    pub fn new(name: Name, ttl: u32, data: Rdata) -> Self {
        Self { name, ttl, data }
    }

    pub fn rtype(&self) -> u16 {
        self.data.rtype()
    }
}
