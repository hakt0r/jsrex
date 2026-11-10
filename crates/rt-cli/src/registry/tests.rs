use std::collections::HashSet;

use super::*;

#[test]
fn paths_and_aliases_are_unique() {
    let mut seen = HashSet::new();
    for command in all() {
        assert!(
            seen.insert(command.path),
            "duplicate command path {:?}",
            command.path
        );
        for alias in command.aliases {
            assert!(seen.insert(alias), "duplicate alias {alias:?}");
        }
    }
}

#[test]
fn every_handler_has_one_canonical_path() {
    let mut seen = HashSet::new();
    for command in all() {
        assert!(
            seen.insert(command.handler),
            "handler {:?} is reachable from more than one command",
            command.handler
        );
    }
}

#[test]
fn every_command_is_documented() {
    for command in all() {
        assert!(
            !command.summary.is_empty(),
            "{:?} has no summary",
            command.path
        );
        assert!(
            command.usage.starts_with("jsrex "),
            "{:?} has a bad usage",
            command.path
        );
        assert!(
            !command.examples.is_empty(),
            "{:?} has no example",
            command.path
        );
        for example in command.examples {
            assert!(
                example.command.starts_with("jsrex "),
                "{:?} example does not start with jsrex: {}",
                command.path,
                example.command
            );
            assert!(
                !example.summary.is_empty(),
                "{:?} example has no summary",
                command.path
            );
        }
        for name in command.flag_groups {
            assert!(
                super::flags::group(name).is_some(),
                "{:?} names unknown group {name}",
                command.path
            );
        }
    }
}

#[test]
fn every_flag_is_documented_and_unique() {
    for command in all() {
        let mut longs = HashSet::new();
        for flag in flags(command) {
            assert!(
                !flag.summary.is_empty(),
                "{:?} has an undocumented flag",
                command.path
            );
            assert!(
                longs.insert(flag.long),
                "{:?} declares --{} twice",
                command.path,
                flag.long
            );
        }
    }
}

#[test]
fn lookups_walk_objects_and_aliases() {
    assert!(lookup(&["deploy"]).is_some());
    assert!(lookup(&["deploy", "keygen"]).is_some());
    assert!(lookup(&["cloud", "dns", "add"]).is_some());
    assert!(lookup(&["secrets", "rm"]).is_some());
    assert!(lookup(&["secrets", "remove"]).is_none());
    assert!(lookup(&["eval"]).is_some());
    assert!(lookup(&["modules"]).is_some());
    assert!(lookup(&["upgrade"]).is_some());
    assert!(lookup(&["login"]).is_some());
    assert!(lookup(&["-e"]).is_none());
    assert!(lookup(&["--eval"]).is_none());
    assert!(children(&[]).len() == 20);
    assert!(children(&["node"]).len() == 9);
    assert!(children(&["cloud", "dns"]).len() == 2);
    assert!(prefix_exists(&["node"]));
    assert!(!prefix_exists(&["node", "nope"]));
}

#[test]
fn every_command_round_trips_through_help_json() {
    let document = super::help::document();
    assert!(document.contains("\"version\": 1"));
    for command in all() {
        let parts: Vec<String> = command
            .path
            .iter()
            .map(|part| format!("\"{part}\""))
            .collect();
        let path = format!("\"path\": [{}]", parts.join(", "));
        assert!(document.contains(&path), "missing {path}");
    }
}

#[test]
fn topics_are_named_and_unique() {
    let mut seen = HashSet::new();
    for topic in REGISTRY.topics {
        assert!(seen.insert(topic.name), "duplicate topic {}", topic.name);
        assert!(!topic.title.is_empty());
        assert!(!topic.body.is_empty());
    }
}
