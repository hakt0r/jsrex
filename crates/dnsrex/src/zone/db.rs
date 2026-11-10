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
mod tests {
    use super::*;
    use crate::zone::parse;

    const DATA: &str = "\
$TTL 300
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= ns1.example.com:192.0.2.53
= *.example.com:192.0.2.9
6 *.example.com:2001:db8::9
= www.example.com:192.0.2.80
= *.sub.example.com:192.0.2.10
C *.alias.example.com:www.example.com
= host.branch.example.com:192.0.2.11
";

    fn name(text: &str) -> Name {
        Name::from_text(text).unwrap()
    }

    #[test]
    fn wildcard_a_and_aaaa_use_the_queried_owner() {
        let db = parse(DATA).unwrap();
        let qname = name("x.example.com");
        let answer = db.lookup(&qname, A);
        assert_eq!(answer.answers.len(), 1);
        assert_eq!(answer.answers[0].name, name("*.example.com"));
        assert_eq!(answer.owner.as_ref(), Some(&qname));

        let answer = db.lookup(&qname, AAAA);
        assert_eq!(answer.answers.len(), 1);
        assert_eq!(answer.owner.as_ref(), Some(&qname));
    }

    #[test]
    fn wildcard_uses_the_closest_ancestor() {
        let db = parse(DATA).unwrap();
        let answer = db.lookup(&name("y.sub.example.com"), A);
        assert_eq!(answer.answers[0].name, name("*.sub.example.com"));
    }

    #[test]
    fn wildcard_cname_still_chases_the_chain() {
        let db = parse(DATA).unwrap();
        let qname = name("x.alias.example.com");
        let answer = db.lookup(&qname, A);
        assert_eq!(answer.owner.as_ref(), Some(&qname));
        assert_eq!(answer.answers.len(), 2);
        assert_eq!(answer.answers[0].rtype(), CNAME);
        assert_eq!(answer.answers[1].name, name("www.example.com"));
    }

    #[test]
    fn empty_non_terminal_suppresses_the_wildcard() {
        let db = parse(DATA).unwrap();
        let answer = db.lookup(&name("branch.example.com"), A);
        assert_eq!(answer.rcode, 0);
        assert!(answer.answers.is_empty());
        assert_eq!(answer.authority.len(), 1);
    }

    #[test]
    fn missing_names_outside_a_wildcard_are_nxdomain() {
        let db = parse("\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= www.example.com:192.0.2.80
")
        .unwrap();
        let answer = db.lookup(&name("missing.example.com"), A);
        assert_eq!(answer.rcode, 3);
    }

    #[test]
    fn entries_describe_the_zone_in_sorted_order() {
        let db = parse("\
. example.com:ns1.example.com:hostmaster.example.com:7:3600:600:86400:60
& example.com:ns1.example.com
= ns1.example.com:192.0.2.53
@ example.com:mail.example.com:10
' example.com:\"v=spf1 -all\"
")
        .unwrap();
        let zone = &db.zones()[0];
        assert_eq!(zone.serial(), 7);
        assert_eq!(zone.record_count(), 5);
        let entries = zone.entries();
        assert_eq!(
            entries,
            vec![
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "MX",
                    ttl: 300,
                    value: "10 mail.example.com".into(),
                },
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "NS",
                    ttl: 300,
                    value: "ns1.example.com".into(),
                },
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "SOA",
                    ttl: 300,
                    value: "ns1.example.com hostmaster.example.com 7 3600 600 86400 60".into(),
                },
                ZoneEntry {
                    name: "example.com".into(),
                    rtype: "TXT",
                    ttl: 300,
                    value: "v=spf1 -all".into(),
                },
                ZoneEntry {
                    name: "ns1.example.com".into(),
                    rtype: "A",
                    ttl: 300,
                    value: "192.0.2.53".into(),
                },
            ]
        );
    }
}
