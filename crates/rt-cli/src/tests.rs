use super::*;

#[test]
fn nearest_import_map_walks_up_from_the_entry() {
    let root = std::env::temp_dir().join("jsrex-importmap-cli-test");
    let nested = root.join("tests/nested");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&nested).unwrap();
    let map = root.join(rt_core::IMPORT_MAP_FILE);
    std::fs::write(&map, r#"{"imports":{}}"#).unwrap();

    assert_eq!(nearest_import_map(Some(&nested)), Some(map));
    std::fs::remove_dir_all(&root).unwrap();
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn invocation(list: &[&str]) -> Result<(Option<Inspect>, Command), String> {
    let args = args(list);
    let (inspect, rest) = split_inspect(&args)?;
    Ok((inspect, parse_command(rest)?))
}

fn command(list: &[&str]) -> Result<Command, String> {
    invocation(list).map(|(_, command)| command)
}

#[test]
fn parses_run_and_eval() {
    assert!(
        matches!(command(&["run", "a.js"]), Ok(Command::Run { entry, args }) if entry == "a.js" && args.is_empty())
    );
    assert!(matches!(command(&["eval", "1+1"]), Ok(Command::Eval(c)) if c == "1+1"));
    assert!(command(&["-e", "1+1"]).is_err());
    assert!(command(&["--eval", "1+1"]).is_err());
}

#[test]
fn parses_run_arguments_after_the_entry() {
    assert!(matches!(
        command(&["run", "a.js", "alpha", "beta"]),
        Ok(Command::Run { entry, args: arguments }) if entry == "a.js" && arguments == args(&["alpha", "beta"])
    ));
    assert!(matches!(
        command(&["run", "a.js", "--", "-x"]),
        Ok(Command::Run { args: arguments, .. }) if arguments == args(&["-x"])
    ));
}

#[test]
fn run_owns_the_flags_after_the_entry() {
    assert!(matches!(
        command(&["run", "a.js", "--help"]),
        Ok(Command::Run { args: arguments, .. }) if arguments == args(&["--help"])
    ));
    assert!(matches!(
        command(&["run", "a.js", "-h"]),
        Ok(Command::Run { args: arguments, .. }) if arguments == args(&["-h"])
    ));
    assert!(matches!(
        command(&["run", "--", "a.js", "-h"]),
        Ok(Command::Run { entry, args: arguments }) if entry == "a.js" && arguments == args(&["-h"])
    ));
    assert!(command(&["run"]).is_err());
    assert!(matches!(command(&["run", "--help"]), Ok(Command::Help(_))));
    assert!(matches!(
        command(&["run", "--inspect=:1", "a.js", "--help"]),
        Ok(Command::Run { .. })
    ));
}

#[test]
fn parses_task_and_forwards_its_arguments() {
    assert!(matches!(
        command(&["task"]),
        Ok(Command::Task { name: None, .. })
    ));
    assert!(matches!(
        command(&["task", "--list"]),
        Ok(Command::Task { name: None, .. })
    ));
    assert!(matches!(
        command(&["task", "build"]),
        Ok(Command::Task { name: Some(name), args: arguments }) if name == "build" && arguments.is_empty()
    ));
    assert!(matches!(
        command(&["task", "build.js", "--release"]),
        Ok(Command::Task { name: Some(name), args: arguments }) if name == "build.js" && arguments == args(&["--release"])
    ));
    assert!(matches!(
        command(&["task", "build", "--", "-x"]),
        Ok(Command::Task { args: arguments, .. }) if arguments == args(&["-x"])
    ));
    assert!(matches!(command(&["task", "--help"]), Ok(Command::Help(_))));
}

#[test]
fn no_args_is_the_repl_and_help_is_explicit() {
    assert!(matches!(command(&[]), Ok(Command::Repl)));
    assert!(matches!(command(&["repl"]), Ok(Command::Repl)));
    assert!(matches!(command(&["--help"]), Ok(Command::Help(_))));
    assert!(matches!(command(&["version"]), Ok(Command::Version)));
    assert!(command(&["-V"]).is_err());
    assert!(command(&["--version"]).is_err());
}

#[test]
fn parses_and_rejects_deploy_arguments() {
    assert!(
        matches!(command(&["deploy", "site", "--to", "u", "--token", "t", "--host", "h"]), Ok(Command::Deploy(a)) if a.dir.as_deref() == Some("site"))
    );
    assert!(
        matches!(command(&["deploy", "--list", "--to", "u", "--token", "t"]), Ok(Command::Deploy(a)) if a.mode == deploy::Mode::List && a.dir.is_none())
    );
    assert!(
        matches!(command(&["deploy", "--remove", "h", "--to", "u", "--token", "t"]), Ok(Command::Deploy(a)) if a.mode == deploy::Mode::Remove && a.host.as_deref() == Some("h"))
    );
    assert!(
        matches!(command(&["deploy", "site", "--to", "u", "--token-file", "f", "--host", "h"]), Ok(Command::Deploy(a)) if a.token_file.as_deref() == Some("f"))
    );
    assert!(
        matches!(command(&["deploy", "site", "--to", "u", "--token-env", "V", "--host", "h"]), Ok(Command::Deploy(a)) if a.token_env.as_deref() == Some("V"))
    );
    assert!(command(&["deploy", "site", "--token", "t", "--host", "h"]).is_ok());
    assert!(command(&["deploy", "site", "--to", "u", "--host", "h"]).is_err());
    assert!(
        matches!(command(&["deploy", "site", "--node", "node1", "--host", "h"]), Ok(Command::Deploy(a)) if a.node.as_deref() == Some("node1") && a.to.is_none())
    );
    assert!(
        matches!(command(&["deploy", "--list", "--node", "node1"]), Ok(Command::Deploy(a)) if a.mode == deploy::Mode::List && a.node.as_deref() == Some("node1"))
    );
    assert!(command(&["deploy", "site", "--host", "h"]).is_ok());
    assert!(command(&[
        "deploy", "site", "--to", "u", "--token", "t", "--host", "h", "--nope", "x"
    ])
    .is_err());
}

#[test]
fn parses_token_tooling() {
    assert!(
        matches!(command(&["deploy", "keygen", "--out", "keys"]), Ok(Command::Deploy(a)) if a.mode == deploy::Mode::Keygen && a.out.as_deref() == Some("keys"))
    );
    assert!(
        matches!(command(&["deploy", "token", "--key", "k", "--scope", "a.example,b.example"]), Ok(Command::Deploy(a)) if a.mode == deploy::Mode::Token && a.scope.len() == 2 && a.ttl == 900)
    );
    assert!(
        matches!(command(&["deploy", "token", "--key", "k", "--scope", "*", "--ttl", "60"]), Ok(Command::Deploy(a)) if a.ttl == 60)
    );
    assert!(command(&["deploy", "token", "--scope", "*", "--ttl", "60"]).is_err());
    assert!(command(&["deploy", "token", "--key", "k", "--scope", "*", "--ttl", "0"]).is_err());
}

#[test]
fn parses_and_rejects_secrets_arguments() {
    assert!(
        matches!(command(&["secrets", "info", "--json"]), Ok(Command::Secrets(a)) if a.verb == "info" && a.json)
    );
    assert!(matches!(command(&["secrets", "list", "-d"]), Ok(Command::Secrets(a)) if a.decrypt));
    assert!(
        matches!(command(&["secrets", "get", "k"]), Ok(Command::Secrets(a)) if a.key.as_deref() == Some("k"))
    );
    assert!(
        matches!(command(&["secrets", "set", "k", "v"]), Ok(Command::Secrets(a)) if a.value.as_deref() == Some("v"))
    );
    assert!(
        matches!(command(&["secrets", "set", "k", "--file", "f"]), Ok(Command::Secrets(a)) if a.file.as_deref() == Some("f"))
    );
    assert!(matches!(command(&["secrets", "rm", "k"]), Ok(Command::Secrets(a)) if a.verb == "rm"));
    assert!(
        matches!(command(&["secrets", "migrate", "file"]), Ok(Command::Secrets(a)) if a.key.as_deref() == Some("file"))
    );
    assert!(command(&["secrets", "set", "k"]).is_err());
    assert!(command(&["secrets", "nope"]).is_err());
}

#[test]
fn parses_and_rejects_vendor_arguments() {
    assert!(
        matches!(command(&["add", "npm:preact@10"]), Ok(Command::Vendor(a)) if a.mode == vendor::Mode::Add && a.spec == "npm:preact@10")
    );
    assert!(
        matches!(command(&["add", "jsr:@std/bytes@1", "--dir", "site", "--as", "bytes"]), Ok(Command::Vendor(a)) if a.dir.as_deref() == Some("site") && a.alias.as_deref() == Some("bytes"))
    );
    assert!(
        matches!(command(&["add", "acme:widget", "--registry", "acme=https://cdn.example/{name}"]), Ok(Command::Vendor(a)) if a.registries.len() == 1)
    );
    assert!(
        matches!(command(&["rm", "preact"]), Ok(Command::Vendor(a)) if a.mode == vendor::Mode::Remove && a.spec == "preact")
    );
    assert!(command(&["add"]).is_ok());
    assert!(command(&["rm"]).is_err());
    assert!(command(&["add", "pkg", "--registry", "acme"]).is_err());
    assert!(command(&["rm", "pkg", "--as", "alias"]).is_err());
}

#[test]
fn missing_operands_and_unknown_commands_are_errors() {
    assert!(command(&["run"]).is_err());
    assert!(command(&["-e"]).is_err());
    assert!(command(&["frobnicate"]).is_err());
}

#[test]
fn parses_inspect_flags_before_the_command() {
    let (inspect, command) = invocation(&["--inspect", "run", "a.js"]).expect("parses");
    let inspect = inspect.expect("inspect present");
    assert_eq!(inspect.host, "127.0.0.1");
    assert_eq!(inspect.port, 9229);
    assert!(!inspect.brk);
    assert!(matches!(command, Command::Run { entry, .. } if entry == "a.js"));

    let (inspect, command) =
        invocation(&["--inspect-brk=0.0.0.0:9333", "eval", "1"]).expect("parses");
    let inspect = inspect.expect("inspect present");
    assert_eq!(inspect.host, "0.0.0.0");
    assert_eq!(inspect.port, 9333);
    assert!(inspect.brk);
    assert!(matches!(command, Command::Eval(c) if c == "1"));
}

#[test]
fn a_bundle_invocation_consumes_only_leading_inspect_flags() {
    let argv = args(&[
        "--inspect=127.0.0.1:9333",
        "app.js",
        "--inspect",
        "--flag",
        "value",
    ]);
    let (inspect, rest) = split_inspect(&argv).expect("parses");
    let inspect = inspect.expect("inspect present");
    assert_eq!(inspect.host, "127.0.0.1");
    assert_eq!(inspect.port, 9333);
    assert!(!inspect.brk);
    assert_eq!(rest, args(&["app.js", "--inspect", "--flag", "value"]));
}

#[test]
fn a_bundle_invocation_honours_inspect_brk() {
    let argv = args(&["--inspect-brk", "app.js"]);
    let (inspect, rest) = split_inspect(&argv).expect("parses");
    let inspect = inspect.expect("inspect present");
    assert_eq!(inspect.host, "127.0.0.1");
    assert_eq!(inspect.port, 9229);
    assert!(inspect.brk);
    assert_eq!(rest, args(&["app.js"]));
}

#[test]
fn bad_inspect_arguments_are_errors() {
    assert!(invocation(&["--inspect=", "run", "a.js"]).is_err());
    assert!(invocation(&["--inspect=host", "run", "a.js"]).is_err());
    assert!(invocation(&["--inspect=nope:port", "run", "a.js"]).is_err());
    assert!(invocation(&["--inspectfoo", "run", "a.js"]).is_err());
}

#[test]
fn extended_assets_carry_the_builtin_modules_and_vendor_tree() {
    // The build script embeds js/rt/** and vendor/** so a release build needs
    // no `js/` on disk. At minimum the headline module and the vendored signal
    // core (which it imports) must be present.
    assert!(embedded::ASSETS.iter().any(|(p, _)| *p == "js/rt/std.js"));
    assert!(embedded::ASSETS
        .iter()
        .any(|(p, _)| *p == "js/rt/signals.js"));
    assert!(embedded::ASSETS
        .iter()
        .any(|(p, _)| *p == "vendor/signals-core/signals-core.mjs"));
    assert!(embedded::ASSETS
        .iter()
        .any(|(p, _)| *p == "js/rt/cli/vendor.js"));
    assert!(embedded::ASSETS
        .iter()
        .any(|(p, _)| *p == "js/rt/secrets.js"));
    assert!(embedded::ASSETS
        .iter()
        .any(|(p, _)| *p == "js/rt/cli/secrets.js"));
    assert!(embedded::ASSETS
        .iter()
        .any(|(p, _)| *p == "js/rt/cli/dev.js"));
    assert!(!embedded::ASSETS
        .iter()
        .any(|(p, _)| p.starts_with("vendor/h3/")));
}

#[test]
fn parses_the_temporary_probes() {
    assert!(
        matches!(command(&["health", "--node", "node1"]), Ok(Command::Probe(a)) if a.verb == probe::Verb::Health)
    );
    assert!(matches!(
        command(&["status", "--node", "node1", "--watch"]),
        Ok(Command::Probe(a)) if a.verb == probe::Verb::Status && a.watch
    ));
    assert!(matches!(
        command(&["attach", "--node", "node1", "--app", "a.example"]),
        Ok(Command::Probe(a)) if a.verb == probe::Verb::Attach && a.app.as_deref() == Some("a.example")
    ));
    assert!(command(&["status", "--to", "https://x"]).is_err());
}

#[test]
fn embedded_assets_serve_from_the_synthetic_root() {
    let root = PathBuf::from(rt_core::EMBEDDED_ROOT);
    let assets = rt_core::Assets::new(embedded::ASSETS);

    assert!(assets.get(&root, &root.join("js/rt/std.js")).is_some());
    assert!(assets.get(&root, &root.join("js/rt/nope.js")).is_none());
}
