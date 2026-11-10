# `rt:cells` — durable objects

A cell is a durable, ordered key-value space (or a SQL database) with a commit
log, watchers, leases and snapshots. One redb database per cell; MVCC reads;
crash-safe commits.

```js
import { cells, Cell, createReplicator, createReplicaReceiver, httpReplicator, replicaHandler } from 'rt:cells'
```

Keys and values are opaque bytes. The helpers accept a string (UTF-8) or a
`Uint8Array` and always return bytes.

## cells.open

```js
cells.open(options)
```

```js
const space = await cells.open({ class: 'space', id: 'acme' })

await space.put('story:home', 'once upon a time')
await space.commit()

console.log(await space.get('story:home'))   // Uint8Array
```

### Options

| Key | Meaning |
| --- | --- |
| `class`, `id` | Identity; the same pair always addresses the same cell |
| `memory` | `true` keeps the cell in memory (tests) |
| `fenced` | `true` requires an explicit lease before writes |
| `engine` | `'kv'` (default) or `'sql'` |
| `exclusive` | Fail if another process has the cell open |
| `migrations` | SQL migrations applied on open |

`cells.open` is an async await point; the handle is a [`Cell`](#cell).

## `Cell`

### Read and write (KV)

```js
await cell.put(key, value)
await cell.delete(key)

const value = await cell.get(key)       // Uint8Array | null
const pairs = await cell.scan('story:') // [[key, value], …]
const page  = await cell.scanPage('story:', after, 100)
// page.rows, page.next
```

| Method | Result |
| --- | --- |
| `get(key)` | `Uint8Array \| null` |
| `put(key, value)` | Buffered until commit |
| `put_if(key, value, lease)` | Fenced write |
| `delete(key)` | Buffered until commit |
| `delete_if(key, lease)` | Fenced delete |
| `scan(prefix = '')` | All matching pairs |
| `scanPage(prefix, after, limit)` | `{ rows, next }` |
| `history(from, limit)` | Commit history |

Reads see uncommitted writes made through the same handle.

### commit

```js
commit(options = {})
```

Appends one log record and yields one delta to every watcher.

```js
const { seq, cv } = await cell.commit()
```

`options.peer` flushes the segment to a replicator first. A commit is the unit
of atomicity: before it, nothing is durable; after it, everything in the batch is.

### watch

```js
watch(prefix = '', { signal } = {})
```

An async iterator of committed deltas.

```js
const abort = new AbortController()

for await (const delta of cell.watch('story:', { signal: abort.signal })) {
  if (delta.gap) {
    console.log('missed commits', delta.from, '→', delta.to)
    continue
  }
  console.log(delta.ops)
}
```

- One delta per commit, not per key.
- A `gap` marker appears when a watcher falls behind and the log no longer holds
  every intermediate record.
- The native watch wakes the runtime without a timer sweep.
- Breaking the loop (or aborting) releases the watch.

### Lease and fencing

A lease is a durable ownership token with an epoch floor.

```js
const lease = await cell.lease({ owner: 'node-a', ttl: 30_000 })
await cell.put_if('route:example.com', record, lease)
await cell.renew(lease)
await cell.release(lease)
```

| Method | Result |
| --- | --- |
| `lease({ owner, ttl })` | `{ owner, epoch, seq, cv, ttl }` |
| `renew(lease)` | A renewed lease |
| `release(lease)` | Drop ownership |
| `owner()` | Current owner |
| `put_if` / `delete_if` | Write only if the lease is still current |
| `quarantine(peerSeq)` | Fence a diverged peer |

A fenced write from a stale epoch fails rather than silently winning.

### Snapshots and replication

```js
const bytes = await cell.snapshot()          // atomic point-in-time snapshot
await other.applySnapshot(bytes)

const segment = await cell.export(fromSeq)   // incremental segment
await other.apply(segment)
```

| Method | Meaning |
| --- | --- |
| `snapshot()` | Atomic full snapshot |
| `export(fromSeq = 0)` | Incremental segment |
| `exportSnapshot()` | Full snapshot for a late joiner |
| `apply(segment)` | Apply a segment; a snapshot is detected by magic |
| `applyFile(path)` | Apply a snapshot/segment file |
| `applySnapshot(bytes)` | Apply a full snapshot |
| `replaceSnapshot(bytes, expectSeq)` | Admin compare-and-swap restore |

### SQL engine

```js
const db = await cells.open({ class: 'db', id: 'app', engine: 'sql' })

await db.batch([
  { sql: 'CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)' },
])

await db.batch([{ sql: 'INSERT INTO users (name) VALUES (?)', params: ['alice'] }])

const { columns, rows } = await db.query('SELECT id, name FROM users', [], { limit: 100 })
```

| Method | Meaning |
| --- | --- |
| `query(sql, params, { limit, readOnly })` | Rows with columns, typed values |
| `batch(statements, { peer })` | One atomic commit of many statements |
| `migrate(migrations, { peer })` | Versioned schema changes |

### Lifecycle

| Method | Meaning |
| --- | --- |
| `.seq` | Last commit sequence |
| `.cv` | Signal holding the consistency version; safe to read in an effect |
| `.epoch` | Current lease epoch |
| `.engine` | `'kv'` or `'sql'` |
| `evict()` | Evict the cell from memory; it wakes on next use |
| `close()` | Close the handle |

## Admin surface

```js
await cells.stat('space', 'acme')
await cells.list()
await cells.destroy('space', 'acme')   // -> restore token
await cells.restore(token)
await cells.trash()
await cells.purge({ token, before })
```

Destroy moves a cell to trash and returns a restore token; purge is permanent.

## Replication

```js
const replicator = createReplicator({ cell, from: 0, send: (segment) => push(segment) })
const receive = createReplicaReceiver({ cell })

// HTTP transport
const replicator = httpReplicator({ cell, url: 'https://peer.example/_replicate', token })
const handler = replicaHandler({ cell, token })
```

Peer-first `commit({ peer })` flushes the new segment before returning, so a
caller can depend on it having left the node.

## Notes

- A cell in one process is shared across every runtime in that process.
- Watchers are lazy: nothing polls; a commit wakes the waiter.
- Automatic peer discovery/transport and hibernating sockets are not shipped.
  Segments, HTTP replication, leases and fencing are.
- Design detail: [durable objects](../data/durable-objects.md).
