//! `jsrex serve` — the dev server: static files and/or an entry module.
//!
//! The registry owns flags; this module resolves them into the `rt:dev` options
//! and, for `--watch`, supervises a child process because a module cache cannot
//! be invalidated in place.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use crate::registry::parse::Parsed;

const CHILD_ENV: &str = "JSREX_SERVE_CHILD";
const POLL: Duration = Duration::from_millis(400);
const IGNORED: &[&str] = &[".git", ".jsrex", "node_modules", "target", "vendor"];
const MAX_DEPTH: usize = 32;

pub struct Args {
    pub entry: Option<String>,
    pub root: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub https: bool,
    pub trust: bool,
    pub untrust: bool,
    pub renew: bool,
    pub cert: Option<String>,
    pub key: Option<String>,
    pub acme: Vec<String>,
    pub acme_challenge: Option<String>,
    pub acme_hook: Option<String>,
    pub acme_hook_wait: Option<u64>,
    pub email: Option<String>,
    pub acme_prod: bool,
    pub acme_directory: Option<String>,
    pub acme_port: Option<u16>,
    pub tls_dir: Option<String>,
    pub config: Option<String>,
    pub watch: bool,
}

pub fn from_parsed(parsed: Parsed) -> Result<Args, String> {
    let acme_hook = parsed.value("acme-hook").map(str::to_string);
    let acme_challenge = parsed
        .value("acme-challenge")
        .map(str::to_string)
        .or_else(|| acme_hook.as_ref().map(|_| "dns-01".to_string()));
    let args = Args {
        entry: parsed.positional(0).map(str::to_string),
        root: parsed.value("root").map(str::to_string),
        host: parsed.value("host").map(str::to_string),
        port: number(parsed.value("port"), "port")?,
        https: parsed.boolean("https"),
        trust: parsed.boolean("trust"),
        untrust: parsed.boolean("untrust"),
        renew: parsed.boolean("renew"),
        cert: parsed.value("cert").map(str::to_string),
        key: parsed.value("key").map(str::to_string),
        acme: parsed
            .values("acme")
            .into_iter()
            .map(str::to_string)
            .collect(),
        acme_challenge,
        acme_hook,
        acme_hook_wait: number(parsed.value("acme-hook-wait"), "acme-hook-wait")?,
        email: parsed.value("email").map(str::to_string),
        acme_prod: parsed.boolean("acme-prod"),
        acme_directory: parsed.value("acme-directory").map(str::to_string),
        acme_port: number(parsed.value("acme-port"), "acme-port")?,
        tls_dir: parsed.value("tls-dir").map(str::to_string),
        config: parsed.value("config").map(str::to_string),
        watch: parsed.boolean("watch"),
    };
    validate(&args)?;
    Ok(args)
}

fn validate(args: &Args) -> Result<(), String> {
    if args.trust && args.untrust {
        return Err("serve: `--trust` and `--untrust` are mutually exclusive".to_string());
    }
    if !args.acme.is_empty() && (args.trust || args.untrust) {
        return Err("serve: trust applies to the local CA, not ACME".to_string());
    }
    if args.cert.is_some() && (args.trust || args.untrust) {
        return Err("serve: trust applies to the local CA, not --cert/--key".to_string());
    }
    if args.cert.is_some() != args.key.is_some() {
        return Err("serve: `--cert` and `--key` go together".to_string());
    }
    if !args.acme.is_empty() && args.cert.is_some() {
        return Err("serve: `--acme` and `--cert/--key` are mutually exclusive".to_string());
    }
    if !args.acme.is_empty() && args.https {
        return Err("serve: `--acme` and `--https` are mutually exclusive".to_string());
    }
    if args.cert.is_some() && args.https {
        return Err("serve: `--https` and `--cert/--key` are mutually exclusive".to_string());
    }
    if args.acme_prod && args.acme.is_empty() {
        return Err("serve: `--acme-prod` needs `--acme DOMAIN`".to_string());
    }
    if args.acme_directory.is_some() && args.acme.is_empty() {
        return Err("serve: `--acme-directory` needs `--acme DOMAIN`".to_string());
    }
    if args.acme_directory.is_some() && args.acme_prod {
        return Err("serve: `--acme-directory` and `--acme-prod` conflict".to_string());
    }
    Ok(())
}

fn number<T: std::str::FromStr>(value: Option<&str>, name: &str) -> Result<Option<T>, String> {
    match value {
        Some(value) => value
            .parse()
            .map(Some)
            .map_err(|_| format!("`--{name}` needs a number, got `{value}`")),
        None => Ok(None),
    }
}

pub fn module(root: &Path, args: &Args) -> Result<String, String> {
    let options = crate::json::object(&[
        ("entry", args.entry.as_deref().map(crate::json::string)),
        ("root", args.root.as_deref().map(crate::json::string)),
        ("host", args.host.as_deref().map(crate::json::string)),
        ("port", args.port.map(|port| port.to_string())),
        ("https", bool_value(args.https)),
        ("trust", bool_value(args.trust)),
        ("untrust", bool_value(args.untrust)),
        ("renew", bool_value(args.renew)),
        ("tls", tls_option(args)),
        ("acme", acme_option(args)),
        ("tlsDir", args.tls_dir.as_deref().map(crate::json::string)),
        ("config", args.config.as_deref().map(crate::json::string)),
        ("watch", bool_value(args.watch)),
    ]);
    crate::client::module(root, &["cli", "serve.js"], "__jsrexServe", &options)
}

fn bool_value(value: bool) -> Option<String> {
    value.then(|| "true".to_string())
}

fn tls_option(args: &Args) -> Option<String> {
    let cert = args.cert.as_deref()?;
    let key = args.key.as_deref()?;
    Some(format!(
        "{{certPath: {}, keyPath: {}}}",
        crate::json::string(cert),
        crate::json::string(key)
    ))
}

fn acme_option(args: &Args) -> Option<String> {
    if args.acme.is_empty() {
        return None;
    }
    let fields = crate::json::array(&args.acme);
    let mut body = vec![format!("\"names\": {fields}")];
    if let Some(email) = &args.email {
        body.push(format!("\"email\": {}", crate::json::string(email)));
    }
    if let Some(directory) = &args.acme_directory {
        body.push(format!("\"directory\": {}", crate::json::string(directory)));
    }
    if let Some(challenge) = args
        .acme_challenge
        .as_deref()
        .or(args.acme_hook.as_ref().map(|_| "dns-01"))
    {
        body.push(format!("\"challenge\": {}", crate::json::string(challenge)));
    }
    if let Some(hook) = &args.acme_hook {
        body.push(format!("\"hook\": {}", crate::json::string(hook)));
    }
    if let Some(wait) = args.acme_hook_wait {
        body.push(format!("\"wait\": {wait}"));
    }
    if let Some(port) = args.acme_port {
        body.push(format!("\"port\": {port}"));
    }
    if args.acme_prod {
        body.push("\"production\": true".to_string());
    }
    if let Some(dir) = &args.tls_dir {
        body.push(format!("\"dir\": {}", crate::json::string(dir)));
    }
    Some(format!("{{{}}}", body.join(", ")))
}

/// Run the watch supervisor, returning `true` once it exits.
///
/// `false` means the caller should evaluate the server module in this process.
pub fn supervise_if_watched(args: &Args) -> Result<bool, String> {
    if !args.watch || child() {
        return Ok(false);
    }
    supervise(args)?;
    Ok(true)
}

fn child() -> bool {
    std::env::var_os(CHILD_ENV).is_some()
}

fn supervise(args: &Args) -> Result<(), String> {
    let root = watch_root(args);
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let argv = child_argv();
    println!("jsrex serve  watching {} (Ctrl-C to stop)", root.display());
    let mut snapshot = scan(&root);
    let mut running = spawn(&exe, &argv)?;
    loop {
        std::thread::sleep(POLL);
        if let Some(status) = running.try_wait().map_err(|error| error.to_string())? {
            return finish(status);
        }
        let next = scan(&root);
        if next != snapshot {
            snapshot = next;
            restart(&mut running, &exe, &argv)?;
        }
    }
}

fn child_argv() -> Vec<std::ffi::OsString> {
    std::env::args_os()
        .skip(1)
        .filter(|arg| arg != "--watch")
        .collect()
}

fn spawn(exe: &Path, argv: &[std::ffi::OsString]) -> Result<Child, String> {
    Command::new(exe)
        .args(argv)
        .env(CHILD_ENV, "1")
        .spawn()
        .map_err(|error| format!("cannot start the dev server: {error}"))
}

fn restart(running: &mut Child, exe: &Path, argv: &[std::ffi::OsString]) -> Result<(), String> {
    let _ = running.kill();
    let _ = running.wait();
    *running = spawn(exe, argv)?;
    Ok(())
}

fn finish(status: std::process::ExitStatus) -> Result<(), String> {
    let interrupted = status.code().is_none();
    match status.success() || interrupted {
        true => Ok(()),
        false => Err(format!("serve: child exited with {status}")),
    }
}

fn watch_root(args: &Args) -> PathBuf {
    if let Some(root) = &args.root {
        return PathBuf::from(root);
    }
    let Some(entry) = &args.entry else {
        return PathBuf::from(".");
    };
    let path = PathBuf::from(entry);
    if path.is_dir() {
        return path;
    }
    path.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn scan(root: &Path) -> Vec<(PathBuf, u64, u64)> {
    let mut files = Vec::new();
    walk(root, &mut files, 0);
    files.sort();
    files
}

fn walk(dir: &Path, files: &mut Vec<(PathBuf, u64, u64)>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name.to_str().is_some_and(|name| IGNORED.contains(&name)) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            walk(&path, files, depth + 1);
        } else if meta.is_file() {
            let stamp = meta.modified().ok().and_then(stamp).unwrap_or_default();
            files.push((path, stamp, meta.len()));
        }
    }
}

fn stamp(time: std::time::SystemTime) -> Option<u64> {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_nanos() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::parse::parse as parse_args;

    fn parsed(list: &[&str]) -> Result<Args, String> {
        let argv: Vec<String> = list.iter().map(|value| (*value).to_string()).collect();
        from_parsed(parse_args(&argv).map_err(|error| error.to_string())?)
    }

    #[test]
    fn parses_a_dev_server() {
        let args =
            parsed(&["serve", "app.js", "--port", "3000", "--https", "--watch"]).expect("parses");
        assert_eq!(args.entry.as_deref(), Some("app.js"));
        assert_eq!(args.port, Some(3000));
        assert!(args.https && args.watch);
    }

    #[test]
    fn parses_trust_and_dns01() {
        let args = parsed(&[
            "serve",
            "app.js",
            "--https",
            "--trust",
            "--renew",
            "--acme-hook",
            "/tmp/hook",
        ])
        .expect("parses");
        assert!(args.trust && args.renew);
        assert_eq!(args.acme_hook.as_deref(), Some("/tmp/hook"));
        assert_eq!(args.acme_challenge.as_deref(), Some("dns-01"));

        let dns = parsed(&[
            "serve",
            "--acme",
            "*.example.test",
            "--acme-challenge",
            "dns-01",
            "--acme-hook-wait",
            "2000",
        ])
        .expect("dns-01");
        assert_eq!(dns.acme_challenge.as_deref(), Some("dns-01"));
        assert_eq!(dns.acme_hook_wait, Some(2000));
    }

    #[test]
    fn trust_and_untrust_are_exclusive() {
        assert!(parsed(&["serve", "--trust", "--untrust"]).is_err());
        assert!(parsed(&["serve", "--acme", "example.test", "--trust"]).is_err());
    }

    #[test]
    fn acme_conflicts_with_explicit_tls() {
        assert!(parsed(&["serve", "--acme", "example.test", "--https"]).is_err());
        assert!(parsed(&[
            "serve",
            "--acme",
            "example.test",
            "--cert",
            "a",
            "--key",
            "b"
        ])
        .is_err());
        assert!(parsed(&["serve", "--cert", "a"]).is_err());
    }

    #[test]
    fn acme_prod_needs_a_domain() {
        assert!(parsed(&["serve", "--acme-prod"]).is_err());
        assert!(parsed(&[
            "serve",
            "--acme",
            "example.test",
            "--acme-prod",
            "--email",
            "a@b.c"
        ])
        .is_ok());
    }
}
