//! The static command registry.
//!
//! One table feeds parsing, human help, `help --json`, shell completion and the
//! generated reference. It is plain data: no traits, no dynamic dispatch, and no
//! engine boot. `help` and `complete` must work from a binary with no `js/`.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Handler {
    Repl,
    Run,
    Task,
    Eval,
    Mcp,
    Serve,
    Compile,
    DeployPush,
    DeployKeygen,
    DeployToken,
    DeployEngine,
    CloudShow,
    CloudGet,
    CloudPut,
    CloudRm,
    CloudExport,
    CloudImport,
    CloudHosts,
    CloudPlan,
    CloudStatus,
    CloudApply,
    CloudExplain,
    CloudImpact,
    CloudDnsAdd,
    CloudDnsRm,
    CloudDeploy,
    Login,
    NodeAdd,
    NodeList,
    NodeShow,
    NodeUse,
    NodeTest,
    NodeSync,
    NodeApply,
    NodeRename,
    NodeRm,
    StoreLs,
    StoreBuckets,
    StorePut,
    StoreGet,
    StoreStat,
    StoreRm,
    StoreUrl,
    StoreTree,
    TokenMint,
    TokenList,
    TokenRefresh,
    TokenRm,
    TokenPath,
    SecretsInfo,
    SecretsList,
    SecretsGet,
    SecretsSet,
    SecretsRemove,
    SecretsMigrate,
    VendorAdd,
    VendorRemove,
    ModuleList,
    ModuleUpgrade,
    DevBless,
    DevCaps,
    DevUnbless,
    Test,
    ProbeHealth,
    ProbeStatus,
    ProbeAttach,
    Help,
    Complete,
    Version,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Complete {
    None,
    Static(&'static [&'static str]),
    Files,
    Dirs,
    Nodes,
    Apps,
    Hosts,
    Secrets,
    Kinds,
    Scopes,
    Presets,
    Providers,
    Tasks,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Node,
    Host,
    Dir,
    File,
    Spec,
    Selector,
    KindName,
    Zone,
    RecordType,
    Scope,
    Text,
    Value,
    Code,
    Number,
    Duration,
}

pub struct Positional {
    pub name: &'static str,
    pub summary: &'static str,
    pub kind: Kind,
    pub required: bool,
    pub variadic: bool,
    pub complete: Complete,
}

pub struct Flag {
    pub long: &'static str,
    pub short: Option<char>,
    pub value: Option<&'static str>,
    pub values: &'static [&'static str],
    pub summary: &'static str,
    pub default: Option<&'static str>,
    pub repeatable: bool,
    pub secret: bool,
    pub required: bool,
    pub kind: Kind,
    pub conflicts: &'static [&'static str],
    pub requires: &'static [&'static str],
    pub complete: Complete,
    pub hidden: bool,
}

pub struct Example {
    pub command: &'static str,
    pub summary: &'static str,
}

pub struct Topic {
    pub name: &'static str,
    pub title: &'static str,
    pub body: &'static str,
}

#[derive(Clone, Copy)]
pub struct Context {
    pub node: bool,
    pub app: bool,
    pub cloud: bool,
}

pub struct Auth {
    pub operation: &'static str,
    pub scopes: &'static [&'static str],
}

pub struct Command {
    pub path: &'static [&'static str],
    pub aliases: &'static [&'static [&'static str]],
    pub summary: &'static str,
    pub usage: &'static str,
    pub positionals: &'static [Positional],
    pub flag_groups: &'static [&'static str],
    pub flags: &'static [Flag],
    pub examples: &'static [Example],
    pub context: Context,
    pub auth: Option<Auth>,
    pub mutates: bool,
    pub hidden: bool,
    pub deprecated: Option<&'static str>,
    pub handler: Handler,
}

pub struct Registry {
    pub version: u8,
    pub commands: &'static [&'static [Command]],
    pub topics: &'static [Topic],
}

pub const NO_CONTEXT: Context = Context {
    node: false,
    app: false,
    cloud: false,
};

pub const NODE_CONTEXT: Context = Context {
    node: true,
    app: false,
    cloud: false,
};

pub const CLOUD_CONTEXT: Context = Context {
    node: true,
    app: false,
    cloud: true,
};

pub const fn command(
    path: &'static [&'static str],
    summary: &'static str,
    usage: &'static str,
    handler: Handler,
) -> Command {
    Command {
        path,
        aliases: &[],
        summary,
        usage,
        positionals: &[],
        flag_groups: &[],
        flags: &[],
        examples: &[],
        context: NO_CONTEXT,
        auth: None,
        mutates: false,
        hidden: false,
        deprecated: None,
        handler,
    }
}

macro_rules! cmd {
    ($path:expr, $summary:expr, $usage:expr, $handler:expr $(, $field:ident = $value:expr)* $(,)?) => {{
        let mut command = $crate::registry::types::command($path, $summary, $usage, $handler);
        $(command.$field = $value;)*
        command
    }};
}

pub(crate) use cmd;

pub const fn req(
    name: &'static str,
    summary: &'static str,
    kind: Kind,
    complete: Complete,
) -> Positional {
    Positional {
        name,
        summary,
        kind,
        required: true,
        variadic: false,
        complete,
    }
}

pub const fn opt(
    name: &'static str,
    summary: &'static str,
    kind: Kind,
    complete: Complete,
) -> Positional {
    Positional {
        name,
        summary,
        kind,
        required: false,
        variadic: false,
        complete,
    }
}

pub const fn rest(
    name: &'static str,
    summary: &'static str,
    kind: Kind,
    complete: Complete,
) -> Positional {
    Positional {
        name,
        summary,
        kind,
        required: false,
        variadic: true,
        complete,
    }
}

pub const fn example(command: &'static str, summary: &'static str) -> Example {
    Example { command, summary }
}

pub const fn flag(long: &'static str, summary: &'static str) -> Flag {
    Flag {
        long,
        short: None,
        value: None,
        values: &[],
        summary,
        default: None,
        repeatable: false,
        secret: false,
        required: false,
        kind: Kind::Text,
        conflicts: &[],
        requires: &[],
        complete: Complete::None,
        hidden: false,
    }
}

pub const fn valued(long: &'static str, value: &'static str, summary: &'static str) -> Flag {
    let mut flag = flag(long, summary);
    flag.value = Some(value);
    flag
}

pub const fn enum_flag(
    long: &'static str,
    value: &'static str,
    values: &'static [&'static str],
    summary: &'static str,
) -> Flag {
    let mut flag = valued(long, value, summary);
    flag.values = values;
    flag.complete = Complete::Static(values);
    flag
}

pub const fn short(mut flag: Flag, short: char) -> Flag {
    flag.short = Some(short);
    flag
}

pub const fn completes(mut flag: Flag, complete: Complete) -> Flag {
    flag.complete = complete;
    flag
}

pub const fn defaults(mut flag: Flag, value: &'static str) -> Flag {
    flag.default = Some(value);
    flag
}

pub const fn repeat(mut flag: Flag) -> Flag {
    flag.repeatable = true;
    flag
}

pub const fn required(mut flag: Flag) -> Flag {
    flag.required = true;
    flag
}

pub const fn number(mut flag: Flag) -> Flag {
    flag.kind = Kind::Number;
    flag
}

pub const fn duration(mut flag: Flag) -> Flag {
    flag.kind = Kind::Duration;
    flag
}

pub const fn conflicts(mut flag: Flag, names: &'static [&'static str]) -> Flag {
    flag.conflicts = names;
    flag
}

pub const fn secret(mut flag: Flag) -> Flag {
    flag.secret = true;
    flag
}

pub const fn node_flag(long: &'static str, value: &'static str, summary: &'static str) -> Flag {
    completes(valued(long, value, summary), Complete::Nodes)
}

pub const fn file_flag(long: &'static str, value: &'static str, summary: &'static str) -> Flag {
    completes(valued(long, value, summary), Complete::Files)
}

pub const fn dir_flag(long: &'static str, value: &'static str, summary: &'static str) -> Flag {
    completes(valued(long, value, summary), Complete::Dirs)
}
