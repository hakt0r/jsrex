use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Resolver, CLOUD_ROOT, DEPLOY_ROOT};
use crate::registry::parse::{parse, Parsed};

fn temp(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("jsrex-context-{name}-{nanos}"));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|value| (*value).to_string()).collect()
}

fn parsed(list: &[&str]) -> Parsed {
    parse(&args(list)).expect("parses")
}

fn resolver(root: &Path) -> Resolver {
    Resolver::new(root.join("config"), root.join("state"), root.join("work"))
}

fn nodes(root: &Path) {
    let config = root.join("config");
    fs::create_dir_all(&config).expect("config");
    fs::write(
        config.join("nodes.json"),
        r#"{
  "version": 1,
  "default": "node1",
  "nodes": {
    "node1": {
      "url": "https://hazel.example/",
      "ssh": "root@hazel.example",
      "deploy_root": "/_d",
      "cloud_root": "/_c",
      "aliases": ["prod"]
    }
  }
}"#,
    )
    .expect("nodes");
}

fn project(root: &Path, body: &str) {
    let work = root.join("work");
    fs::create_dir_all(&work).expect("work");
    fs::write(work.join(".jsrex.json"), body).expect("project");
}

#[test]
fn resolves_the_default_node_and_alias() {
    let root = temp("nodes");
    nodes(&root);
    let context = resolver(&root)
        .resolve(&parsed(&["cloud", "show"]))
        .expect("context");
    let node = context.node.expect("node");
    assert_eq!(node.name.as_deref(), Some("node1"));
    assert_eq!(node.url, "https://hazel.example");
    assert_eq!(node.deploy_root, "/_d");
    assert_eq!(node.cloud_root, "/_c");
    assert_eq!(node.ssh.as_deref(), Some("root@hazel.example"));

    let context = resolver(&root)
        .resolve(&parsed(&["cloud", "show", "--node", "prod"]))
        .expect("alias");
    assert_eq!(context.node.expect("node").name.as_deref(), Some("node1"));
}

#[test]
fn resolves_a_direct_endpoint_and_root() {
    let root = temp("direct");
    fs::create_dir_all(&root).expect("root");
    let context = resolver(&root)
        .resolve(&parsed(&[
            "deploy",
            "--to",
            "https://node.example/",
            "--root",
            "/deploy",
        ]))
        .expect("context");
    let node = context.node.expect("node");
    assert_eq!(node.url, "https://node.example");
    assert!(node.direct);
    assert_eq!(node.deploy_root, "/deploy");
    assert_eq!(node.cloud_root, CLOUD_ROOT);
}

#[test]
fn fills_app_and_dir_from_the_project() {
    let root = temp("project");
    nodes(&root);
    project(
        &root,
        r#"{"version":2,"node":"node1","app":"auth","host":"auth.example","dir":"site","entry":"main.js","projects":"projects"}"#,
    );
    let context = resolver(&root)
        .resolve(&parsed(&["deploy"]))
        .expect("context");
    let app = context.app.expect("app");
    assert_eq!(app.name.as_deref(), Some("auth"));
    assert_eq!(app.host.as_deref(), Some("auth.example"));
    assert_eq!(app.entry.as_deref(), Some("main.js"));
    assert_eq!(app.projects.as_deref(), Some("projects"));
    assert!(app.dir.expect("dir").ends_with("/work/site"));
    assert_eq!(context.project, Some(root.join("work/.jsrex.json")));
}

#[test]
fn rejects_a_secret_in_the_project_file() {
    let root = temp("secret");
    project(&root, r#"{"version":2,"token":"leak"}"#);
    let error = resolver(&root)
        .resolve(&parsed(&["cloud", "show"]))
        .expect_err("secret");
    assert!(error.contains("must not contain token"), "{error}");
}

#[test]
fn reports_a_missing_node() {
    let root = temp("missing");
    let error = resolver(&root)
        .resolve(&parsed(&["cloud", "show"]))
        .expect_err("missing node");
    assert!(error.contains("no node selected"), "{error}");
}

#[test]
fn resolves_node_positionals_for_node_commands() {
    let root = temp("node-positional");
    nodes(&root);
    let context = resolver(&root)
        .resolve(&parsed(&["node", "test", "prod"]))
        .expect("context");
    assert_eq!(context.node.expect("node").name.as_deref(), Some("node1"));
}

#[test]
fn reads_token_metadata_without_the_value() {
    let root = temp("token");
    nodes(&root);
    let state = root.join("state");
    fs::create_dir_all(&state).expect("state");
    fs::write(
        state.join("tokens.json"),
        r#"{"version":1,"tokens":{"node1":{"cloud":{"secret":"node:node1:cloud","scope":["cloud:read"],"exp":1760000000}}}}"#,
    )
    .expect("tokens");
    let context = resolver(&root)
        .resolve(&parsed(&["cloud", "show"]))
        .expect("context");
    let token = context.token.expect("token");
    assert_eq!(token.secret.as_deref(), Some("node:node1:cloud"));
    assert_eq!(token.scope, ["cloud:read"]);
    assert_eq!(token.exp, Some(1760000000));
}

#[test]
fn deploy_root_defaults_stay_distinct() {
    let root = temp("roots");
    fs::create_dir_all(&root).expect("root");
    let context = resolver(&root)
        .resolve(&parsed(&["deploy", "--to", "https://x.example"]))
        .expect("context");
    let node = context.node.expect("node");
    assert_eq!(node.deploy_root, DEPLOY_ROOT);
    assert_eq!(node.cloud_root, CLOUD_ROOT);
}
