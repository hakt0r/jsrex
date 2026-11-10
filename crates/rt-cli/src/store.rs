//! Argument parsing and the JS bootstrap for `jsrex store`.

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

pub struct StoreArgs {
    pub verb: String,
    pub operands: Vec<String>,
    pub url: Option<String>,
    pub cookie: Option<String>,
    pub cookie_file: Option<String>,
    pub token: Option<String>,
    pub token_file: Option<String>,
    pub content_type: Option<String>,
    pub out: Option<String>,
    pub prefix: Option<String>,
    pub delimiter: Option<String>,
    pub max_keys: Option<u64>,
    pub json: bool,
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<StoreArgs, String> {
    let mut argv = vec!["store".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<StoreArgs, String> {
    Ok(StoreArgs {
        verb: parsed.command.path[1].to_string(),
        operands: parsed.positionals.clone(),
        url: parsed.value("url").map(str::to_string),
        cookie: parsed.value("cookie").map(str::to_string),
        cookie_file: parsed.value("cookie-file").map(str::to_string),
        token: parsed.value("token").map(str::to_string),
        token_file: parsed.value("token-file").map(str::to_string),
        content_type: parsed.value("type").map(str::to_string),
        out: parsed.value("out").map(str::to_string),
        prefix: parsed.value("prefix").map(str::to_string),
        delimiter: parsed.value("delimiter").map(str::to_string),
        max_keys: parse_count(parsed.value("max-keys"))?,
        json: parsed.boolean("json"),
    })
}

pub fn module(root: &Path, args: &StoreArgs) -> Result<String, String> {
    crate::client::module(
        root,
        &["cli", "store.js"],
        "__jsrexStore",
        &json_object(args),
    )
}

fn parse_count(value: Option<&str>) -> Result<Option<u64>, String> {
    match value {
        Some(value) => value
            .parse()
            .map(Some)
            .map_err(|_| format!("`--max-keys` needs a number, got `{value}`")),
        None => Ok(None),
    }
}

fn json_object(args: &StoreArgs) -> String {
    let mut fields = vec![("verb", Some(crate::json::string(&args.verb)))];
    fields.push(("url", args.url.as_deref().map(crate::json::string)));
    fields.push(("cookie", args.cookie.as_deref().map(crate::json::string)));
    fields.push((
        "cookieFile",
        args.cookie_file.as_deref().map(crate::json::string),
    ));
    fields.push(("token", args.token.as_deref().map(crate::json::string)));
    fields.push((
        "tokenFile",
        args.token_file.as_deref().map(crate::json::string),
    ));
    fields.push((
        "type",
        args.content_type.as_deref().map(crate::json::string),
    ));
    fields.push(("out", args.out.as_deref().map(crate::json::string)));
    fields.push(("prefix", args.prefix.as_deref().map(crate::json::string)));
    fields.push((
        "delimiter",
        args.delimiter.as_deref().map(crate::json::string),
    ));
    fields.push(("maxKeys", args.max_keys.map(|value| value.to_string())));
    let operands: Vec<String> = args
        .operands
        .iter()
        .map(|value| crate::json::string(value))
        .collect();
    fields.push(("operands", Some(format!("[{}]", operands.join(", ")))));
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

    fn parsed(list: &[&str]) -> Result<StoreArgs, String> {
        parse(&args(list))
    }

    #[test]
    fn parses_verbs_and_positionals() {
        assert!(matches!(
            parsed(&["put", "logo.png", "media/logo.png", "--type", "image/png"]),
            Ok(a) if a.verb == "put"
                && a.operands == ["logo.png", "media/logo.png"]
                && a.content_type.as_deref() == Some("image/png")
        ));
        assert!(matches!(
            parsed(&["get", "media/logo.png", "-o", "logo.png"]),
            Ok(a) if a.verb == "get" && a.out.as_deref() == Some("logo.png")
        ));
        assert!(matches!(
            parsed(&["ls", "media", "--prefix", "2026/", "--delimiter", "/", "--max-keys", "50", "--json"]),
            Ok(a) if a.verb == "ls"
                && a.operands == ["media"]
                && a.prefix.as_deref() == Some("2026/")
                && a.delimiter.as_deref() == Some("/")
                && a.max_keys == Some(50)
                && a.json
        ));
    }

    #[test]
    fn parses_credentials_and_url() {
        assert!(matches!(
            parsed(&["ls", "--url", "https://store.example", "--cookie", "sid=1", "--token-file", "/t"]),
            Ok(a) if a.url.as_deref() == Some("https://store.example")
                && a.cookie.as_deref() == Some("sid=1")
                && a.token_file.as_deref() == Some("/t")
        ));
        assert!(matches!(
            parsed(&["buckets", "--cookie-file", "/c"]),
            Ok(a) if a.cookie_file.as_deref() == Some("/c")
        ));
    }

    #[test]
    fn rejects_missing_operands_and_bad_numbers() {
        assert!(parsed(&["put", "logo.png"]).is_err());
        assert!(parsed(&["get"]).is_err());
        assert!(parsed(&["tree"]).is_err());
        assert!(parsed(&["ls", "media", "--max-keys", "many"]).is_err());
    }

    #[test]
    fn json_object_carries_the_options() {
        let parsed = parsed(&["stat", "media/logo.png", "--json"]).expect("parse");
        let text = json_object(&parsed);
        assert!(text.contains("\"verb\": \"stat\""));
        assert!(text.contains("\"operands\": [\"media/logo.png\"]"));
        assert!(text.contains("\"json\": true"));
    }
}
