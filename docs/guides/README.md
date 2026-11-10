# Guides — building an app

Day-to-day usage: configuration, packaging, HTTP, TLS, tests and services.
Everything here assumes you can already run `jsrex run`; start with
[Getting started](../getting-started.md) if you cannot.

Back to the [documentation index](../README.md) · [API reference](../api/README.md)

## Read in this order

1. [Configuration](./config.md) — the two roots and `config.json`
2. [Packages](./packages.md) — vendor a dependency without a package manager
3. [Streaming](./streaming.md) — response and request bodies
4. [Middleware](./middleware.md) — preware → middleware → postware
5. [TLS](./tls.md) — SNI identities and per-host certificates
6. [Test runner](./test-runner.md) — suites, sizes, snapshots
7. [Tasks](./tasks.md) — `jsrex task`, the `tasks/` directory

## All guides

| Page | What it covers |
| --- | --- |
| [Configuration](./config.md) | Roots, `config.json`, resolution order |
| [App configuration](./app-config.md) | Per-app config sections (`dns`, `auth`, `store`, …) |
| [Packages](./packages.md) | `jsrex add` / `jsrex rm`, vendor layout, custom registries |
| [Dev server](./dev-server.md) | `jsrex serve --watch`, local CA, static fallback |
| [Streaming](./streaming.md) | Streaming response and request bodies, backpressure |
| [Middleware](./middleware.md) | The preware/middleware/postware pipeline |
| [TLS](./tls.md) | One listener, SNI identities, hot certificate reload |
| [Test runner](./test-runner.md) | Fixtures, sizes, reporters, snapshots |
| [Services](./service.md) | `rt:service`, systemd units, user and system scope |
| [Tasks](./tasks.md) | `jsrex task`, script resolution, the repo's own tasks |

## See also

- [API: net](../api/net.md) and [API: http](../api/http.md) for the request API
- [Deploy](../deploy/README.md) when the app is ready to ship
- [Durable objects](../data/durable-objects.md) when the app needs state
