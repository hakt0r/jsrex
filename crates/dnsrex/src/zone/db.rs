use std::collections::{HashMap, HashSet};

use crate::name::Name;
use crate::record::{Rdata, Rr, A, AAAA, ANY, CNAME, NS};
use super::parse::ParseError;

const MAX_CNAME_CHAIN: usize = 8;

#[derive(Debug)]
pub struct Zone {
    pub apex: Name,
    pub soa: Option<Rr>,
    pub negative_soa: Option<Rr>,
    pub ns: Vec<Rr>,
    pub nodes: HashMap<Name, Vec<Rr>>,
    pub cuts: Vec<Name>,
    pub empty: HashSet<Name>,
    pub negative_ttl: u32,
}

#[derive(Debug, Default)]
pub struct Answer<'a> {
    pub rcode: u8,
    pub aa: bool,
    pub answers: Vec<&'a Rr>,
    pub authority: Vec<&'a Rr>,
    pub additional: Vec<&'a Rr>,
    pub owner: Option<Name>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneEntry {
    pub name: String,
    pub rtype: &'static str,
    pub ttl: u32,
    pub value: String,
}

impl Zone {
    pub(crate) fn new(apex: Name) -> Self {
        Self {
            apex,
            soa: None,
            negative_soa: None,
            ns: Vec::new(),
            nodes: HashMap::new(),
            cuts: Vec::new(),
            empty: HashSet::new(),
            negative_ttl: 0,
        }
    }

    pub(crate) fn insert(&mut self, line: usize, rr: Rr) -> Result<(), ParseError> {
        if let Rdata::Soa { .. } = rr.data {
            if self.soa.is_some() {
                return Err(ParseError {
                    line,
                    message: "more than one SOA at the same apex".into(),
                });
            }
            self.soa = Some(rr.clone());
        }
        if matches!(rr.data, Rdata::Ns(_)) && rr.name == self.apex {
            self.ns.push(rr.clone());
        }
        let records = self.nodes.entry(rr.name.clone()).or_default();
        if records.iter().any(|existing| existing.data == rr.data) {
            return Ok(());
        }
        records.push(rr);
        Ok(())
    }

    fn check_cname_loops(&self) -> Result<(), ParseError> {
        for (name, records) in &self.nodes {
            let Some(cname) = records.iter().find(|rr| rr.rtype() == CNAME) else {
                continue;
            };
            let mut seen = HashSet::new();
            seen.insert(name.clone());
            let mut target = cname.data.name().cloned();
            while let Some(current) = target {
                if !seen.insert(current.clone()) {
                    return Err(ParseError {
                        line: 0,
                        message: format!("CNAME loop at {}", name.to_text()),
                    });
                }
                let Some(node) = self.nodes.get(&current) else {
                    break;
                };
                target = node
                    .iter()
                    .find(|rr| rr.rtype() == CNAME)
                    .and_then(|rr| rr.data.name().cloned());
            }
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self) -> Result<(), ParseError> {
        let soa = self.soa.as_ref().ok_or_else(|| ParseError {
            line: 0,
            message: "zone has no SOA".into(),
        })?;
        let Rdata::Soa { minimum, .. } = &soa.data else {
            return Err(ParseError {
                line: 0,
                message: "apex SOA is not an SOA".into(),
            });
        };
        self.negative_ttl = *minimum;
        let mut negative = soa.clone();
        negative.ttl = negative.ttl.min(*minimum);
        self.negative_soa = Some(negative);
        if self.ns.is_empty() {
            return Err(ParseError {
                line: 0,
                message: "zone has no apex NS".into(),
            });
        }

        for (name, records) in &self.nodes {
            let cnames = records.iter().filter(|rr| rr.rtype() == CNAME).count();
            if cnames > 0 && records.len() != cnames {
                return Err(ParseError {
                    line: 0,
                    message: format!("CNAME at {} coexists with other records", name.to_text()),
                });
            }
            if cnames > 0 && *name == self.apex {
                return Err(ParseError {
                    line: 0,
                    message: "CNAME at the zone apex".into(),
                });
            }
        }

        self.check_cname_loops()?;

        self.cuts = self
            .nodes
            .iter()
            .filter(|(name, records)| {
                *name != &self.apex && records.iter().any(|rr| rr.rtype() == NS)
            })
            .map(|(name, _)| name.clone())
            .collect();
        self.cuts
            .sort_by_key(|name| std::cmp::Reverse(name.as_wire().len()));

        for name in self.nodes.keys() {
            let mut parent = name.parent();
            while let Some(current) = parent {
                if !current.is_subdomain_of(&self.apex) || current == self.apex {
                    break;
                }
                if !self.nodes.contains_key(&current) {
                    self.empty.insert(current.clone());
                }
                parent = current.parent();
            }
        }

        for records in self.nodes.values_mut() {
            records.sort();
        }
        Ok(())
    }

    pub fn serial(&self) -> u32 {
        match &self.soa {
            Some(Rr {
                data: Rdata::Soa { serial, .. },
                ..
            }) => *serial,
            _ => 0,
        }
    }

    pub fn record_count(&self) -> usize {
        self.nodes.values().map(Vec::len).sum()
    }

    pub fn entries(&self) -> Vec<ZoneEntry> {
        let mut entries: Vec<ZoneEntry> = self
            .nodes
            .values()
            .flatten()
            .map(|rr| ZoneEntry {
                name: rr.name.to_text(),
                rtype: rr.data.type_name(),
                ttl: rr.ttl,
                value: rr.data.value_text(),
            })
            .collect();
        entries.sort_by(|left, right| {
            (&left.name, left.rtype, &left.value).cmp(&(&right.name, right.rtype, &right.value))
        });
        entries
    }

    fn wildcard_records(&self, qname: &Name) -> Option<&[Rr]> {
        let mut current = qname.parent()?;
        while current.is_subdomain_of(&self.apex) {
            if let Some(records) = self.nodes.get(&current.wildcard()?) {
                return Some(records.as_slice());
            }
            if current == self.apex {
                break;
            }
            current = current.parent()?;
        }
        None
    }
}

#[derive(Debug)]
pub struct Db {
    zones: Vec<Zone>,
}

impl Db {
    pub(crate) fn new(mut zones: Vec<Zone>) -> Self {
        zones.sort_by_key(|zone| std::cmp::Reverse(zone.apex.as_wire().len()));
        Self { zones }
    }

    pub fn empty() -> Self {
        Self { zones: Vec::new() }
    }

    pub fn zones(&self) -> &[Zone] {
        &self.zones
    }

    pub fn lookup(&self, qname: &Name, qtype: u16) -> Answer<'_> {
        let Some(zone) = self
            .zones
            .iter()
            .find(|zone| qname.is_subdomain_of(&zone.apex))
        else {
            return Answer {
                rcode: 5,
                ..Answer::default()
            };
        };
        if let Some(cut) = zone.cuts.iter().find(|cut| qname.is_subdomain_of(cut)) {
            return referral(zone, cut);
        }
        let Some(records) = zone.nodes.get(qname) else {
            return missing(zone, qname, qtype);
        };
        if qtype != CNAME && qtype != ANY {
            if let Some(cname) = records.iter().find(|rr| rr.rtype() == CNAME) {
                return cname_answer(zone, qtype, cname);
            }
        }
        let answers: Vec<&Rr> = records
            .iter()
            .filter(|rr| qtype == ANY || rr.rtype() == qtype)
            .collect();
        if answers.is_empty() {
            return negative(zone, true);
        }
        Answer {
            rcode: 0,
            aa: true,
            answers,
            authority: Vec::new(),
            additional: Vec::new(),
            owner: None,
        }
    }
}

fn missing<'a>(zone: &'a Zone, qname: &Name, qtype: u16) -> Answer<'a> {
    if zone.empty.contains(qname) {
        return negative(zone, true);
    }
    match zone.wildcard_records(qname) {
        Some(records) => wildcard_answer(zone, qname, qtype, records),
        None => negative(zone, false),
    }
}

fn wildcard_answer<'a>(
    zone: &'a Zone,
    qname: &Name,
    qtype: u16,
    records: &'a [Rr],
) -> Answer<'a> {
    if qtype != CNAME && qtype != ANY {
        if let Some(cname) = records.iter().find(|rr| rr.rtype() == CNAME) {
            return Answer {
                owner: Some(qname.clone()),
                ..cname_answer(zone, qtype, cname)
            };
        }
    }
    let answers: Vec<&Rr> = records
        .iter()
        .filter(|rr| qtype == ANY || rr.rtype() == qtype)
        .collect();
    if answers.is_empty() {
        return negative(zone, true);
    }
    Answer {
        rcode: 0,
        aa: true,
        answers,
        authority: Vec::new(),
        additional: Vec::new(),
        owner: Some(qname.clone()),
    }
}

fn cname_answer<'a>(zone: &'a Zone, qtype: u16, cname: &'a Rr) -> Answer<'a> {
    let mut answers = vec![cname];
    let mut target = match &cname.data {
        Rdata::Cname(name) => name.clone(),
        _ => return negative(zone, true),
    };
    for _ in 0..MAX_CNAME_CHAIN {
        if !target.is_subdomain_of(&zone.apex) {
            break;
        }
        let Some(node) = zone.nodes.get(&target) else {
            break;
        };
        if qtype != ANY {
            if let Some(next) = node.iter().find(|rr| rr.rtype() == CNAME) {
                answers.push(next);
                target = match &next.data {
                    Rdata::Cname(name) => name.clone(),
                    _ => break,
                };
                continue;
            }
        }
        let found: Vec<&Rr> = node
            .iter()
            .filter(|rr| qtype == ANY || rr.rtype() == qtype)
            .collect();
        if !found.is_empty() {
            answers.extend(found);
        }
        break;
    }
    Answer {
        rcode: 0,
        aa: true,
        answers,
        authority: Vec::new(),
        additional: Vec::new(),
        owner: None,
    }
}

fn referral<'a>(zone: &'a Zone, cut: &Name) -> Answer<'a> {
    let mut authority = Vec::new();
    let mut additional = Vec::new();
    if let Some(records) = zone.nodes.get(cut) {
        authority.extend(records.iter().filter(|rr| rr.rtype() == NS));
    }
    for ns in &authority {
        let Some(target) = ns.data.name() else {
            continue;
        };
        if !target.is_subdomain_of(&zone.apex) {
            continue;
        }
        if let Some(records) = zone.nodes.get(target) {
            additional.extend(records.iter().filter(|rr| rr.rtype() == A || rr.rtype() == AAAA));
        }
    }
    Answer {
        rcode: 0,
        aa: false,
        answers: Vec::new(),
        authority,
        additional,
        owner: None,
    }
}

fn negative<'a>(zone: &'a Zone, exists: bool) -> Answer<'a> {
    let authority = zone.negative_soa.iter().collect();
    Answer {
        rcode: if exists { 0 } else { 3 },
        aa: true,
        answers: Vec::new(),
        authority,
        additional: Vec::new(),
        owner: None,
    }
}

#[cfg(test)]
mod tests;
