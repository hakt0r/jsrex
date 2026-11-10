# Data — durable state

Cells are the durable, ordered state layer; the store and the cell console are
built on top of them.

Back to the [documentation index](../README.md) · [API reference](../api/README.md)

| Page | What it covers |
| --- | --- |
| [Durable objects](./durable-objects.md) | The `rt:cells` runtime design: commits, deltas, leases, snapshots |
| [Store](./store.md) | Buckets, keys and content-addressed blobs on `rt:cells` |
| [Cell administration](./cell-admin.md) | The gated console: inventory, SQL, live deltas |

## See also

- [API: cells](../api/cells.md) for the callable surface
- [Streaming](../guides/streaming.md) when a value is too large to buffer
- [Decision log](../internals/decisions.md) for why cells are not an ORM
