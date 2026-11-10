use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|value| (*value).to_string()).collect()
}

fn run(list: &[&str]) -> Result<Parsed, ParseError> {
    parse(&args(list))
}

#[test]
fn routes_the_longest_command_path() {
    let argv = args(&["deploy", "keygen", "--out", "keys"]);
    let routed = route(&argv).expect("routes");
    assert_eq!(routed.command.path, ["deploy", "keygen"]);
    assert_eq!(routed.rest, ["--out", "keys"]);

    let argv = args(&["cloud", "dns", "add", "z", "o", "A", "v"]);
    let routed = route(&argv).expect("routes");
    assert_eq!(routed.command.path, ["cloud", "dns", "add"]);

    let argv = args(&["node", "rm", "node1"]);
    let routed = route(&argv).expect("routes canonical path");
    assert_eq!(routed.command.path, ["node", "rm"]);
    assert!(route(&args(&["node", "remove", "node1"])).is_err());
}

#[test]
fn routes_root_aliases() {
    assert_eq!(
        route(&args(&["eval", "1+1"])).expect("routes").command.path,
        ["eval"]
    );
    assert!(route(&args(&["-e", "1+1"])).is_err());
    assert!(route(&args(&["--eval", "1+1"])).is_err());
    assert_eq!(
        route(&args(&["--help"])).expect("routes").command.path,
        ["help"]
    );
    assert_eq!(
        route(&args(&["rm", "preact"]))
            .expect("routes")
            .command
            .path,
        ["rm"]
    );
    assert!(route(&args(&["remove", "preact"])).is_err());
}

#[test]
fn parses_values_equals_and_defaults() {
    let parsed = run(&["deploy", "token", "--key", "k", "--scope=site.example"]).expect("parses");
    assert_eq!(parsed.value("key"), Some("k"));
    assert_eq!(parsed.value("scope"), Some("site.example"));
    assert_eq!(parsed.value("ttl"), Some("900"));
    assert!(!parsed.present("ttl"));
}

#[test]
fn parses_short_flags_and_negative_positionals() {
    let parsed = run(&["secrets", "list", "-d"]).expect("parses");
    assert!(parsed.boolean("decrypt"));
    let parsed = run(&["deploy", "-1"]).expect("parses");
    assert_eq!(parsed.positional(0), Some("-1"));
}

#[test]
fn validates_enums_and_numbers() {
    assert!(run(&["token", "mint", "node1", "--preset", "nope"]).is_err());
    assert!(run(&["cloud", "status", "--revision", "x"]).is_err());
    assert!(run(&["deploy", "token", "--key", "k", "--scope", "*", "--ttl", "0"]).is_err());
}

#[test]
fn enforces_required_flags_and_positionals() {
    assert!(run(&["node", "add", "node1"]).is_err());
    assert!(run(&["cloud", "put", "app/auth"]).is_err());
    assert!(run(&["deploy", "token", "--key", "k"]).is_err());
    assert!(run(&["run"]).is_err());
    assert!(run(&["deploy", "site", "extra"]).is_err());
}

#[test]
fn enforces_conflicts_and_repetition() {
    assert!(run(&["cloud", "apply", "--all", "--dns"]).is_err());
    assert!(run(&["node", "add", "node1", "--url", "u", "--alias", "a", "--alias", "b"]).is_ok());
    assert!(run(&["deploy", "site", "--host", "h", "--host", "i"]).is_err());
}

#[test]
fn stops_flags_at_the_separator() {
    let parsed = run(&["run", "--", "--not-a-flag"]).expect("parses");
    assert_eq!(parsed.positional(0), Some("--not-a-flag"));
    assert!(!parsed.present("not-a-flag"));
}

#[test]
fn parses_the_test_command() {
    let parsed = run(&["test", "js/test", "--bail", "--filter", "user"]).expect("parses");
    assert_eq!(parsed.positional(0), Some("js/test"));
    assert!(parsed.boolean("bail"));
    assert_eq!(parsed.value("filter"), Some("user"));
    assert_eq!(
        run(&["test", "-j", "3"])
            .expect("parses jobs")
            .value("jobs"),
        Some("3")
    );
    assert!(
        run(&["test", "--serial", "--jobs", "2"]).is_err(),
        "serial conflicts with jobs"
    );
}

#[test]
fn suggests_unknown_commands_and_flags() {
    let error = parse(&args(&["cloud", "appy"])).err().expect("unknown");
    assert!(error.to_string().contains("cloud apply"), "{error}");

    let error = parse(&args(&["cloud", "show", "--jsn"]))
        .err()
        .expect("unknown flag");
    assert!(error.to_string().contains("--json"), "{error}");
}
