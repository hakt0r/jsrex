use crate::record::{AXFR, IXFR};
use crate::wire::{Encoder, Query};
use crate::zone::Answer;

pub const NOERROR: u8 = 0;
pub const FORMERR: u8 = 1;
pub const SERVFAIL: u8 = 2;
pub const NXDOMAIN: u8 = 3;
pub const NOTIMP: u8 = 4;
pub const REFUSED: u8 = 5;

const FLAG_QR: u16 = 0x8000;
const FLAG_AA: u16 = 0x0400;
const FLAG_TC: u16 = 0x0200;
const FLAG_RD: u16 = 0x0100;
const MAX_UDP: u16 = 1232;

pub fn response(query: &Query, answer: &Answer<'_>, max: usize) -> Vec<u8> {
    let mut answer = clone_answer(answer);
    let mut ext_rcode = 0;
    if query.edns.is_some_and(|edns| edns.version != 0) {
        answer = Answer::default();
        ext_rcode = 1;
    } else if query.qclass != 1 {
        answer.rcode = REFUSED;
        answer.aa = false;
        answer.answers.clear();
        answer.authority.clear();
        answer.additional.clear();
    } else if query.qtype == AXFR || query.qtype == IXFR {
        answer.rcode = NOTIMP;
        answer.aa = false;
        answer.answers.clear();
        answer.authority.clear();
        answer.additional.clear();
    }

    let udp_size = query
        .edns
        .map(|edns| edns.udp_size.clamp(512, MAX_UDP))
        .unwrap_or(512);
    let mut include_opt = query.edns.is_some();
    let mut truncated = false;
    loop {
        let mut enc = Encoder::new(512);
        enc.u16(query.id);
        let flags = FLAG_QR
            | if answer.aa { FLAG_AA } else { 0 }
            | if truncated { FLAG_TC } else { 0 }
            | (query.flags & FLAG_RD)
            | (answer.rcode & 0x0f) as u16;
        enc.u16(flags);
        enc.u16(1);
        enc.u16(0);
        enc.u16(0);
        enc.u16(0);
        enc.name(&query.raw_qname);
        enc.u16(query.qtype);
        enc.u16(query.qclass);
        write_answers(&mut enc, &answer);
        for rr in &answer.authority {
            enc.rr(rr);
        }
        for rr in &answer.additional {
            enc.rr(rr);
        }
        if include_opt {
            enc.opt(udp_size, ext_rcode, false);
        }
        enc.patch_u16(6, answer.answers.len() as u16);
        enc.patch_u16(8, answer.authority.len() as u16);
        enc.patch_u16(10, answer.additional.len() as u16 + u16::from(include_opt));
        if enc.len() <= max {
            return enc.into_bytes();
        }
        if !answer.additional.is_empty() {
            answer.additional.clear();
            truncated = true;
            continue;
        }
        if !answer.authority.is_empty() {
            answer.authority.clear();
            truncated = true;
            continue;
        }
        if !answer.answers.is_empty() {
            answer.answers.clear();
            truncated = true;
            continue;
        }
        if include_opt {
            include_opt = false;
            continue;
        }
        return enc.into_bytes();
    }
}

pub fn error_response(id: Option<u16>, flags: u16, rcode: u8) -> Vec<u8> {
    let mut enc = Encoder::new(12);
    enc.u16(id.unwrap_or(0));
    enc.u16(FLAG_QR | (flags & 0x7800) | (rcode & 0x0f) as u16);
    enc.u16(0);
    enc.u16(0);
    enc.u16(0);
    enc.u16(0);
    enc.into_bytes()
}

fn clone_answer<'a>(answer: &Answer<'a>) -> Answer<'a> {
    Answer {
        rcode: answer.rcode,
        aa: answer.aa,
        answers: answer.answers.clone(),
        authority: answer.authority.clone(),
        additional: answer.additional.clone(),
        owner: answer.owner.clone(),
    }
}

fn write_answers(enc: &mut Encoder, answer: &Answer<'_>) {
    let first = answer.answers.first().map(|rr| &rr.name);
    for rr in &answer.answers {
        match &answer.owner {
            Some(owner) if Some(&rr.name) == first => enc.rr_named(rr, owner),
            _ => enc.rr(rr),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::name::Name;
    use crate::record::A;
    use crate::zone;

    const DATA: &str = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= ns1.example.com:192.0.2.53
= *.example.com:192.0.2.9
= www.example.com:192.0.2.80
C *.alias.example.com:www.example.com
";

    fn query(name: &str, qtype: u16) -> Query {
        let qname = Name::from_text(name).unwrap();
        Query {
            id: 0x1234,
            flags: 0x0100,
            qname: qname.clone(),
            raw_qname: qname,
            qtype,
            qclass: 1,
            edns: None,
        }
    }

    fn answer_owners(bytes: &[u8], qname: &Name) -> Vec<Name> {
        let mut at = 12 + qname.as_wire().len() + 4;
        let count = u16::from_be_bytes([bytes[6], bytes[7]]) as usize;
        let mut owners = Vec::new();
        for _ in 0..count {
            let (owner, used) = Name::from_wire(bytes, at).unwrap();
            let length_at = at + used + 8;
            let length = u16::from_be_bytes([bytes[length_at], bytes[length_at + 1]]) as usize;
            at = length_at + 2 + length;
            owners.push(owner);
        }
        owners
    }

    #[test]
    fn wildcard_answers_carry_the_queried_name_on_the_wire() {
        let db = zone::parse(DATA).unwrap();
        let qname = Name::from_text("x.example.com").unwrap();
        let answer = db.lookup(&qname, A);
        let bytes = response(&query("x.example.com", A), &answer, 4096);
        assert_eq!(answer_owners(&bytes, &qname), vec![qname]);
    }

    #[test]
    fn wildcard_cname_chain_keeps_the_target_owner() {
        let db = zone::parse(DATA).unwrap();
        let qname = Name::from_text("x.alias.example.com").unwrap();
        let answer = db.lookup(&qname, A);
        let bytes = response(&query("x.alias.example.com", A), &answer, 4096);
        assert_eq!(
            answer_owners(&bytes, &qname),
            vec![qname, Name::from_text("www.example.com").unwrap()]
        );
    }
}
