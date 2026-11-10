# Tasks — project and repo scripts

`jsrex task` runs a script from the `tasks/` directory relative to the current
working directory. It is the `package.json`-scripts analogue: one short command
per repeatable job, with no package manager and no task-runner dependency.

```sh
jsrex task                  # list the scripts in ./tasks
jsrex task build            # run ./tasks/build.js
jsrex task build.js         # the suffix is optional
jsrex task db/seed          # nested scripts keep their directory
jsrex task build --release  # arguments are forwarded to the script
```

## Layout

```
tasks/
  build.js         # jsrex task build
  release.sh       # jsrex task release
  db/seed.mjs      # jsrex task db/seed
  docs/check.mjs   # jsrex task docs/check
```

A task name is the path under `tasks/` without its extension. Resolution for
`jsrex task build` tries, in order:

1. `tasks/build`
2. `tasks/build.js`, `.mjs`, `.sh`, `.py`
3. `tasks/build/index.js`, `tasks/build/index.mjs`

A file whose name starts with `_` is a helper and is omitted from the listing;
it remains callable by name.

## How a task runs

| File | Runs as |
| --- | --- |
| `.js` / `.mjs` without a shebang | the jsrex engine, with `rt:` modules, top-level await and signals |
| any file with a shebang | the interpreter named by the shebang (`sh`, `node`, `python3`, …) |
| `.sh` / `.py` without a shebang | `sh` / `python3` |

Trailing arguments are forwarded unchanged after the task path, so
`jsrex task build --release` is `./tasks/build.js --release`. As with
`jsrex run`, a jsrex task sees `args()` from `rt:os` as `[<task path>, ...args]`.
The task inherits the caller's working directory and standard streams.

## This repository

The repo's own tasks:

| Task | What it does |
| --- | --- |
| `jsrex task docs/check-api` | check API pages and relative links |
| `jsrex task matrix` | run the real-process cell matrix |
| `jsrex task soak` | opt-in fd-stability soak |
| `jsrex task size/measure` | attribute release-binary size to crates |
| `jsrex task size/graph` | render `size.json` as the SVG chart |
| `jsrex task size/compare` | render V8 and QuickJS side by side |
| `jsrex task release-artifacts` | build the V8 and QuickJS release artifacts |
| `jsrex task install-bless` | install the one-time capability helper |
| `jsrex task install-node` | install a project node over SSH |
| `jsrex task sync-runtime` | roll the runtime with `jsrex deploy engine` |
| `jsrex task check-hosts` | one request per app host |
| `jsrex task check-h3` | HTTP/3 and HTTP/2 per host |
| `jsrex task ab-protocol` | A/B HTTP/2 against HTTP/1.1 and HTTP/3 |
| `jsrex task load-fleet` | spread a load run over every app host |
| `jsrex task probe-connects` | report curl connection reuse per protocol |
| `jsrex task repro-mute` | reproduce the concurrent-HTTP/2 mute |
| `jsrex task heap` | print the service heap and RSS |
| `jsrex task smaps-buckets` | group a process's mappings by size |

The cross-runtime benchmark harness stays under
[`scripts/bench/`](../../scripts/bench/) and is invoked directly
(`bash scripts/bench/compare.sh`): it orchestrates Node, Bun, Deno and jsrex
and writes the JSON the benchmark pages regenerate charts from.
