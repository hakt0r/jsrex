use std::collections::BTreeMap;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use crate::name::{reverse_v4, Name};
use crate::record::{Rdata, Rr, CNAME, NS, PTR};
use super::db::{Db, Zone};

const DEFAULT_TTL: u32 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

struct Pending {
    line: usize,
    owner: Name,
    ttl: u32,
    data: Rdata,
    soft: bool,
}

pub fn parse(text: &str) -> Result<Db, ParseError> {
    let mut ttl = DEFAULT_TTL;
    let mut pending = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(value) = trimmed.strip_prefix("$TTL") {
            ttl = value
                .trim()
                .parse()
                .map_err(|_| error(line, "invalid $TTL value"))?;
            continue;
        }
        parse_line(line, trimmed, ttl, &mut pending)?;
    }
    build(pending)
}

fn parse_line(line: usize, text: &str, ttl: u32, out: &mut Vec<Pending>) -> Result<(), ParseError> {
    let kind = text.as_bytes()[0];
    let rest = text[1..].trim();
    match kind {
        b'.' => out.push(parse_soa(line, rest, ttl)?),
        b'&' => out.push(parse_name_record(line, rest, ttl, NS)?),
        b'=' => out.push(parse_a(line, rest, ttl)?),
        b'3' | b'6' => out.push(parse_aaaa(line, rest, ttl)?),
        b'+' => {
            let a = parse_a(line, rest, ttl)?;
            let target = a.owner.clone();
            let record_ttl = a.ttl;
            let ip = match &a.data {
                Rdata::A(ip) => *ip,
                _ => return Err(error(line, "internal A parse failure")),
            };
            let ptr_owner = reverse_v4(ip).map_err(|e| error(line, e.to_string()))?;
            out.push(a);
            out.push(Pending {
                line,
                owner: ptr_owner,
                ttl: record_ttl,
                data: Rdata::Ptr(target),
                soft: true,
            });
        }
        b'C' => out.push(parse_name_record(line, rest, ttl, CNAME)?),
        b'@' => out.push(parse_mx(line, rest, ttl)?),
        b'\'' => out.push(parse_txt(line, rest, ttl)?),
        b'^' => out.push(parse_name_record(line, rest, ttl, PTR)?),
        b'S' => out.push(parse_srv(line, rest, ttl)?),
        _ => return Err(error(line, "unknown record type")),
    }
    Ok(())
}

fn parse_soa(line: usize, text: &str, ttl: u32) -> Result<Pending, ParseError> {
    let parts = exact_parts(line, text, 8, "SOA")?;
    let owner = name(line, parts[0])?;
    let mname = name(line, parts[1])?;
    let rname = name(line, parts[2])?;
    let serial: u32 = number(line, parts[3], "serial")?;
    let refresh: u32 = number(line, parts[4], "refresh")?;
    let retry: u32 = number(line, parts[5], "retry")?;
    let expire: u32 = number(line, parts[6], "expire")?;
    let minimum: u32 = number(line, parts[7], "minimum")?;
    Ok(Pending {
        line,
        owner,
        ttl,
        data: Rdata::Soa {
            mname,
            rname,
            serial,
            refresh,
            retry,
            expire,
            minimum,
        },
        soft: false,
    })
}

fn parse_name_record(line: usize, text: &str, ttl: u32, rtype: u16) -> Result<Pending, ParseError> {
    let (parts, ttl) = parts(line, text, 2, ttl, "name record")?;
    let owner = name(line, parts[0])?;
    let target = name(line, parts[1])?;
    let data = match rtype {
        NS => Rdata::Ns(target),
        CNAME => Rdata::Cname(target),
        PTR => Rdata::Ptr(target),
        _ => return Err(error(line, "unsupported name record")),
    };
    Ok(Pending {
        line,
        owner,
        ttl,
        data,
        soft: false,
    })
}

fn parse_a(line: usize, text: &str, ttl: u32) -> Result<Pending, ParseError> {
    let (parts, ttl) = parts(line, text, 2, ttl, "A")?;
    let owner = name(line, parts[0])?;
    let ip = parts[1]
        .trim()
        .parse::<Ipv4Addr>()
        .map_err(|_| error(line, "invalid IPv4 address"))?;
    Ok(Pending {
        line,
        owner,
        ttl,
        data: Rdata::A(ip),
        soft: false,
    })
}

fn parse_aaaa(line: usize, text: &str, ttl: u32) -> Result<Pending, ParseError> {
    let (owner, address) = text
        .split_once(':')
        .ok_or_else(|| error(line, "AAAA needs owner:ip6"))?;
    let owner = name(line, owner)?;
    let (ip, ttl) = ipv6(line, address.trim(), ttl)?;
    Ok(Pending {
        line,
        owner,
        ttl,
        data: Rdata::Aaaa(ip),
        soft: false,
    })
}

fn ipv6(line: usize, text: &str, ttl: u32) -> Result<(Ipv6Addr, u32), ParseError> {
    if let Ok(ip) = text.parse::<Ipv6Addr>() {
        return Ok((ip, ttl));
    }
    let Some((value, extra)) = text.rsplit_once(':') else {
        return Ok((ipv6_value(line, text)?, ttl));
    };
    let ttl = number(line, extra, "TTL")?;
    Ok((ipv6_value(line, value)?, ttl))
}

fn ipv6_value(line: usize, text: &str) -> Result<Ipv6Addr, ParseError> {
    if text.contains(':') {
        return text
            .parse::<Ipv6Addr>()
            .map_err(|_| error(line, "invalid IPv6 address"));
    }
    hex_ipv6(text.trim()).ok_or_else(|| error(line, "invalid IPv6 address"))
}

fn hex_ipv6(text: &str) -> Option<Ipv6Addr> {
    if text.len() != 32 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut octets = [0u8; 16];
    for (index, pair) in text.as_bytes().chunks(2).enumerate() {
        let pair = std::str::from_utf8(pair).ok()?;
        octets[index] = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(Ipv6Addr::from(octets))
}

fn parse_mx(line: usize, text: &str, ttl: u32) -> Result<Pending, ParseError> {
    let (parts, ttl) = parts(line, text, 3, ttl, "MX")?;
    let owner = name(line, parts[0])?;
    let exchange = name(line, parts[1])?;
    let preference: u16 = number(line, parts[2], "MX preference")?;
    Ok(Pending {
        line,
        owner,
        ttl,
        data: Rdata::Mx {
            preference,
            exchange,
        },
        soft: false,
    })
}

fn parse_srv(line: usize, text: &str, ttl: u32) -> Result<Pending, ParseError> {
    let (parts, ttl) = parts(line, text, 5, ttl, "SRV")?;
    let owner = name(line, parts[0])?;
    let target = name(line, parts[1])?;
    let port: u16 = number(line, parts[2], "SRV port")?;
    let priority: u16 = number(line, parts[3], "SRV priority")?;
    let weight: u16 = number(line, parts[4], "SRV weight")?;
    Ok(Pending {
        line,
        owner,
        ttl,
        data: Rdata::Srv {
            priority,
            weight,
            port,
            target,
        },
        soft: false,
    })
}

fn parse_txt(line: usize, text: &str, ttl: u32) -> Result<Pending, ParseError> {
    let (parts, ttl) = parts(line, text, 2, ttl, "TXT")?;
    let value = unquote(parts[1]);
    let value = unescape(line, value)?;
    let chunks = value.len().saturating_add(254) / 255;
    if value.len().saturating_add(chunks) > u16::MAX as usize {
        return Err(error(line, "TXT record exceeds 65535 bytes"));
    }
    Ok(Pending {
        line,
        owner: name(line, parts[0])?,
        ttl,
        data: Rdata::Txt(value),
        soft: false,
    })
}

fn unquote(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(text)
}

fn unescape(line: usize, text: &str) -> Result<Vec<u8>, ParseError> {
    let raw = text.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        if raw[at] != b'\\' {
            out.push(raw[at]);
            at += 1;
            continue;
        }
        match raw.get(at + 1) {
            Some(b'\\') => {
                out.push(b'\\');
                at += 2;
            }
            Some(digit) if is_octal(*digit) => {
                let digits = raw
                    .get(at + 1..at + 4)
                    .filter(|digits| digits.iter().all(|byte| is_octal(*byte)))
                    .ok_or_else(|| error(line, "invalid octal escape"))?;
                let value = digits
                    .iter()
                    .fold(0u32, |value, byte| value * 8 + u32::from(*byte - b'0'));
                let byte = u8::try_from(value).map_err(|_| error(line, "octal escape out of range"))?;
                out.push(byte);
                at += 4;
            }
            _ => {
                out.push(b'\\');
                at += 1;
            }
        }
    }
    Ok(out)
}

fn is_octal(byte: u8) -> bool {
    (b'0'..=b'7').contains(&byte)
}

fn build(pending: Vec<Pending>) -> Result<Db, ParseError> {
    let mut apexes: Vec<Name> = pending
        .iter()
        .filter(|record| matches!(record.data, Rdata::Soa { .. }))
        .map(|record| record.owner.clone())
        .collect();
    apexes.sort_by_key(|name| std::cmp::Reverse(name.as_wire().len()));
    apexes.dedup();
    if apexes.is_empty() {
        return Err(ParseError {
            line: 1,
            message: "no SOA record".into(),
        });
    }

    let mut zones: BTreeMap<Name, Zone> = apexes
        .iter()
        .cloned()
        .map(|apex| (apex.clone(), Zone::new(apex.clone())))
        .collect();

    for record in pending {
        let Some(apex) = apexes
            .iter()
            .find(|apex| record.owner.is_subdomain_of(apex))
        else {
            if record.soft {
                continue;
            }
            return Err(error(record.line, "record is outside every SOA apex"));
        };
        let zone = zones
            .get_mut(apex)
            .ok_or_else(|| error(record.line, "zone disappeared during build"))?;
        zone.insert(
            record.line,
            Rr::new(record.owner, record.ttl, record.data),
        )?;
    }

    for zone in zones.values_mut() {
        zone.finish()?;
    }
    Ok(Db::new(zones.into_values().collect()))
}

fn parts<'a>(
    line: usize,
    text: &'a str,
    count: usize,
    ttl: u32,
    what: &str,
) -> Result<(Vec<&'a str>, u32), ParseError> {
    let fields: Vec<&str> = text.split(':').collect();
    match fields.len() {
        length if length == count => Ok((fields, ttl)),
        length if length == count + 1 => {
            let ttl = number(line, fields[count], "TTL")?;
            Ok((fields, ttl))
        }
        _ => Err(error(line, format!("{what} needs {count} fields"))),
    }
}

fn exact_parts<'a>(
    line: usize,
    text: &'a str,
    count: usize,
    what: &str,
) -> Result<Vec<&'a str>, ParseError> {
    let fields: Vec<&str> = text.split(':').collect();
    if fields.len() != count {
        return Err(error(line, format!("{what} needs {count} fields")));
    }
    Ok(fields)
}

fn name(line: usize, text: &str) -> Result<Name, ParseError> {
    Name::from_text(text.trim()).map_err(|e| error(line, e.to_string()))
}

fn number<T>(line: usize, text: &str, what: &str) -> Result<T, ParseError>
where
    T: std::str::FromStr,
{
    text.trim()
        .parse()
        .map_err(|_| error(line, format!("invalid {what}")))
}

fn error(line: usize, message: impl Into<String>) -> ParseError {
    ParseError {
        line,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{A, AAAA, CNAME, MX, NS, PTR, SRV, TXT};

    const DATA: &str = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
& example.com:ns2.example.com
= ns1.example.com:192.0.2.53
6 ns1.example.com:2001:db8::53
= www.example.com:192.0.2.80
6 www.example.com:2001:db8::80
C alias.example.com:www.example.com
@ example.com:mail.example.com:10
' example.com:\"v=spf1 -all\"
S _https._tcp.example.com:www.example.com:443:0:5
";

    #[test]
    fn parses_a_zone() {
        let db = parse(DATA).unwrap();
        assert_eq!(db.zones().len(), 1);
        let zone = &db.zones()[0];
        assert_eq!(zone.apex.to_text(), "example.com");
        assert_eq!(zone.negative_ttl, 60);
    }

    #[test]
    fn rejects_cname_coexistence() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
= www.example.com:192.0.2.80
C www.example.com:other.example.com
";
        assert!(parse(data).is_err());
    }

    #[test]
    fn rejects_missing_apex_ns() {
        let data = ". example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60\n";
        assert!(parse(data).is_err());
    }

    #[test]
    fn rejects_cname_loops() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
\
& example.com:ns1.example.com
\
C a.example.com:b.example.com
\
C b.example.com:a.example.com
";
        assert!(parse(data).is_err());
    }

    #[test]
    fn auto_ptr_lands_in_a_reverse_zone() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
\
& example.com:ns1.example.com
\
+ www.example.com:192.0.2.80
\
. 2.0.192.in-addr.arpa:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
\
& 2.0.192.in-addr.arpa:ns1.example.com
";
        let db = parse(data).unwrap();
        let answer = db.lookup(
            &Name::from_text("80.2.0.192.in-addr.arpa").unwrap(),
            crate::record::PTR,
        );
        assert_eq!(answer.answers.len(), 1);
    }

    fn find<'a>(db: &'a Db, owner: &str, rtype: u16) -> &'a Rr {
        let name = Name::from_text(owner).unwrap();
        db.zones()[0]
            .nodes
            .get(&name)
            .unwrap()
            .iter()
            .find(|rr| rr.rtype() == rtype)
            .unwrap()
    }

    #[test]
    fn trailing_ttl_applies_to_each_kind() {
        let data = "\
$TTL 300
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com:43200
= ns1.example.com:192.0.2.53:43200
6 ns1.example.com:20010db8000000000000000000000001:43200
+ web.example.com:192.0.2.81:600
+ web.example.com:192.0.2.82:610
C alias.example.com:web.example.com:700
@ example.com:mail.example.com:10:800
' example.com:\"v=spf1 -all\":900
^ ptr.example.com:web.example.com:1000
S _https._tcp.example.com:web.example.com:443:0:5:1100
3 legacy.example.com:20010db8000000000000000000000001:1200
";
        let db = parse(data).unwrap();
        assert_eq!(find(&db, "example.com", NS).ttl, 43200);
        assert_eq!(find(&db, "ns1.example.com", A).ttl, 43200);
        assert_eq!(find(&db, "ns1.example.com", AAAA).ttl, 43200);
        assert_eq!(find(&db, "alias.example.com", CNAME).ttl, 700);
        assert_eq!(find(&db, "example.com", MX).ttl, 800);
        assert_eq!(find(&db, "example.com", TXT).ttl, 900);
        assert_eq!(find(&db, "ptr.example.com", PTR).ttl, 1000);
        assert_eq!(find(&db, "_https._tcp.example.com", SRV).ttl, 1100);
        assert_eq!(find(&db, "legacy.example.com", AAAA).ttl, 1200);
        let web = Name::from_text("web.example.com").unwrap();
        let ttls: Vec<u32> = db.zones()[0]
            .nodes
            .get(&web)
            .unwrap()
            .iter()
            .map(|rr| rr.ttl)
            .collect();
        assert_eq!(ttls, vec![600, 610]);
    }

    #[test]
    fn soa_rejects_a_trailing_ttl() {
        let data = ". example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60:120\n";
        assert!(parse(data).is_err());
    }

    #[test]
    fn legacy_hex_aaaa_parses_for_6_and_3() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
6 six.example.com:20010db8000000000000000000000001
3 three.example.com:20010db8000000000000000000000001
";
        let db = parse(data).unwrap();
        let expected: Ipv6Addr = "2001:db8::1".parse().unwrap();
        assert_eq!(find(&db, "six.example.com", AAAA).data, Rdata::Aaaa(expected));
        assert_eq!(find(&db, "three.example.com", AAAA).data, Rdata::Aaaa(expected));
    }

    #[test]
    fn octal_txt_escapes_are_decoded() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
' example.com:\"v=DMARC1;\\040p=quarantine;mailto\\072spam@example.com\"
' back.example.com:\"back\\\\slash\"
";
        let db = parse(data).unwrap();
        assert_eq!(
            find(&db, "example.com", TXT).data,
            Rdata::Txt(b"v=DMARC1; p=quarantine;mailto:spam@example.com".to_vec())
        );
        assert_eq!(
            find(&db, "back.example.com", TXT).data,
            Rdata::Txt(b"back\\slash".to_vec())
        );
    }

    #[test]
    fn auto_ptr_is_soft_outside_a_reverse_zone() {
        let data = "\
. example.com:ns1.example.com:hostmaster.example.com:1:3600:600:86400:60
& example.com:ns1.example.com
+ www.example.com:192.0.2.80
";
        let db = parse(data).unwrap();
        let answer = db.lookup(&Name::from_text("www.example.com").unwrap(), A);
        assert_eq!(answer.answers.len(), 1);
    }
}
