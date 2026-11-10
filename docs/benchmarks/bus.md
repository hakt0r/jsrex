# Message bus

What one publish costs when eight subscribers each get a `Uint8Array` view over
the same block. Best-of-three on one Linux host, release build.

Back to the [benchmarks index](./README.md) · [API reference](../api/bus.md)

## Method

```sh
cargo bench -p rt-bus --bench fanout
```

The harness ([`crates/rt-bus/benches/fanout.rs`](../../crates/rt-bus/benches/fanout.rs))
joins eight members on one bus, subscribes each to one topic, and then, for each
round:

1. publishes one payload of the given size,
2. drains all eight inboxes and **asserts every subscriber received the same
   frame offset** — one block, eight views,
3. releases the frames so the next round starts from an empty pool.

The assertion runs on every timed round, so the numbers include the check that
the zero-copy claim holds rather than assuming it.

## Results

| Payload | Rounds | ns per publish | Payload MiB/s | Fan-out MiB/s |
| --- | --- | --- | --- | --- |
| 1 KiB | 50 000 | 538 | 1 815 | 14 500 |
| 64 KiB | 20 000 | 1 114 | 56 126 | 449 005 |
| 1 MiB | 2 000 | 15 283 | 65 432 | 523 452 |

**Payload MiB/s** is the single `memcpy` into the shared segment — the only copy
a publish makes. **Fan-out MiB/s** is the same payload multiplied by the eight
subscribers: that is what a per-recipient copy would have had to sustain, and it
is not what happens.

## How to read it

- Small payloads are **lock-bound**, not copy-bound: each publish takes the
  segment lock once and each drain/release takes it once more, so a 1 KiB round
  is seventeen lock acquisitions around a 1 KiB copy.
- At 64 KiB and 1 MiB the row is **memcpy-bound** and the eight-way fan-out is
  nearly free.
- A view is valid until the frame is released or the next drain, which is why
  the harness releases explicitly instead of relying on the tick.

## Caveats

- Same host and effective UID only; this is a POSIX shared-memory segment, not a
  network transport.
- Each size class has a fixed block count (2 MiB-class blocks for 1 MiB
  payloads), so a publisher that holds frames without releasing them
  backpressures into drops rather than growing.
- The numbers above are one machine in a quiet moment. The shape — flat fan-out,
  one copy — is the part that generalizes.
