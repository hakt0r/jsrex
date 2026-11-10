//! Command context: the node, app, project and token metadata a command runs
//! against. This is the Rust authority for the non-secret half of resolution;
//! token *values* still stay in the runtime so they are never written into a
//! generated bootstrap module.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use crate::registry::parse::Parsed;

use config::{
    config_dir, find_node, find_project, read_json, roots, state_dir, token_of, trim, unknown_node,
};

mod config;

const DEPLOY_ROOT: &str = "/_deploy";
const CLOUD_ROOT: &str = "/_cloud";

#[derive(Clone, Debug, Default)]
pub struct Context {
    pub node: Option<Node>,
    pub app: Option<App>,
    pub token: Option<Token>,
    pub project: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: Option<String>,
    pub url: String,
    pub deploy_root: String,
    pub cloud_root: String,
    pub ssh: Option<String>,
    pub signing_key: Option<String>,
    pub direct: bool,
}

#[derive(Clone, Debug, Default)]
pub struct App {
    pub name: Option<String>,
    pub host: Option<String>,
    pub dir: Option<String>,
    pub entry: Option<String>,
    pub projects: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Token {
    pub file: Option<String>,
    pub secret: Option<String>,
    pub scope: Vec<String>,
    pub exp: Option<i64>,
}

pub struct Resolver {
    config_dir: PathBuf,
    state_dir: PathBuf,
    cwd: PathBuf,
}

impl Resolver {
    pub fn from_env() -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::new(config_dir(), state_dir(), cwd)
    }

    pub fn new(config_dir: PathBuf, state_dir: PathBuf, cwd: PathBuf) -> Self {
        Self {
            config_dir,
            state_dir,
            cwd,
        }
    }

    pub fn resolve(&self, parsed: &Parsed) -> Result<Context, String> {
        let project = find_project(&self.cwd)?;
        let cloud = parsed.command.context.cloud;
        let node = self.node(parsed, project.as_ref(), cloud)?;
        let app = self.app(parsed, project.as_ref());
        let token = self.token(parsed, node.as_ref())?;
        Ok(Context {
            node,
            app,
            token,
            project: project.map(|project| project.file),
        })
    }

    fn node(
        &self,
        parsed: &Parsed,
        project: Option<&config::Project>,
        cloud: bool,
    ) -> Result<Option<Node>, String> {
        if !parsed.command.context.node {
            return Ok(None);
        }
        let root = parsed.value("root");
        if let Some(to) = parsed.value("to") {
            let url = trim(to);
            if url.is_empty() {
                return Err("`--to` needs a URL".to_string());
            }
            let (deploy_root, cloud_root) = roots(None, root, cloud);
            return Ok(Some(Node {
                name: parsed.value("node").map(str::to_string),
                url,
                deploy_root,
                cloud_root,
                ssh: None,
                signing_key: None,
                direct: true,
            }));
        }
        let name = parsed
            .value("node")
            .map(str::to_string)
            .or_else(|| node_positional(parsed))
            .or_else(|| project.and_then(|project| project.node.clone()));
        let name = match name {
            Some(name) => Some(name),
            None => self.default_node()?,
        };
        let Some(name) = name else {
            return Err("no node selected; run `jsrex node use <name>`".to_string());
        };
        let nodes = self.nodes()?;
        let (canonical, record) =
            find_node(&nodes, &name).ok_or_else(|| unknown_node(&name, &nodes))?;
        let url = config::text_of(record, "url")
            .map(|url| trim(&url))
            .unwrap_or_default();
        if url.is_empty() {
            return Err(format!("node `{canonical}` has no url"));
        }
        let (deploy_root, cloud_root) = roots(Some(record), root, cloud);
        Ok(Some(Node {
            name: Some(canonical.to_string()),
            url,
            deploy_root,
            cloud_root,
            ssh: config::text_of(record, "ssh"),
            signing_key: config::text_of(record, "signing_key"),
            direct: false,
        }))
    }

    fn app(&self, parsed: &Parsed, project: Option<&config::Project>) -> Option<App> {
        let wants = matches!(
            parsed.command.path.first(),
            Some(&"deploy") | Some(&"cloud") | Some(&"node")
        );
        if !wants {
            return None;
        }
        let dir = if parsed.command.path.first() == Some(&"deploy") {
            parsed
                .positional(0)
                .map(PathBuf::from)
                .or_else(|| project.and_then(|project| project.dir.clone()))
        } else {
            project.and_then(|project| project.dir.clone())
        };
        let app = App {
            name: project.and_then(|project| project.app.clone()),
            host: parsed
                .value("host")
                .map(str::to_string)
                .or_else(|| project.and_then(|project| project.host.clone())),
            dir: dir.map(|path| path.to_string_lossy().into_owned()),
            entry: parsed
                .value("entry")
                .map(str::to_string)
                .or_else(|| project.and_then(|project| project.entry.clone()))
                .or_else(|| Some("index.js".to_string())),
            projects: parsed
                .value("projects")
                .map(str::to_string)
                .or_else(|| project.and_then(|project| project.projects.clone())),
        };
        (app.name.is_some() || app.host.is_some() || app.dir.is_some() || app.projects.is_some())
            .then_some(app)
    }

    fn token(&self, parsed: &Parsed, node: Option<&Node>) -> Result<Option<Token>, String> {
        let Some(name) = node.and_then(|node| node.name.as_deref()) else {
            return Ok(None);
        };
        let operation = parsed
            .command
            .auth
            .as_ref()
            .map(|auth| auth.operation)
            .unwrap_or("deploy");
        let Some(value) = read_json(&self.state_dir.join("tokens.json"))? else {
            return Ok(None);
        };
        let record = value
            .get("tokens")
            .and_then(|tokens| tokens.get(name))
            .and_then(|operations| operations.get(operation));
        Ok(record.map(token_of))
    }

    fn nodes(&self) -> Result<BTreeMap<String, Value>, String> {
        let Some(value) = read_json(&self.config_dir.join("nodes.json"))? else {
            return Ok(BTreeMap::new());
        };
        let nodes = value
            .get("nodes")
            .and_then(Value::as_object)
            .map(|nodes| {
                nodes
                    .iter()
                    .map(|(name, record)| (name.clone(), record.clone()))
                    .collect()
            })
            .unwrap_or_default();
        Ok(nodes)
    }

    fn default_node(&self) -> Result<Option<String>, String> {
        let Some(value) = read_json(&self.config_dir.join("nodes.json"))? else {
            return Ok(None);
        };
        Ok(value
            .get("default")
            .and_then(Value::as_str)
            .map(str::to_string))
    }
}

impl Context {
    pub fn to_json(&self) -> String {
        let node = self.node.as_ref().map(|node| {
            crate::json::object(&[
                ("name", node.name.as_deref().map(crate::json::string)),
                ("url", Some(crate::json::string(&node.url))),
                ("deployRoot", Some(crate::json::string(&node.deploy_root))),
                ("cloudRoot", Some(crate::json::string(&node.cloud_root))),
                ("ssh", node.ssh.as_deref().map(crate::json::string)),
                (
                    "signingKey",
                    node.signing_key.as_deref().map(crate::json::string),
                ),
                ("direct", Some(bool_json(node.direct))),
            ])
        });
        let app = self.app.as_ref().map(|app| {
            crate::json::object(&[
                ("name", app.name.as_deref().map(crate::json::string)),
                ("host", app.host.as_deref().map(crate::json::string)),
                ("dir", app.dir.as_deref().map(crate::json::string)),
                ("entry", app.entry.as_deref().map(crate::json::string)),
                ("projects", app.projects.as_deref().map(crate::json::string)),
            ])
        });
        let token = self.token.as_ref().map(|token| {
            crate::json::object(&[
                ("file", token.file.as_deref().map(crate::json::string)),
                ("secret", token.secret.as_deref().map(crate::json::string)),
                ("scope", Some(crate::json::array(&token.scope))),
                ("exp", token.exp.map(|exp| exp.to_string())),
            ])
        });
        crate::json::object(&[
            ("node", node),
            ("app", app),
            ("token", token),
            (
                "project",
                self.project
                    .as_ref()
                    .map(|project| crate::json::string(&project.to_string_lossy())),
            ),
        ])
    }
}

fn node_positional(parsed: &Parsed) -> Option<String> {
    (parsed.command.path.first() == Some(&"node"))
        .then(|| parsed.positional(0).map(str::to_string))
        .flatten()
}

fn bool_json(value: bool) -> String {
    if value {
        "true".to_string()
    } else {
        "false".to_string()
    }
}

#[cfg(test)]
mod tests;
