//! Argument parsing and the JS bootstrap for `jsrex secrets`.
//!
//! Syntax comes from the command registry; this module validates the one
//! cross-field rule (`set` takes a value or a file, never both).

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

pub struct SecretsArgs {
    pub verb: String,
    pub key: Option<String>,
    pub value: Option<String>,
    pub file: Option<String>,
    pub provider: Option<String>,
    pub decrypt: bool,
    pub json: bool,
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<SecretsArgs, String> {
    let mut argv = vec!["secrets".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<SecretsArgs, String> {
    let verb = parsed.command.path[1].to_string();
    let key = parsed.positional(0).map(str::to_string);
    let value = parsed.positional(1).map(str::to_string);
    validate_set(&verb, &key, &value, parsed.value("file"))?;
    Ok(SecretsArgs {
        verb,
        key,
        value,
        file: parsed.value("file").map(str::to_string),
        provider: parsed.value("provider").map(str::to_string),
        decrypt: parsed.boolean("decrypt"),
        json: parsed.boolean("json"),
    })
}

pub fn module(root: &Path, args: &SecretsArgs) -> Result<String, String> {
    crate::client::module(
        root,
        &["cli", "secrets.js"],
        "__jsrexSecrets",
        &json_object(args),
    )
}

fn validate_set(
    verb: &str,
    key: &Option<String>,
    value: &Option<String>,
    file: Option<&str>,
) -> Result<(), String> {
    if verb != "set" {
        return Ok(());
    }
    if file.is_some() && value.is_some() {
        return Err("secrets set takes either <value> or --file, not both".to_string());
    }
    if file.is_none() && value.is_none() {
        return Err("secrets set needs <value>, `-` for stdin, or --file <path>".to_string());
    }
    if key.is_none() {
        return Err("secrets set needs <key>".to_string());
    }
    Ok(())
}

fn json_object(args: &SecretsArgs) -> String {
    let mut fields = vec![("verb", Some(crate::json::string(&args.verb)))];
    fields.push(("key", args.key.as_deref().map(crate::json::string)));
    fields.push(("value", args.value.as_deref().map(crate::json::string)));
    fields.push(("file", args.file.as_deref().map(crate::json::string)));
    fields.push((
        "provider",
        args.provider.as_deref().map(crate::json::string),
    ));
    if args.decrypt {
        fields.push(("decrypt", Some("true".to_string())));
    }
    if args.json {
        fields.push(("json", Some("true".to_string())));
    }
    crate::json::object(&fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn parsed(list: &[&str]) -> Result<SecretsArgs, String> {
        parse(&args(list))
    }

    #[test]
    fn parses_info_and_list() {
        assert!(matches!(parsed(&["info", "--json"]), Ok(a) if a.verb == "info" && a.json));
        assert!(
            matches!(parsed(&["list", "-d", "--provider", "file"]), Ok(a) if a.decrypt && a.provider.as_deref() == Some("file"))
        );
    }

    #[test]
    fn parses_get_set_remove_migrate() {
        assert!(
            matches!(parsed(&["get", "github.token"]), Ok(a) if a.key.as_deref() == Some("github.token"))
        );
        assert!(matches!(parsed(&["set", "k", "v"]), Ok(a) if a.value.as_deref() == Some("v")));
        assert!(matches!(parsed(&["set", "k", "-"]), Ok(a) if a.value.as_deref() == Some("-")));
        assert!(
            matches!(parsed(&["set", "k", "--file", "/tmp/k"]), Ok(a) if a.file.as_deref() == Some("/tmp/k") && a.value.is_none())
        );
        assert!(matches!(parsed(&["rm", "k"]), Ok(a) if a.verb == "rm"));
        assert!(matches!(parsed(&["migrate", "file"]), Ok(a) if a.key.as_deref() == Some("file")));
    }

    #[test]
    fn rejects_bad_arity_and_flags() {
        assert!(parsed(&[]).is_err());
        assert!(parsed(&["frobnicate"]).is_err());
        assert!(parsed(&["info", "extra"]).is_err());
        assert!(parsed(&["get"]).is_err());
        assert!(parsed(&["get", "a", "b"]).is_err());
        assert!(parsed(&["set"]).is_err());
        assert!(parsed(&["set", "k"]).is_err());
        assert!(parsed(&["set", "k", "v", "--file", "/tmp/k"]).is_err());
        assert!(parsed(&["list", "--nope"]).is_err());
        assert!(parsed(&["get", "k", "--provider"]).is_err());
    }

    #[test]
    fn json_object_carries_the_options() {
        let parsed = parsed(&["set", "k", "-", "--provider", "desktop", "--json"]).expect("parse");
        let text = json_object(&parsed);
        assert!(text.contains("\"verb\": \"set\""));
        assert!(text.contains("\"key\": \"k\""));
        assert!(text.contains("\"value\": \"-\""));
        assert!(text.contains("\"provider\": \"desktop\""));
        assert!(text.contains("\"json\": true"));
    }
}
