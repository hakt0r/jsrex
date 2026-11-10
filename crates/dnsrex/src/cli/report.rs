use crate::control::frame::{Status, Zone};
use crate::zone::Zone as DbZone;

pub const OK: i32 = 0;
pub const CONTROL: i32 = 2;
pub const INVALID: i32 = 3;
pub const CONFLICT: i32 = 4;

pub fn status(json: bool, status: &Status) -> i32 {
    if json {
        println!(
            "{{\"ok\":true,\"seq\":{},\"cv\":{},\"serving_seq\":{}}}",
            status.seq, status.cv, status.serving_seq
        );
    } else {
        println!(
            "seq={}\ncv={}\nserving_seq={}",
            status.seq, status.cv, status.serving_seq
        );
    }
    OK
}

pub fn zone(json: bool, zone: &Zone) -> i32 {
    if json {
        println!(
            "{{\"ok\":true,\"seq\":{},\"cv\":{},\"text\":{}}}",
            zone.seq,
            zone.cv,
            quote(&zone.text)
        );
    } else {
        print!("{}", zone.text);
    }
    OK
}

pub fn publish_ok(json: bool, seq: u64, cv: u64, epoch: u64) -> i32 {
    if json {
        println!("{{\"ok\":true,\"seq\":{seq},\"cv\":{cv},\"epoch\":{epoch}}}");
    } else {
        println!("published seq={seq} cv={cv} epoch={epoch}");
    }
    OK
}

pub fn export_ok(json: bool, seq: u64, cv: u64, snapshot: bool, bytes: usize) -> i32 {
    let flag = if snapshot { "true" } else { "false" };
    if json {
        println!("{{\"ok\":true,\"seq\":{seq},\"cv\":{cv},\"snapshot\":{flag},\"bytes\":{bytes}}}");
    } else {
        println!("exported seq={seq} cv={cv} snapshot={flag} bytes={bytes}");
    }
    OK
}

pub fn publish_conflict(json: bool, current_seq: u64) -> i32 {
    if json {
        println!(
            "{{\"ok\":false,\"code\":\"conflict\",\"message\":{},\"current_seq\":{}}}",
            quote(&format!("current seq {current_seq}")),
            current_seq
        );
    } else {
        eprintln!("dnsrex: conflict current seq {current_seq}");
    }
    CONFLICT
}

pub fn publish_invalid(json: bool, line: usize, message: &str) -> i32 {
    if json {
        println!(
            "{{\"ok\":false,\"code\":\"invalid\",\"line\":{},\"message\":{}}}",
            line,
            quote(message)
        );
    } else {
        eprintln!("dnsrex: line {line}: {message}");
    }
    INVALID
}

pub fn control_error(json: bool, message: &str) -> i32 {
    if json {
        println!(
            "{{\"ok\":false,\"code\":\"control\",\"message\":{}}}",
            quote(message)
        );
    } else {
        eprintln!("dnsrex: {message}");
    }
    CONTROL
}

pub fn check_ok(json: bool, zones: &[DbZone]) -> i32 {
    if json {
        let items: Vec<String> = zones.iter().map(zone_json).collect();
        println!("{{\"ok\":true,\"zones\":[{}]}}", items.join(","));
    } else {
        for zone in zones {
            println!("{} records={}", zone.apex.to_text(), zone.record_count());
        }
    }
    OK
}

fn zone_json(zone: &DbZone) -> String {
    let entries: Vec<String> = zone
        .entries()
        .iter()
        .map(|entry| {
            format!(
                "{{\"name\":{},\"type\":{},\"ttl\":{},\"value\":{}}}",
                quote(&entry.name),
                quote(entry.rtype),
                entry.ttl,
                quote(&entry.value)
            )
        })
        .collect();
    format!(
        "{{\"apex\":{},\"serial\":{},\"records\":{},\"entries\":[{}]}}",
        quote(&zone.apex.to_text()),
        zone.serial(),
        zone.record_count(),
        entries.join(",")
    )
}

pub fn check_invalid(json: bool, line: usize, message: &str) -> i32 {
    if json {
        println!(
            "{{\"ok\":false,\"line\":{},\"message\":{}}}",
            line,
            quote(message)
        );
    } else {
        eprintln!("dnsrex: line {line}: {message}");
    }
    INVALID
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            control if control < ' ' => out.push_str(&format!("\\u{:04x}", control as u32)),
            plain => out.push(plain),
        }
    }
    out.push('"');
    out
}
