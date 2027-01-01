use super::*;

pub(crate) fn parse_command(args: &[String]) -> Result<Command, String> {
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


pub(crate) fn parse_task(args: &[String]) -> Result<Command, String> {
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


pub(crate) fn parse_run(args: &[String]) -> Result<Command, String> {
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


pub(crate) fn help_target(args: &[String]) -> Option<Result<Vec<String>, String>> {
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
pub(crate) fn run_server_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
    args: &serve::Args,
) -> Result<(), String> {
    let (root, assets) = resolve_root()?;
    let import_map = match &args.entry {
        Some(entry) => entry_import_map(Path::new(entry))?,
        None => entry_import_map(&std::env::current_dir().map_err(|error| error.to_string())?)?,
    };
    let source = render(&root)?;
    let mut runtime = build_runtime(&root, assets, inspect, import_map)?;
    runtime
        .run_auto_source(&memory_entry(), &source)
        .map_err(|e| e.to_string())
}


/// Run a generated bootstrap module on a fresh runtime. These are one-shot
/// commands: exit when the module settles, even if a keep-alive client session
/// is still pooled (that session must not keep `jsrex` alive).
pub(crate) fn run_client_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<(), String> {
    run_module(inspect, render, false)
}


pub(crate) fn run_auto_client_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<(), String> {
    run_module(inspect, render, true)
}


pub(crate) fn run_task_module(entry: &str, args: Vec<String>, inspect: Option<Inspect>) -> Result<(), String> {
    let (root, assets) = resolve_root()?;
    let import_map = entry_import_map(Path::new(entry))?;
    let mut runtime = build_runtime(&root, assets, inspect, import_map)?;
    let args = std::iter::once(entry.to_string()).chain(args).collect();
    runtime.set_args(args);
    runtime.run_auto(entry).map_err(|e| e.to_string())
}


pub(crate) fn run_module(
    inspect: Option<Inspect>,
    render: impl FnOnce(&Path) -> Result<String, String>,
    auto: bool,
) -> Result<(), String> {
    let (root, assets) = resolve_root()?;
    let source = render(&root)?;
    let entry = memory_entry();
    let mut runtime = build_runtime(&root, assets, inspect, None)?;
    if auto {
        return runtime
            .run_auto_source(&entry, &source)
            .map_err(|e| e.to_string());
    }
    runtime
        .run_once_source(&entry, &source)
        .map_err(|e| e.to_string())
}


/// Build the jsrex runtime: `rt-core`'s extensions plus the composed
/// `rt-workers` extension.
pub(crate) fn build_runtime(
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
pub(crate) fn entry_import_map(entry: &Path) -> Result<Option<rt_core::ImportMap>, String> {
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
pub(crate) fn resolve_entry(entry: &str) -> Result<String, String> {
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
pub(crate) fn directory_entry(dir: &Path) -> Option<String> {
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
pub(crate) fn run_bundle(bundle: rt_core::Bundle, inspect: Option<Inspect>) -> Result<(), String> {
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
pub(crate) fn resolve_root() -> Result<(PathBuf, rt_core::Assets), String> {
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
