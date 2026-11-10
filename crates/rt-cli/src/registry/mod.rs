//! The command registry: one static table projected into help and completion.

pub mod types;

mod cloud;
mod complete;
mod deploy;
mod dev;
mod flags;
mod help;
mod login;
mod modules;
mod node;
pub mod parse;
mod probe;
mod root;
mod secrets;
mod store;
mod suggest;
mod token;
mod topics;

pub use complete::run as run_complete;
pub use help::run as run_help;

pub static REGISTRY: types::Registry = types::Registry {
    version: 1,
    commands: &[
        root::COMMANDS,
        deploy::COMMANDS,
        cloud::COMMANDS,
        dev::COMMANDS,
        login::COMMANDS,
        modules::COMMANDS,
        node::COMMANDS,
        store::COMMANDS,
        token::COMMANDS,
        secrets::COMMANDS,
        probe::COMMANDS,
    ],
    topics: topics::TOPICS,
};

pub fn all() -> impl Iterator<Item = &'static types::Command> {
    REGISTRY
        .commands
        .iter()
        .flat_map(|commands| commands.iter())
}

pub fn lookup(path: &[&str]) -> Option<&'static types::Command> {
    all().find(|command| command.path == path || command.aliases.iter().any(|alias| *alias == path))
}

pub fn children(prefix: &[&str]) -> Vec<&'static types::Command> {
    all()
        .filter(|command| {
            command.path.len() == prefix.len() + 1 && command.path.starts_with(prefix)
        })
        .collect()
}

pub fn prefix_exists(path: &[&str]) -> bool {
    all().any(|command| {
        command.path.starts_with(path)
            || command.aliases.iter().any(|alias| alias.starts_with(path))
    })
}

pub fn longest(path: &[&str]) -> Option<&'static types::Command> {
    all()
        .filter(|command| command.path.len() <= path.len() && path.starts_with(command.path))
        .max_by_key(|command| command.path.len())
}

pub fn flags(command: &types::Command) -> Vec<&'static types::Flag> {
    let mut flags: Vec<&'static types::Flag> = Vec::new();
    for name in command.flag_groups {
        if let Some(group) = flags::group(name) {
            flags.extend(group.iter());
        }
    }
    flags.extend(command.flags.iter());
    flags
}

pub fn topic(name: &str) -> Option<&'static types::Topic> {
    REGISTRY.topics.iter().find(|topic| topic.name == name)
}

pub fn version() -> u8 {
    REGISTRY.version
}

#[cfg(test)]
mod tests;
