//! `jsrex` — the top-level binary.
//!
//! This is the one crate that sits *above* `rt-core`: it composes the engine
//! runtime from `rt-core` with the two crates that also sit above `rt-core` —
//! `rt-workers` and `rt-ui` — by handing their `deno_core` extensions to
//! [`rt_core::Runtime::with_extensions`] (contracts.md §1). `rt-core` cannot
//! depend on them (that would be a cycle), so the composition happens here.
//!
//! Run `jsrex --help` for the command line.
//!
//! # Self-contained binaries
//!
//! The built-in modules under `js/rt/**` (and the vendored `vendor/**` they
//! import) are compiled into the binary by `build.rs` as a [`rt_core::Assets`]
//! table. If a real `js/rt/std.js` exists next to the working directory (the dev
//! path) the runtime reads modules from disk; otherwise it resolves them against
//! [`rt_core::EMBEDDED_ROOT`] and the loader serves them from memory. Nothing is
//! extracted, so a release build is one file.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Index of `mi_option_arena_reserve` in mimalloc's `mi_option_e` (the binding
/// only names a subset). Each arena reserves a virtual gigabyte by default; a
/// runtime with one arena per thread and one process per core exhausts the
/// commit limit, so reservation is off before the first allocation.
const MI_OPTION_ARENA_RESERVE: i32 = 23;

#[used]
#[link_section = ".init_array"]
static MI_ARENA_RESERVE_OFF: extern "C" fn() = mi_arena_reserve_off;

extern "C" fn mi_arena_reserve_off() {
    // SAFETY: mimalloc's option table is process-global and initialized before
    // any allocation; `.init_array` runs before `main`, so no allocator call can
    // observe a half-initialized table here.
    unsafe { libmimalloc_sys::mi_option_set(MI_OPTION_ARENA_RESERVE, 0) }
}

/// The table `build.rs` generates: `(relative-path, embedded-source)` for every
/// built-in module and vendored asset.
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));
}
mod client;
mod cloud;
mod compile;
mod context;
mod deploy;
mod dev;
mod json;
mod login;
mod mcp;
mod modules;
mod node;
mod probe;
mod registry;
mod secrets;
mod serve;
mod store;
mod task;
mod test;
mod token;
mod vendor;

const USAGE: &str = "\
jsrex — a reactive JavaScript runtime

USAGE:
    jsrex [--inspect[=HOST:PORT]] <command> [args]

Run `jsrex help` for commands, `jsrex help <command>` for flags,
or `jsrex complete bash|zsh|fish` to install completion.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("jsrex: {message}");
            ExitCode::FAILURE
        }
    }
}

/// A parsed `--inspect` flag.
struct Inspect {
    host: String,
    port: u16,
    brk: bool,
}

/// A parsed command line.
enum Command {
    Repl,
    Run {
        entry: String,
        args: Vec<String>,
    },
    Task {
        name: Option<String>,
        args: Vec<String>,
    },
    Eval(String),
    Mcp(mcp::Args),
    Serve(serve::Args),
    Compile(compile::Args),
    Deploy(deploy::DeployArgs),
    Cloud(cloud::CloudArgs),
    Login(login::LoginArgs),
    Node(node::NodeArgs),
    Store(store::StoreArgs),
    Secrets(secrets::SecretsArgs),
    Token(token::TokenArgs),
    Vendor(vendor::Args),
    ModuleAdd(registry::parse::Parsed),
    Modules(modules::Args),
    Dev(dev::DevArgs),
    Test(test::Args),
    Probe(probe::ProbeArgs),
    Help(Vec<String>),
    Complete(Vec<String>),
    Version,
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(test::WORKER_COMMAND) {
        return test::run_worker(&args[1..]);
    }
    let (inspect, rest) = split_inspect(&args)?;
    if let Some(bundle) = rt_core::Bundle::read_current_exe().map_err(|error| error.to_string())? {
        return run_bundle(bundle, inspect);
    }
    match parse_command(rest)? {
        Command::Version => {
            println!("jsrex {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Repl => {
            let (root, assets) = resolve_root()?;
            let mut runtime = build_runtime(&root, assets, None, None)?;
            runtime.repl().map_err(|e| e.to_string())
        }
        Command::Run { entry, args } => {
            let (root, assets) = resolve_root()?;
            let entry = resolve_entry(&entry)?;
            let import_map = entry_import_map(Path::new(&entry))?;
            let mut runtime = build_runtime(&root, assets, inspect, import_map)?;
            let args = std::iter::once(entry.clone()).chain(args).collect();
            runtime.set_args(args);
            runtime.run_auto(&entry).map_err(|e| e.to_string())
        }
        Command::Task { name, args } => {
            let Some(name) = name else {
                return task::print_names();
            };
            let entry = task::resolve(&name)?;
            match task::runner(Path::new(&entry))? {
                task::Runner::Module => run_task_module(&entry, args, inspect),
                task::Runner::Process { program, prefix } => {
                    task::exec(&program, &prefix, Path::new(&entry), &args)
                }
            }
        }
        Command::Deploy(args) => run_client_module(inspect, |root| deploy::module(root, &args)),
        Command::Cloud(args) => run_client_module(inspect, |root| cloud::module(root, &args)),
        Command::Login(args) => run_auto_client_module(inspect, |root| login::module(root, &args)),
        Command::Node(args) => run_client_module(inspect, |root| node::module(root, &args)),
        Command::Store(args) => run_client_module(inspect, |root| store::module(root, &args)),
        Command::Secrets(args) => run_client_module(inspect, |root| secrets::module(root, &args)),
        Command::Token(args) => run_client_module(inspect, |root| token::module(root, &args)),
        Command::Vendor(args) => run_client_module(inspect, |root| vendor::module(root, &args)),
        Command::ModuleAdd(parsed) => {
            if modules::wants_download(&parsed) {
                run_client_module(inspect, |root| modules::download_module(root, &parsed))
            } else {
                modules::run_add(parsed)
            }
        }
        Command::Modules(args) => match args.action {
            modules::Action::List => {
                if args.remote {
                    return run_client_module(inspect, |root| modules::remote_list(root, &args));
                }
                if modules::is_url(args.from.as_deref()) {
                    return Err(
                        "`jsrex modules --from URL` only lists; add `--remote` to list that source"
                            .to_string(),
                    );
                }
                modules::run(&args)
            }
            modules::Action::Upgrade => {
                if !modules::wants_upgrade_download(&args) {
                    return modules::run(&args);
                }
                if modules::installed_specs()?.is_empty() {
                    println!("no modules installed");
                    return Ok(());
                }
                run_client_module(inspect, |root| modules::download_upgrade(root, &args))
            }
        },
        Command::Dev(args) => run_client_module(inspect, |root| dev::module(root, &args)),
        Command::Test(args) => test::run(&args),
        Command::Mcp(args) => run_auto_client_module(inspect, |root| mcp::module(root, &args)),
        Command::Probe(args) => run_client_module(inspect, |root| probe::module(root, &args)),
        Command::Help(args) => registry::run_help(&args),
        Command::Complete(args) => registry::run_complete(&args),
        Command::Eval(code) => {
            let (root, assets) = resolve_root()?;
            // `Runtime::run` takes a module specifier, so a snippet is written to
            // a temporary module next to the working directory (so relative
            // imports resolve the way they would for `jsrex run ./x.js`) and
            // removed afterwards.
            let snippet = EvalFile::create(&code)?;
            let mut runtime = build_runtime(&root, assets, inspect, None)?;
            runtime.run(snippet.path_str()).map_err(|e| e.to_string())
        }
        Command::Serve(args) => {
            if serve::supervise_if_watched(&args)? {
                return Ok(());
            }
            run_server_module(inspect, |root| serve::module(root, &args), &args)
        }
        Command::Compile(args) => compile::run(&args),
    }
}

/// Peel any leading inspect flags off `args`, returning the config and the rest.
fn split_inspect(args: &[String]) -> Result<(Option<Inspect>, &[String]), String> {
    let mut inspect = None;
    let mut rest = args;
    loop {
        let Some(flag) = rest.first() else { break };
        let parsed = if let Some(value) = flag.strip_prefix("--inspect-brk") {
            parse_inspect(value, true)?
        } else if let Some(value) = flag.strip_prefix("--inspect") {
            parse_inspect(value, false)?
        } else {
            break;
        };
        inspect = Some(parsed);
        rest = &rest[1..];
    }
    Ok((inspect, rest))
}

fn parse_inspect(value: &str, brk: bool) -> Result<Inspect, String> {
    let (host, port) = match value.strip_prefix('=') {
        None if value.is_empty() => ("127.0.0.1".to_string(), 9229),
        None => return Err(format!("unknown flag `--inspect{value}`\n\n{USAGE}")),
        Some(address) => split_host_port(address)?,
    };
    Ok(Inspect { host, port, brk })
}

fn split_host_port(address: &str) -> Result<(String, u16), String> {
    let Some((host, port)) = address.rsplit_once(':') else {
        return Err(format!("`--inspect={address}` needs HOST:PORT"));
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = port
        .parse::<u16>()
        .map_err(|_| format!("`--inspect={address}` has an invalid port"))?;
    Ok((host.to_string(), port))
}

fn parse_command(args: &[String]) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::Repl);
    }
    // `run <entry>` owns everything after the entry: a script may legitimately
    // take `--help`, `-h` or `--inspect`. Only flags before the entry belong to
    // jsrex, so handle `run` before the help scanner.
    if args.first().map(String::as_str) == Some("run") {
        return parse_run(&args[1..]);
    }
    // `task <name>` owns everything after the name, exactly like `run`: a task
    // script may take flags that jsrex itself does not define.
    if args.first().map(String::as_str) == Some("task") {
        return parse_task(&args[1..]);
    }
    if let Some(target) = help_target(args) {
        return Ok(Command::Help(target?));
    }
    let routed = registry::parse::route(args).map_err(|error| error.to_string())?;
    let parsed = registry::parse::parse(args).map_err(|error| error.to_string())?;
    match parsed.command.handler {
        registry::types::Handler::Help => Ok(Command::Help(routed.rest.to_vec())),
        registry::types::Handler::Complete => Ok(Command::Complete(routed.rest.to_vec())),
        registry::types::Handler::Version => Ok(Command::Version),
        registry::types::Handler::Repl => Ok(Command::Repl),
        registry::types::Handler::Run => {
            let entry = parsed
                .require_positional(0)
                .map_err(|error| error.to_string())?
                .to_string();
            let args = parsed.positionals.iter().skip(1).cloned().collect();
            Ok(Command::Run { entry, args })
        }
        registry::types::Handler::Task => Ok(Command::Task {
            name: parsed.positional(0).map(str::to_string),
            args: parsed.positionals.iter().skip(1).cloned().collect(),
        }),
        registry::types::Handler::Eval => Ok(Command::Eval(
            parsed
                .require_positional(0)
                .map_err(|error| error.to_string())?
                .to_string(),
        )),
        registry::types::Handler::Mcp => Ok(Command::Mcp(mcp::from_parsed(parsed)?)),
        registry::types::Handler::Serve => Ok(Command::Serve(serve::from_parsed(parsed)?)),
        registry::types::Handler::Compile => Ok(Command::Compile(compile::from_parsed(parsed)?)),
        registry::types::Handler::DeployPush
        | registry::types::Handler::DeployKeygen
        | registry::types::Handler::DeployToken
        | registry::types::Handler::DeployEngine => {
            Ok(Command::Deploy(deploy::from_parsed(parsed)?))
        }
        registry::types::Handler::CloudShow
        | registry::types::Handler::CloudGet
        | registry::types::Handler::CloudPut
        | registry::types::Handler::CloudRm
        | registry::types::Handler::CloudExport
        | registry::types::Handler::CloudImport
        | registry::types::Handler::CloudHosts
        | registry::types::Handler::CloudPlan
        | registry::types::Handler::CloudStatus
        | registry::types::Handler::CloudApply
        | registry::types::Handler::CloudExplain
        | registry::types::Handler::CloudImpact
        | registry::types::Handler::CloudDnsAdd
        | registry::types::Handler::CloudDnsRm
        | registry::types::Handler::CloudDeploy => Ok(Command::Cloud(cloud::from_parsed(parsed)?)),
        registry::types::Handler::Login => Ok(Command::Login(login::from_parsed(parsed)?)),
        registry::types::Handler::NodeAdd
        | registry::types::Handler::NodeList
        | registry::types::Handler::NodeShow
        | registry::types::Handler::NodeUse
        | registry::types::Handler::NodeTest
        | registry::types::Handler::NodeSync
        | registry::types::Handler::NodeApply
        | registry::types::Handler::NodeRename
        | registry::types::Handler::NodeRm => Ok(Command::Node(node::from_parsed(parsed)?)),
        registry::types::Handler::StoreLs
        | registry::types::Handler::StoreBuckets
        | registry::types::Handler::StorePut
        | registry::types::Handler::StoreGet
        | registry::types::Handler::StoreStat
        | registry::types::Handler::StoreRm
        | registry::types::Handler::StoreUrl
        | registry::types::Handler::StoreTree => Ok(Command::Store(store::from_parsed(parsed)?)),
        registry::types::Handler::TokenMint
        | registry::types::Handler::TokenList
        | registry::types::Handler::TokenRefresh
        | registry::types::Handler::TokenRm
        | registry::types::Handler::TokenPath => Ok(Command::Token(token::from_parsed(parsed)?)),
        registry::types::Handler::SecretsInfo
        | registry::types::Handler::SecretsList
        | registry::types::Handler::SecretsGet
        | registry::types::Handler::SecretsSet
        | registry::types::Handler::SecretsRemove
        | registry::types::Handler::SecretsMigrate => {
            Ok(Command::Secrets(secrets::from_parsed(parsed)?))
        }
        registry::types::Handler::VendorAdd => match parsed.positional(0) {
            Some(spec) if !spec.starts_with("rt:") => Ok(Command::Vendor(vendor::from_parsed(
                vendor::Mode::Add,
                parsed,
            )?)),
            _ => Ok(Command::ModuleAdd(parsed)),
        },
        registry::types::Handler::VendorRemove => Ok(Command::Vendor(vendor::from_parsed(
            vendor::Mode::Remove,
            parsed,
        )?)),
        registry::types::Handler::ModuleList => Ok(Command::Modules(modules::from_parsed(parsed)?)),
        registry::types::Handler::ModuleUpgrade => {
            Ok(Command::Modules(modules::from_parsed(parsed)?))
        }
        registry::types::Handler::DevBless
        | registry::types::Handler::DevCaps
        | registry::types::Handler::DevUnbless => Ok(Command::Dev(dev::from_parsed(parsed)?)),
        registry::types::Handler::Test => Ok(Command::Test(test::Args::from_parsed(parsed)?)),
        registry::types::Handler::ProbeHealth => Ok(Command::Probe(probe::from_parsed(
            parsed,
            probe::Verb::Health,
        )?)),
        registry::types::Handler::ProbeStatus => Ok(Command::Probe(probe::from_parsed(
            parsed,
            probe::Verb::Status,
        )?)),
        registry::types::Handler::ProbeAttach => Ok(Command::Probe(probe::from_parsed(
            parsed,
            probe::Verb::Attach,
        )?)),
    }
}

fn parse_task(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        None | Some("--list") | Some("-l") => Ok(Command::Task {
            name: None,
            args: Vec::new(),
        }),
        Some("--help") | Some("-h") => Ok(Command::Help(vec!["task".to_string()])),
        Some(name) => {
            let mut rest = args[1..].to_vec();
            if rest.first().map(String::as_str) == Some("--") {
                rest.remove(0);
            }
            Ok(Command::Task {
                name: Some(name.to_string()),
                args: rest,
            })
        }
    }
}

fn parse_run(args: &[String]) -> Result<Command, String> {
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            index += 1;
            break;
        }
        if arg == "--help" || arg == "-h" {
            return Ok(Command::Help(vec!["run".to_string()]));
        }
        if arg == "--inspect" || arg == "--inspect-brk" {
            index += 2;
            continue;
        }
        if arg.starts_with("--inspect=") || arg.starts_with("--inspect-brk=") {
            index += 1;
            continue;
        }
        break;
    }
    let entry = match args.get(index) {
        Some(entry) => entry.clone(),
        None => return Err("run needs an entry".to_string()),
    };
    let mut rest = args[index + 1..].to_vec();
    if rest.first().map(String::as_str) == Some("--") {
        rest.remove(0);
    }
    Ok(Command::Run { entry, args: rest })
}

fn help_target(args: &[String]) -> Option<Result<Vec<String>, String>> {
    let index = args.iter().position(|arg| arg == "--help" || arg == "-h")?;
    if index == 0 {
        return Some(Ok(args[1..].to_vec()));
    }
    Some(match crate::registry::parse::route(&args[..index]) {
        Ok(routed) => Ok(routed
            .command
            .path
            .iter()
            .map(|part| (*part).to_string())
            .collect()),
        Err(error) => Err(error.to_string()),
    })
}

/// Run the dev server module on a runtime that stays alive until the last
/// listener closes. The entry's import map is used so bare specifiers resolve
/// exactly as they do under `jsrex run`.
fn run_server_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
    args: &serve::Args,
) -> Result<(), String> {
    let (root, assets) = resolve_root()?;
    let import_map = match &args.entry {
        Some(entry) => entry_import_map(Path::new(entry))?,
        None => entry_import_map(&std::env::current_dir().map_err(|error| error.to_string())?)?,
    };
    let file = EvalFile::create(&render(&root)?)?;
    let mut runtime = build_runtime(&root, assets, inspect, import_map)?;
    runtime
        .run_auto(&file.path_str())
        .map_err(|e| e.to_string())
}

/// Run a generated bootstrap module on a fresh runtime. These are one-shot
/// commands: exit when the module settles, even if a keep-alive client session
/// is still pooled (that session must not keep `jsrex` alive).
fn run_client_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<(), String> {
    run_module(inspect, render, false)
}

fn run_auto_client_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<(), String> {
    run_module(inspect, render, true)
}

fn run_task_module(entry: &str, args: Vec<String>, inspect: Option<Inspect>) -> Result<(), String> {
    let (root, assets) = resolve_root()?;
    let import_map = entry_import_map(Path::new(entry))?;
    let mut runtime = build_runtime(&root, assets, inspect, import_map)?;
    let args = std::iter::once(entry.to_string()).chain(args).collect();
    runtime.set_args(args);
    runtime.run_auto(entry).map_err(|e| e.to_string())
}

fn run_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
    auto: bool,
) -> Result<(), String> {
    let (root, assets) = resolve_root()?;
    let file = EvalFile::create(&render(&root)?)?;
    let mut runtime = build_runtime(&root, assets, inspect, None)?;
    if auto {
        return runtime.run_auto(file.path_str()).map_err(|e| e.to_string());
    }
    runtime.run(file.path_str()).map_err(|e| e.to_string())
}

/// Build the jsrex runtime: `rt-core`'s extensions plus the composed
/// `rt-workers` extension.
fn build_runtime(
    root: &Path,
    assets: rt_core::Assets,
    inspect: Option<Inspect>,
    import_map: Option<rt_core::ImportMap>,
) -> Result<rt_core::Runtime, String> {
    let mut options = rt_core::RuntimeOptions::new(root).assets(assets);
    if let Some(map) = import_map {
        options = options.import_map(map);
    }
    let mut options = options.extension(rt_workers::extension(
        rt_workers::WorkerInner::parent(root).assets(assets),
    ));
    if let Some(inspect) = inspect {
        let inspector =
            rt_core::InspectorOptions::new(inspect.host, inspect.port).break_on_start(inspect.brk);
        options = options.inspector(inspector);
    }
    if rt_paths::bool_value(&["engine", "attachable"]) == Some(true) {
        options = options.attachable(true);
    }
    rt_core::Runtime::with_options(options).map_err(|e| e.to_string())
}

/// The nearest project-local map above the entry, so `jsrex run app.js` and a
/// test under `tests/` see the same bare specifiers a deployed bundle sees.
fn entry_import_map(entry: &Path) -> Result<Option<rt_core::ImportMap>, String> {
    if entry.to_string_lossy().starts_with("rt:") {
        return Ok(None);
    }
    let Some(path) = nearest_import_map(entry.parent()) else {
        return Ok(None);
    };
    rt_core::ImportMap::from_file(&path)
        .map(Some)
        .map_err(|error| error.to_string())
}

pub(crate) fn nearest_import_map(start: Option<&Path>) -> Option<PathBuf> {
    let mut dir = start?;
    loop {
        let candidate = dir.join(rt_core::IMPORT_MAP_FILE);
        if candidate.is_file() {
            return Some(candidate);
        }
        dir = dir.parent()?;
    }
}

/// `rt:` specifiers pass through; everything else is canonicalized.
fn resolve_entry(entry: &str) -> Result<String, String> {
    if entry.starts_with("rt:") {
        return Ok(entry.to_string());
    }
    let path = std::fs::canonicalize(entry)
        .map_err(|error| format!("cannot resolve entry `{entry}`: {error}"))?;
    if !path.is_dir() {
        return Ok(path.to_string_lossy().into_owned());
    }
    directory_entry(&path).ok_or_else(|| format!("no entry module in {}", path.display()))
}

/// A directory entry resolves to its `index.js`/`index.mjs`, so `jsrex run .` behaves like a package.
fn directory_entry(dir: &Path) -> Option<String> {
    ["index.js", "index.mjs"]
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
}

/// Run an application appended to this executable. The built-in asset table is
/// reused; the bundle only adds the application's own files.
///
/// A bundle `jsrex compile` wrote carries [`MARKER`], and only then is the
/// compile binder armed: a program whose entry exports `fetch` instead of
/// calling `serve` binds it once its top level settles.
fn run_bundle(bundle: rt_core::Bundle, inspect: Option<Inspect>) -> Result<(), String> {
    let root = PathBuf::from(rt_core::EMBEDDED_ROOT);
    let import_map = match bundle.import_map() {
        Some(text) => {
            Some(rt_core::ImportMap::from_json(text, &root).map_err(|error| error.to_string())?)
        }
        None => None,
    };
    let entry = format!("{}/{}", rt_core::EMBEDDED_ROOT, bundle.entry());
    let serve = bundle.is_marker(compile::MARKER);
    let assets = rt_core::Assets::new(embedded::ASSETS).with_extra(bundle.into_table());
    let mut runtime = build_runtime(&root, assets, inspect, import_map)?;
    if serve {
        runtime.set_binder();
    }
    let args = std::iter::once(entry.clone())
        .chain(std::env::args().skip(1))
        .collect();
    runtime.set_args(args);
    runtime.run_auto(&entry).map_err(|error| error.to_string())
}

/// Locate the project root and the sources to serve from it: `config.json`
/// `runtime.root` or the cwd checkout, else the compiled-in assets under
/// [`rt_core::EMBEDDED_ROOT`].
fn resolve_root() -> Result<(PathBuf, rt_core::Assets), String> {
    if let Some(root) = rt_paths::string(&["runtime", "root"]) {
        let root = PathBuf::from(root);
        if looks_like_root(&root) {
            return Ok((root, rt_core::Assets::EMPTY));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if looks_like_root(&cwd) {
            return Ok((cwd, rt_core::Assets::EMPTY));
        }
    }
    let root = PathBuf::from(rt_core::EMBEDDED_ROOT);
    Ok((root, rt_core::Assets::new(embedded::ASSETS)))
}

/// Whether `root` is a jsrex checkout: it has the built-in modules and the
/// vendored packages they import.
fn looks_like_root(root: &Path) -> bool {
    root.join("js").join("rt").join("std.js").is_file() && root.join("vendor").is_dir()
}

/// A temporary module file for `eval`, removed on drop.
struct EvalFile {
    path: PathBuf,
}

impl EvalFile {
    fn create(code: &str) -> Result<Self, String> {
        let dir = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let name = format!(".jsrex-eval-{}-{nanos}.mjs", std::process::id());
        let path = dir.join(&name);

        // Prefer the cwd so relative imports behave like a real entry; else temp.
        if std::fs::write(&path, code).is_err() {
            let fallback = std::env::temp_dir().join(&name);
            std::fs::write(&fallback, code)
                .map_err(|e| format!("cannot write eval snippet: {e}"))?;
            return Ok(Self { path: fallback });
        }
        Ok(Self { path })
    }

    fn path_str(&self) -> &str {
        // The path is generated from ASCII components.
        self.path.to_str().unwrap_or_default()
    }
}

impl Drop for EvalFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests;
