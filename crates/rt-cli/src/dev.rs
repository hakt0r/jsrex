//! Argument parsing and the JS bootstrap for `jsrex dev`.
//!
//! The capability work lives in `js/rt/service/caps.js` so `rt:service` and the
//! CLI share one implementation.

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

pub struct DevArgs {
    pub verb: String,
    pub bin: Option<String>,
    pub capability: Option<String>,
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<DevArgs, String> {
    let mut argv = vec!["dev".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<DevArgs, String> {
    Ok(DevArgs {
        verb: parsed.command.path[1].to_string(),
        bin: parsed.value("bin").map(str::to_string),
        capability: parsed.value("capability").map(str::to_string),
    })
}

pub fn module(root: &Path, args: &DevArgs) -> Result<String, String> {
    crate::client::module(root, &["cli", "dev.js"], "__jsrexDev", &json_object(args))
}

fn json_object(args: &DevArgs) -> String {
    let mut fields = vec![("verb", Some(crate::json::string(&args.verb)))];
    fields.push(("bin", args.bin.as_deref().map(crate::json::string)));
    fields.push((
        "capability",
        args.capability.as_deref().map(crate::json::string),
    ));
    crate::json::object(&fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_bless_with_bin_and_capability() {
        let parsed = parse(&args(&[
            "bless",
            "--bin",
            "/opt/jsrex",
            "--capability",
            "cap_net_admin",
        ]));
        assert!(matches!(
            parsed,
            Ok(a) if a.verb == "bless"
                && a.bin.as_deref() == Some("/opt/jsrex")
                && a.capability.as_deref() == Some("cap_net_admin")
        ));
    }

    #[test]
    fn parses_caps_and_unbless() {
        assert!(matches!(parse(&args(&["caps"])), Ok(a) if a.verb == "caps"));
        assert!(matches!(
            parse(&args(&["unbless", "--bin", "/x"])),
            Ok(a) if a.verb == "unbless" && a.bin.as_deref() == Some("/x")
        ));
    }
}
