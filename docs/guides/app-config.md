# App configuration

Apps read their section of `<config>/config.json` with `appSection(name)` from
`rt:std`. Explicit function arguments win over the file; the file wins over the
built-in default. **No app reads these settings from the environment.**

```js
import { appSection } from 'rt:std'

const CONFIG = await appSection('dns')     // {} when the file or section is absent
```

A missing file or section is not an error: each reader keeps its default, so a
node still boots after a hand edit goes wrong. When a value is a path or a
credential, put it in the file and keep the file `0640` (system) or `0600`
(user). There is no `<config>/env` loader.

The runtime keys (`runtime`, `engine`, `tls`, `storage`, `apps`, `bin`, `acme`)
are in [config.md](./config.md). The sections below are app-owned.

## `dns`

```json
{
  "dns": {
    "authLabel": "example.com",
    "admins": ["admin"],
    "operators": [],
    "viewers": [],
    "cookie": { "name": "auth", "domain": "example.com", "path": "/", "csrf": "admin_csrf", "secure": true },
    "statusTtl": 3000,
    "control": { "bin": "/usr/local/bin/dnsrex", "server": "127.0.0.1:8053", "tokenFile": "/etc/dnsrex/control.token", "timeout": 5000 },
    "replicas": [],
    "dyndns": { "domains": ["example.com"], "ttl": 60, "tokenTtl": 31536000, "issuer": "dns.example.com", "rate": 12 },
    "memory": false,
    "auditLimit": 1000,
    "maxZoneBytes": 8388608,
    "host": "127.0.0.1",
    "port": 8088,
    "tls": { "cert": null, "key": null, "reload": true },
    "replicasFile": "/etc/jsrex/replicas.json",
    "acme": { "ttl": 60, "wait": 15, "retries": 5 }
  }
}
```

`control` is shared by the admin panel, the ACME DNS-01 provider and the
replicator. `replicasFile` is the fallback when `replicas` is empty.

## `auth`

```json
{
  "auth": {
    "origin": "https://auth.example.com",
    "cell": "main",
    "deployKeys": "/etc/jsrex/deploy-key.pub.json",
    "cookie": { "name": "auth", "domain": "example.com", "secure": true },
    "sessionTtl": 1209600,
    "memory": false,
    "signup": "invite",
    "admin": "",
    "adminPassword": "",
    "adminReset": false,
    "invite": { "uses": 1, "ttl": 1209600 },
    "returnHosts": ["example.com", "app.example.com"],
    "oidc": { "issuer": "https://auth.example.com", "emailDomain": "example.com", "clients": [] },
    "session": { "path": "/api/session", "ttlMs": 10000, "timeoutMs": 5000, "cacheMax": 2000 },
    "publicOrigin": ""
  }
}
```

`origin` and `session` also drive the shared `_shared/auth-gate.js`, so every
gated app points at the same identity service without its own copy.

## `git`

```json
{
  "git": {
    "projectRoot": "/var/www/code",
    "host": "git.example.com",
    "owner": "admin",
    "push": true,
    "auth": { "keys": "/etc/jsrex/git-key.pub.json", "issuer": "jsrex", "audience": "git" },
    "fcgi": { "enabled": true, "backend": "/usr/lib/git-core/git-http-backend", "socket": "/run/fcgiwrap.socket" },
    "ssh": {
      "secretFile": "/etc/jsrex/git-ssh.secret",
      "secret": null,
      "authorizedKeys": null,
      "gate": "http://127.0.0.1:8080",
      "jsrex": "/usr/local/bin/jsrex",
      "shell": "/srv/jsrex/apps/git/shell.js"
    }
  }
}
```

`ssh.secretFile` is the production path; `ssh.secret` is an inline override for
tests. The SSH shell still receives `SSH_ORIGINAL_COMMAND` from `sshd` — that is
protocol input, not configuration.

## A worked example: an assistant app

```json
{
  "assistant": {
    "keysFile": "/etc/jsrex/assistant-keys.json",
    "keysInit": false,
    "host": "127.0.0.1",
    "port": 8787,
    "memory": false,
    "sessionTtl": 43200,
    "tokenTtl": 0,
    "staffSso": { "enabled": true, "issuer": "https://auth.example.com", "clientId": "app", "clientSecret": "", "domains": ["example.com"], "adminTag": "@app:admin", "managerTag": "@app:manager" },
    "demo": { "enabled": false, "customerEmail": "", "customerPassword": "", "employeeEmail": "", "employeePassword": "" },
    "upstream": { "baseUrl": "mock", "apiKey": "", "model": "gpt-4o-mini" },
    "egress": { "mode": "enforce", "allow": ["api.deepseek.com"] },
    "mail": { "driver": "jmap", "url": "https://mail.example.com/.well-known/jmap", "token": "", "user": "", "password": "", "account": "", "from": "App <app-auth@example.com>" },
    "operator": { "publicKey": null, "tokenHash": null }
  }
}
```

`mail.password`, `upstream.apiKey`, `staffSso.clientSecret` and the demo
passwords are secrets: the config file's mode is the protection. The operator
plaintext token is not configurable; use `vault.js --token` or the token file.

## `store`, `packages`, `containers`, `media`

```json
{
  "store": { "root": "/var/lib/jsrex/store", "authOrigin": "https://auth.example.com", "memory": false, "inlineBytes": 65536, "maxUpload": 67108864, "maxKeys": 1000, "bucketTtl": 5000, "orphanTtl": 604800, "base": "https://store.local" },
  "packages": { "root": "/var/www/packages", "host": "packages.example.com", "url": "https://packages.example.com", "legacyTokens": true },
  "containers": { "root": "/var/www/containers", "host": "containers.example.com", "url": "https://containers.example.com", "legacyTokens": true },
  "media": { "source": "folder", "bucket": "movies", "store": "https://storage.example.com", "prefix": "", "cookie": "", "root": "/storage/Movies", "pattern": "Avatar.Seven.Havens", "cache": "/var/cache/jsrex/media", "ffmpeg": "ffmpeg", "ffprobe": "ffprobe", "preset": "veryfast", "audio": "128k", "segment": 6, "height": 720, "crf": 23 }
}
```

## `cells` and `project-i`

```json
{
  "cells": { "deployKey": null, "deployUrl": null, "dev": false },
  "project-i": { "stream": null }
}
```

## Migration note

The old `AUTH_*`, `DNSREX_ADMIN_*`, `GIT_*`, `COMPLAI_*`, `STORE_*`,
`PACKAGES_*`, `CONTAINERS_*`, `MEDIA_*`, `CELLS_*` and `ITS_RU_*` process
variables are no longer read by these apps. Move their values into the matching
section, keep the file private, and drop the systemd `Environment=` lines.
`jsrex task install-node` and `docs/deploy/node-setup.md` show a service that has no
`Environment=` lines at all.
