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
#[link_section = ".init_array.00000"]
static MI_INIT: extern "C" fn() = mi_init;

extern "C" fn mi_init() {
    // SAFETY: mimalloc's option table and page map are process-global; this
    // runs as the first `.init_array` entry so constructors such as libc++'s
    // `newlocale` call cannot reach the interposed `free` before the page map
    // exists (glibc 2.44 frees a NULL locale there).
    unsafe {
        libmimalloc_sys::mi_option_set(MI_OPTION_ARENA_RESERVE, 0);
        libmimalloc_sys::mi_process_init();
    }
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

fn trim_allocator() {
    // SAFETY: mimalloc's collect releases only this process's free pages and
    // is safe to call on any thread.
    unsafe {
        libmimalloc_sys::mi_collect(true);
    }
}

fn run() -> Result<(), String> {
    rt_core::set_trim_hook(trim_allocator);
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
            // `Runtime::run_once` takes a module specifier, so a snippet is
            // written to a temporary module next to the working directory (so
            // relative imports resolve the way they would for `jsrex run ./x.js`)
            // and removed afterwards.
            let snippet = EvalFile::create(&code)?;
            let mut runtime = build_runtime(&root, assets, inspect, None)?;
            runtime.run_once(snippet.path_str()).map_err(|e| e.to_string())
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


















/// A temporary module file for `eval`, removed on drop.
struct EvalFile {
    path: PathBuf,
}



#[cfg(test)]
mod tests;

mod parse_command_1;
pub(crate) use parse_command_1::*;
mod looks_like_root_2;
pub(crate) use looks_like_root_2::*;
