# Binary size

Where the release binary goes. Measured from the symbols and ELF sections of
real `target/release` artifacts, not from a rebuild per crate. `jsrex` ships two
of them: the default V8 build and the [QuickJS build](#the-quickjs-build).

Back to the [benchmarks index](./README.md) · [API reference](../api/README.md)

![Release binary size attributed by crate](./size.svg)

## Headline

| Backend | On disk | Stripped | Attributed symbols | Engine stack |
| --- | ---: | ---: | ---: | ---: |
| V8 (default) | 186.7 MiB | 67.7 MiB | 61.0 MiB | 31.7 MiB (46.8%) |
| QuickJS | 130.6 MiB | **27.0 MiB** | 21.7 MiB | 1.4 MiB (6.7%) |
| Difference | −56.1 MiB | **−40.8 MiB (−60.2%)** | −39.4 MiB | −30.2 MiB |

![Release binary size: V8 versus QuickJS](./size-compare.svg)

## The V8 build

| Measure | Bytes | Size |
| --- | ---: | ---: |
| On disk (`strip = "none"`, line tables) | 195 786 320 | 186.7 MiB |
| Stripped (`strip --strip-all`) | 71 019 656 | 67.7 MiB |
| Attributed across 13 365 symbol groups | 64 006 921 | 61.0 MiB |
| Engine stack (V8 + ICU) | 33 212 135 | 31.7 MiB |

The engine is **51.9% of all attributed symbol bytes** and **46.8% of the
stripped binary**. Everything built on top of it — the ring, HTTP/2 and h3, TLS,
redb cells, the JS surface — shares the remaining half.

### Attribution

| Group | MiB | Share of symbols |
| --- | ---: | ---: |
| `v8` (incl. `v8_inspector`, `simdutf`) | 19.85 | 32.5% |
| `icu` (`icudt77_dat`, `icu_77`) | 11.82 | 19.4% |
| `other` (see caveats) | 7.27 | 11.9% |
| `oxc` | 1.66 | 2.7% |
| `aws-lc` | 1.45 | 2.4% |
| `rt_core` | 1.42 | 2.3% |
| `std` | 1.29 | 2.1% |
| `core` | 1.00 | 1.6% |
| `redb` | 0.78 | 1.3% |
| `deno_core` | 0.74 | 1.2% |
| `rustls` | 0.56 | 0.9% |
| remaining 13 362 groups (11 764 under 1 KiB) | 13.19 | 21.6% |

### Sections

| Section | MiB | Belongs to |
| --- | ---: | --- |
| `.text` | 43.17 | code |
| `.rodata` | 15.77 | `icudt77_dat` alone is 10.3 MiB |
| `.eh_frame` + `.eh_frame_hdr` | 4.75 | unwinding |
| `.data*` | 1.38 | statics |
| `.gcc_except_table` | 0.43 | C++/Rust unwinding tables |
| `.symtab` + `.strtab` | 19.64 | removed by `strip` |
| `.debug_*` | 99.35 | removed by `strip` |

## The QuickJS build

`v8x` reimplements the `v8__*` C ABI over QuickJS-ng, and `deno_core =0.414.0`
already exposes it as the `quickjs` feature. jsrex therefore selects it at the
feature level — no op was ported, no `v8::` call site changed:

```sh
cargo build --release -p rt-cli --no-default-features --features quickjs
```

Measured on the current headless QuickJS artifact (provenance in
`size-quickjs.json`):

| Measure | Bytes | Size |
| --- | ---: | ---: |
| On disk (`strip = "none"`, line tables) | 136 897 992 | 130.6 MiB |
| Stripped (`strip --strip-all`) | 28 287 752 | **27.0 MiB** |
| Attributed across 8 123 symbol groups | 22 716 455 | 21.7 MiB |
| Engine stack (`v8x` shim + QuickJS + ICU) | 1 511 199 | 1.4 MiB |

![Release binary size of the QuickJS build](./size-quickjs.svg)

```
stripped  = 67.73 MiB − 40.75 MiB = 26.98 MiB  (−60.2%)
```

| Group | V8 | QuickJS |
| --- | ---: | ---: |
| `v8` (V8 proper, or the `v8x` shim) | 19.85 | 0.60 |
| `icu` | 11.82 | 0.09 |
| `quickjs` (C symbols) | — | 0.75 |
| `other` | 7.27 | 2.10 |
| `oxc` | 1.66 | 1.66 |
| `aws-lc` | 1.45 | 1.45 |
| `rt_core` | 1.42 | 1.43 |

Everything above the engine is the same code and lands within a few percent of
the V8 build, which is the useful part of the result: the whole delta is the
engine. `.text` drops from 43.17 MiB to 18.06 MiB and `.rodata` from 15.77 MiB to
4.90 MiB, because the 10.3 MiB `icudt77_dat` blob and the V8 JIT leave with it.

### What it costs

- **No JIT.** The hot path in jsrex is Rust (the ring, HTTP, the op bodies), so
the smoke suite runs in 602 ms for 537 tests; long CPU-bound JS will be slower.
- **Not the same security posture.** Deno ships this backend with the caveat that
  it does not receive V8's security updates and should not run untrusted input.
  That caveat applies to jsrex unchanged.
- **`Intl` still exists.** QuickJS has no ICU of its own; `v8x` implements the
  `Intl` surface on `icu_collator`/`icu_locale` (icu4x), which is why the `icu`
  group is 0.09 MiB instead of 11.82 MiB.

## Method

```sh
nm -C -S --size-sort --defined-only target/release/jsrex
readelf -SW target/release/jsrex
strip --strip-all <temp copy of the binary>
```

`nm` columns are address, size, type, demangled name; the first `::` segment of
the name is the group, after normalisation: `v8_inspector`/`simdutf`/`v8_*` fold
into `v8`, `JS_*`/`js_*`/`lre_*`/`bf_*` (the C QuickJS symbols) into `quickjs`,
`icudt*`/`icu_*` into `icu`, `oxc_*` into `oxc`, `aws_lc_*`/`aws-lc-*` into
`aws-lc`, a leading `<` is dropped from generic impls, and names beginning with a
return type (`void`, `bool`), `vtable`, `(anonymous`, `anon.*` or `__` land in
`other` — that bucket includes `__FRAME_END__` (4.1 MiB of `.rodata`).
`size.json` and `size-quickjs.json` keep the top 40 groups;
`tail_bytes`/`tail_groups` aggregate the rest. Re-run the script for the full
tail.

## Caveats

- **Symbol attribution is approximate.** Generics, inlined and duplicated code
  are attributed to whichever symbol the linker kept; `.text` is shared between
  merged functions, so per-crate bytes are a shape, not an accounting ledger.
- **Debug sections are excluded from the shipped number.** `.debug_*` is
  99.4 MiB of the 186.7 MiB on disk; the stripped size is what deploys.
- **The artifact may lag HEAD.** Each artifact carries its own
  `provenance.commit` and `sha256` in `size.json`/`size-quickjs.json`; re-run the
  tool after changing features, and do not compare across builds naively.
- **One machine.** `strip` version, linker and LTO partitioning all move these
  numbers by a few percent.
- **Both are headless builds.** Neither artifact has `wgpu`, WebKit or audio
  symbols, so both are `rt-cli`'s default feature set (plus `quickjs` for the
  second); `strip --strip-all` on them is the shipped size. The README cites
  these figures.

## Reproduce

```sh
jsrex task size/measure                        # writes docs/benchmarks/size.json
jsrex task size/graph                          # writes docs/benchmarks/size.svg
jsrex task size/measure target/release/jsrex-quickjs docs/benchmarks/size-quickjs.json
jsrex task size/graph docs/benchmarks/size-quickjs.json docs/benchmarks/size-quickjs.svg
jsrex task size/compare                        # writes docs/benchmarks/size-compare.svg
```

`size/measure` accepts an optional binary path and output path and exits nonzero
with an actionable message when `nm`, `readelf` or `strip` is missing, or when
the binary has no symbols.
