//! Prose help topics. They live beside the command table so `jsrex help auth`
//! is not a hard-coded branch in `USAGE`.

use super::types::Topic;

pub static TOPICS: &[Topic] = &[
    Topic {
        name: "workflows",
        title: "The five daily workflows",
        body: "\
run        jsrex run ./app.js        or  jsrex repl
add        jsrex add npm:preact@10
deploy     jsrex deploy ./site --host site.example --node node1
inspect    jsrex cloud show app/auth
apply      jsrex cloud apply --all --dry-run

Node setup happens once: jsrex node add, then jsrex token mint.",
    },
    Topic {
        name: "context",
        title: "Which node and token",
        body: "\
Highest wins:
  1. --to URL
  2. --node NAME
  3. project .jsrex.json `node`
  4. global nodes.json `default`
  5. error naming `jsrex node use <name>`

Tokens resolve from flags, the secrets store, then tokens.json. The value is
never printed. Fixed JSREX_* token variables and /tmp scratch files are gone;
the only jsrex variables are JSREX_CONFIG_DIR and JSREX_STATE_DIR.",
    },
    Topic {
        name: "auth",
        title: "Tokens, keys and scopes",
        body: "\
A token is an Ed25519 JWT scoped to hostnames or cloud actions.
`jsrex deploy keygen` creates the key pair; the private JWK stays off the node.
`jsrex token mint <node> --preset deploy|cloud|ops|read|dns|certs` mints over
SSH and stores the value in the secrets store.

Cloud scopes: cloud:read, cloud:write, dns:write, certs:write, gate:write,
gateway:write. A host-scoped token never grants cloud access.",
    },
    Topic {
        name: "records",
        title: "Cloud records and selectors",
        body: "\
The graph has five kinds: node, app, zone, cert, gateway. A record is
`kind/name`; a selector is `kind`, `kind/name`, `@tag`, or a hostname resolved
through the derived host view.

`cloud show` reads, `cloud put`/`rm` write intent, `cloud apply` derives
artifacts. `cloud impact` shows what one record change touches.",
    },
    Topic {
        name: "completion",
        title: "Shell completion",
        body: "\
  jsrex complete bash
  jsrex complete zsh
  jsrex complete fish

Each script calls `jsrex complete --line \"$COMP_LINE\" --point \"$COMP_POINT\"`.
Candidates are read from this registry and local config; no network and no
engine boot. `--json` is the stable protocol for editors.",
    },
];
