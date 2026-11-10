# `rt:cloud` — the deploy graph

The cloud module turns a declarative record set into routes, DNS, certificates,
the gateway table and the gate registry. It is the library behind
`jsrex cloud show|status|apply`.

```js
import {
  createStore, openStore, memoryStore,
  validate_graph, validate_record,
  plan_cloud, plan_certs, plan_gateway, plan_gate, plan_buckets,
  explain, explain_bucket, impact,
  create_apply, createCloudHandler,
  cloudAllows, applyAllows,
  compile_dns, plan_dns, preserve_ephemeral, render_record, seed_dns,
  candidate_keys, explicit_records_from_zone,
  remove_zone_record, set_zone_record,
} from 'rt:cloud'
```

## Store

```js
const store = await openStore()               // durable, cell-backed
const local = memoryStore()                   // tests
```

| Method | Meaning |
| --- | --- |
| `load()` / `list()` | The record set |
| `get(kind, name)` | One record, or `null` |
| `put(record, { ifRevision })` | Write one record (optimistic concurrency) |
| `remove(kind, name, { ifRevision })` | Remove one |
| `replace(records, { ifRevision })` | Replace the set |
| `revision()` | The current revision (promise) |
| `close()` | Release the backing cell |

A stale `ifRevision` returns `{ ok: false, stale: true, revision }` rather than
overwriting.

## Validation

```js
const result = validate_graph(records)
if (!result.ok) console.error(result.errors)
```

`validate_record(record)` checks one record; `is_fqdn`, `is_tag`,
`is_wildcard`, `is_capability` test individual shapes.

Lower-level schema helpers are exported too:

| Export | Meaning |
| --- | --- |
| `catalog_of(records)` | The record catalog |
| `apps_catalog_of(records)` | Catalog restricted to apps |
| `node_of(records, name)` | One node record, or `null` |
| `find_record(records, key)` | Lookup by key |
| `record_key(record)` | The stable key for a record |
| `derived_candidates(record)` | Names/records this one implies |
| `materialise(records)` | Expand intent into concrete records |

## Planning

```js
const plan = plan_cloud(records, { node: 'node-a' })

const certs = plan_certs(records)
const gateway = plan_gateway(records)
const gate = plan_gate(records, hosts)
const buckets = plan_buckets(records)
```

Planning is pure: it derives intent and reports validation errors without
writing anything. `apply` refuses to write a plan with a validation error.

## Explain and impact

```js
explain(records, 'app.example.com')
// host → app, DNS, cert, gate, route

explain_bucket(records, 'media')
impact(records, 'node:a')
```

## Apply

```js
const apply = create_apply({ store, control, io, paths, dispatch, authorization })
const report = await apply({ only: ['dns', 'certs'], dryRun: true })
```

Steps are `dns`, `certs`, `gate`, `gateway`; `only` selects a subset and
`dryRun` computes every validation without writing. `node` scopes the plan to
one node, and `force` reorders certificates even when the installed identities
are fresh.

## HTTP surface

```js
const handler = createCloudHandler({ store, keys, apps: () => node.apps })
serve(443, handler)
```

Routes: `/graph`, `/export`, `/hosts`, `/plan`, `/status`, `/explain`,
`/impact`, `/apply`, `/zone/:apex/record`, `/record/:kind/:name`.

`cloudAllows(principal, action)` and `applyAllows(principal, only)` gate an
authenticated principal by token scope.

## DNS derivation

```js
const records = plan_dns(records)
const compiled = compile_dns(records)
const preserved = preserve_ephemeral(compiled, current)
const line = render_record(record)
const seeded = seed_dns(zoneText)
const keys = candidate_keys(record)
const explicit = explicit_records_from_zone(zoneText)
```

`set_zone_record` and `remove_zone_record` mutate a provider zone in place.

## Notes

- The graph stores intent; `apply` derives and reconciles. There is no hidden
  state to drift from.
- `explain` is the debugging entry point: it shows the whole chain for one host.
- See [cloud configuration](../deploy/cloud-config.md) for the record schema and the
  CLI, and [cloud contracts](../deploy/cloud-contracts.md) for the wire format.
