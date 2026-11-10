# Internals — why it looks like this

The constraints, the rejected alternatives and the invariants that make the
runtime safe to reason about. These pages are not required to use jsrex; they
are required to change it.

Back to the [documentation index](../README.md) · [API reference](../api/README.md)

| Page | What it covers |
| --- | --- |
| [Contracts](../../contracts.md) | Crate names, op naming, the JS module surface, batch-per-drain |
| [Decision log](./decisions.md) | The ADRs, with the alternative each one rejected |
| [Prior art](./prior-art.md) | delta → femta → femta-go, and what we borrowed |
| [Reactivity audit](./reactivity-audit.md) | What is a signal and what is deliberately not |
| [io_uring safety](./uring-safety.md) | Completion safety invariants |
| [Modules](./modules.md) | Every `rt:` module, its ops and its cost |
| [Decoupling](./module-split.md) | The tiers a capability passes through to become a module |
| [Security](../../security.md) | The trust model and the boundaries |

## See also

- [AGENTS.md](../../AGENTS.md) for the coding conventions
- [Benchmarks](../benchmarks/README.md) for the measured behaviour
- [API reference](../api/README.md) for the surface these rules produce
